//! TinyASR on CPU: its own segmentation, decoder and language identification.
//! A separate GPL program: it must never share a process with CUDA or Intel libraries.
//! Capture, provisioning, IPC and paste keep their existing owners.
use std::{fs::File, io::Read, path::Path, process::ExitCode, time::Instant};
use tinyasr::{DEFAULT_CONTEXT_SCORE, Files, Models, Transcription, lid};
use voicepaste_core::{
    settings::{Device, Language, TranscriptionOptions},
    statistics::Measurement,
};
use voicepaste_worker::{Engine, Transcribed, audio::read_wav, text::ukrainian_cleanup};

/// More threads do not shorten a pass: the decoder and VAD are sequential.
const MAX_THREADS: usize = 4;

struct Pipeline {
    models: Models,
    /// Loaded only for modes that do not name one language.
    identifier: Option<lid::Model>,
    language: Language,
    beam: usize,
    /// The saved custom prompt, read as a vocabulary list.
    vocabulary: String,
    model_loading_us: u64,
}

impl Pipeline {
    fn open(model: &Path, _: &Path, options: TranscriptionOptions) -> Result<Self, String> {
        if options.device != Device::Cpu {
            return Err("TinyASR supports CPU inference only".into());
        }
        let started = Instant::now();
        let vad = unpack(&model.join("models/silero_vad.onnx.gz"))?;
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_THREADS);
        let mut models = Models::load(Files {
            asr: &unpack(&model.join("models/en-ru-uk.tzf.gz"))?,
            vad: &vad,
        })
        .map_err(|e| format!("Cannot load TinyASR: {e}"))?;
        models.set_threads(threads);
        let identifier = if candidates(options.language_mode).len() > 1 {
            let bytes = unpack(&model.join("models/tinylid.bin.gz"))?;
            let mut identifier = lid::Model::from_bytes(&bytes)
                .map_err(|e| format!("Cannot load TinyASR language identification: {e}"))?;
            identifier
                .set_vad(&vad)
                .map_err(|e| format!("Cannot load TinyASR language identification: {e}"))?;
            identifier.set_threads(threads);
            Some(identifier)
        } else {
            None
        };
        Ok(Self {
            models,
            identifier,
            language: options.language_mode,
            beam: usize::from(options.beam_size),
            vocabulary: options.custom_initial_prompt,
            model_loading_us: elapsed_us(started)?,
        })
    }

    /// One language per recording: the recognizer itself never chooses reliably.
    fn identify(&self, audio: &[f32]) -> &'static str {
        let candidates = candidates(self.language);
        let speech = self
            .identifier
            .as_ref()
            .and_then(|identifier| Some((identifier, identifier.speech(audio)?)))
            .filter(|(_, speech)| !speech.is_empty());
        let Some((identifier, speech)) = speech else {
            return candidates[0];
        };
        let probabilities = identifier.predict_parallel(&speech, lid::Mode::Fast);
        let restricted = identifier.restrict(&probabilities, candidates);
        identifier
            .top(&restricted, restricted.len())
            .into_iter()
            .find_map(|(code, _)| candidates.iter().find(|candidate| **candidate == code))
            .unwrap_or(&candidates[0])
    }
}

impl Engine for Pipeline {
    fn device(&self) -> &'static str {
        "cpu"
    }
    fn mels(&self) -> usize {
        80
    }
    fn model_loading_us(&self) -> u64 {
        self.model_loading_us
    }
    fn transcribe(&mut self, path: &Path) -> Result<Transcribed, String> {
        let audio = read_wav(path)?;
        let started = Instant::now();
        let language = self.identify(&audio);
        let mut transcription = Transcription::new(&self.models, language, self.beam)
            .map_err(|e| format!("Cannot start TinyASR: {e}"))?;
        // Only beam search reads the hints; a greedy pass (beam 1) ignores them.
        transcription.set_context_phrases(&phrases(&self.vocabulary), DEFAULT_CONTEXT_SCORE);
        transcription.push(&audio);
        transcription.finish();
        let mut text = String::new();
        for word in transcription.flatten() {
            if !word.join && !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&word.text);
        }
        if language == "uk" {
            text = ukrainian_cleanup(&text);
        }
        Ok(Transcribed {
            text,
            measurement: Measurement {
                audio_samples: audio.len() as u64,
                inference_us: elapsed_us(started)?,
                // Segmentation and features are part of the engine's single pass.
                vad_us: None,
                preparation_us: None,
            },
        })
    }
}

fn main() -> ExitCode {
    voicepaste_worker::main(Pipeline::open)
}

/// The first entry is used when no speech is available for identification.
fn candidates(mode: Language) -> &'static [&'static str] {
    match mode {
        Language::Ua => &["uk"],
        Language::En => &["en"],
        Language::Bilingual => &["uk", "en"],
        Language::Auto => &["en", "uk", "ru"],
    }
}

/// One hint per comma, semicolon or line. The engine skips long sentences, common words
/// and text the recording's language cannot spell.
fn phrases(vocabulary: &str) -> Vec<&str> {
    vocabulary
        .split([',', ';', '\n', '\r'])
        .map(str::trim)
        .filter(|phrase| !phrase.is_empty())
        .collect()
}

/// Artifacts stay in their published, hash-pinned gzip form on disk.
fn unpack(path: &Path) -> Result<Vec<u8>, String> {
    let error = |e: std::io::Error| format!("Cannot read {}: {e}", path.display());
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(File::open(path).map_err(error)?)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    Ok(bytes)
}

fn elapsed_us(started: Instant) -> Result<u64, String> {
    started
        .elapsed()
        .as_micros()
        .try_into()
        .map_err(|_| "TinyASR timing overflow".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_modes_fix_one_language_and_bilingual_excludes_russian() {
        assert_eq!(candidates(Language::Ua), ["uk"]);
        assert_eq!(candidates(Language::En), ["en"]);
        assert!(!candidates(Language::Bilingual).contains(&"ru"));
        assert_eq!(candidates(Language::Auto).len(), 3);
    }
    #[test]
    fn saved_prompt_becomes_separate_vocabulary_phrases() {
        assert_eq!(
            phrases(" claude, zed editor,\r\nє-бейджа; git, "),
            ["claude", "zed editor", "є-бейджа", "git"]
        );
        assert!(phrases(" \r\n, ").is_empty());
    }
}
