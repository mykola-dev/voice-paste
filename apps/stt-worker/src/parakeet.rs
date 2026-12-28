//! Offline TDT inference. Capture, provisioning, IPC and paste keep their existing owners.
use crate::{frontend, text::ukrainian_cleanup, vad::Vad};
use voicepaste_worker::Transcribed;
mod engine;
use engine::Engine;
use std::{path::Path, time::Instant};
use voicepaste_core::{
    settings::{Device, Language, TranscriptionOptions},
    statistics::Measurement,
};

pub struct Pipeline {
    engine: Engine,
    vad: Option<Vad>,
    language: Language,
    pub model_loading_us: u64,
    pub device: &'static str,
}

impl Pipeline {
    pub fn open(
        model: &Path,
        runtime: &Path,
        options: TranscriptionOptions,
    ) -> Result<Self, String> {
        if options.device == Device::MetalOnly {
            return Err("The Windows Parakeet adapter does not support Metal.".into());
        }
        ort::init_from(runtime.join("onnxruntime.dll").to_string_lossy())
            .commit()
            .map_err(|e| e.to_string())?;
        let vad = if options.enable_vad {
            Some(Vad::open(
                &runtime.join("silero_vad_v6.onnx"),
                &runtime.join("onnxruntime.dll"),
            )?)
        } else {
            None
        };
        let mut started = Instant::now();
        // Device setup is native decoding policy, as in the CT2 adapter.
        // Runtime errors and audio replay retain the shared host owner.
        let cuda = options.device != Device::Cpu;
        let (engine, device) =
            match Engine::open(model, cuda) {
                Ok(engine) => (engine, if cuda { "cuda" } else { "cpu" }),
                Err(error) if options.device == Device::CudaAuto => {
                    eprintln!("Parakeet CUDA initialization failed; retrying CPU INT8: {error}");
                    started = Instant::now();
                    let engine = Engine::open(model, false).map_err(|cpu| format!(
                    "Cannot load Parakeet TDT v3 on CUDA: {error}; CPU INT8 retry failed: {cpu}"))?;
                    (engine, "cpu")
                }
                Err(error) => return Err(format!("Cannot load Parakeet TDT v3: {error}")),
            };
        Ok(Self {
            engine,
            vad,
            language: options.language_mode,
            model_loading_us: elapsed_us(started)?,
            device,
        })
    }

    pub fn transcribe(&mut self, path: &Path) -> Result<Transcribed, String> {
        let mut audio = frontend::read_wav(path)?;
        let audio_samples = audio.len() as u64;
        // Below one 25-ms NeMo analysis window there is no decodable speech.
        // Avoid degenerate normalized features (NaNs in the CUDA graph).
        if audio.len() < 400 {
            return Ok(Transcribed {
                text: String::new(),
                measurement: Measurement {
                    audio_samples,
                    ..Measurement::default()
                },
            });
        }
        let vad_us = if let Some(vad) = &mut self.vad {
            let started = Instant::now();
            audio = vad.filter(&audio)?;
            Some(elapsed_us(started)?)
        } else {
            None
        };
        let mut inference_us = 0u64;
        let mut preparation_us = 0u64;
        let mut phrases = Vec::new();
        // TDT's attention is bounded. Never send a whole long recording to the encoder.
        // Live pause segmentation is a separate application scenario, not this batch guard.
        let mut rest = audio.as_slice();
        while !rest.is_empty() {
            let size = quiet_split(rest);
            let (chunk, tail) = rest.split_at(size);
            rest = tail;
            let started = Instant::now();
            let features = self.engine.prepare(chunk)?;
            preparation_us = preparation_us
                .checked_add(elapsed_us(started)?)
                .ok_or("Preparation timing overflow")?;
            let started = Instant::now();
            let text = self
                .engine
                .decode(features)
                .map_err(|e| format!("Parakeet transcription failed: {e}"))?;
            inference_us = inference_us
                .checked_add(elapsed_us(started)?)
                .ok_or("Inference timing overflow")?;
            if !text.trim().is_empty() {
                phrases.push(text.trim().to_owned());
            }
        }
        let started = Instant::now();
        let text = phrases.join(" ");
        let text = if matches!(self.language, Language::Ua | Language::Bilingual) {
            ukrainian_cleanup(&text)
        } else {
            text
        };
        Ok(Transcribed {
            text,
            measurement: Measurement {
                audio_samples,
                inference_us: inference_us
                    .checked_add(elapsed_us(started)?)
                    .ok_or("Inference timing overflow")?,
                vad_us,
                preparation_us: Some(preparation_us),
            },
        })
    }
}

// Bound attention memory while preferring a quiet 100-ms window in the last
// five seconds. This guard neither drops nor overlaps any PCM samples.
fn quiet_split(audio: &[f32]) -> usize {
    let limit = 30 * frontend::RATE;
    if audio.len() <= limit {
        return audio.len();
    }
    let window = frontend::RATE / 10;
    let mut best = (f64::INFINITY, limit);
    for start in ((limit - 5 * frontend::RATE)..=(limit - window)).step_by(window / 2) {
        let energy = audio[start..start + window]
            .iter()
            .map(|x| f64::from(*x).powi(2))
            .sum::<f64>();
        if energy < best.0 {
            best = (energy, start + window / 2);
        }
    }
    best.1
}

fn elapsed_us(started: Instant) -> Result<u64, String> {
    started
        .elapsed()
        .as_micros()
        .try_into()
        .map_err(|_| "Parakeet timing overflow".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_audio_splits_at_quiet_tail_and_preserves_all_samples() {
        let mut audio = vec![0.5; 65 * frontend::RATE];
        let pause = 28 * frontend::RATE;
        audio[pause..pause + frontend::RATE / 10].fill(0.0);
        let split = quiet_split(&audio);
        assert!((pause..pause + frontend::RATE / 10).contains(&split));
        let mut rest = audio.as_slice();
        let mut total = 0;
        while !rest.is_empty() {
            let split = quiet_split(rest);
            assert!(split > 0 && split <= 30 * frontend::RATE);
            total += split;
            rest = &rest[split..];
        }
        assert_eq!(total, audio.len());
        assert_eq!(quiet_split(&[0.0]), 1);
    }
}
