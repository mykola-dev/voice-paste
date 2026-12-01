//! Finalized phrase files; original PCM continues to its independent recovery WAV.
use super::{AudioFile, SessionId, WRITER_FAILED, mark_failure};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::{
    io::BufWriter,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};
use voicepaste_core::{
    phrases::{LiveChunk, Segmenter, Span},
    settings::LivePasteSettings,
};

pub(super) struct ChunkWriter {
    segmenter: Segmenter,
    directory: PathBuf,
    session: SessionId,
    sequence: u64,
    sender: Sender<LiveChunk<AudioFile>>,
    failure: Arc<AtomicU8>,
    error: Option<String>,
    span: Span,
    position: u64,
    pause_cuts: Arc<AtomicBool>,
}
impl ChunkWriter {
    pub fn new(
        directory: PathBuf,
        session: SessionId,
        settings: LivePasteSettings,
        failure: Arc<AtomicU8>,
    ) -> Result<(Self, Receiver<LiveChunk<AudioFile>>), String> {
        let (sender, receiver) = bounded(8);
        Ok((
            Self {
                segmenter: Segmenter::new(settings)?,
                directory,
                session,
                sequence: 0,
                sender,
                failure,
                error: None,
                span: Span::default(),
                position: 0,
                pause_cuts: Arc::new(AtomicBool::new(true)),
            },
            receiver,
        ))
    }
    pub fn pause_cut_control(&self) -> Arc<AtomicBool> {
        self.pause_cuts.clone()
    }
    pub fn push(&mut self, sample: i16) {
        if self.error.is_some() {
            return;
        }
        if let Err(error) = self.push_sample(sample) {
            self.failed(error);
        }
    }
    fn push_sample(&mut self, sample: i16) -> Result<(), String> {
        self.position = self
            .position
            .checked_add(1)
            .ok_or("Live audio position exhausted")?;
        if !self.pause_cuts.load(Ordering::Acquire) {
            self.segmenter.disable_pause_cuts();
        }
        if let Some(audio) = self.segmenter.push(sample) {
            let covered = self
                .position
                .saturating_sub(self.segmenter.held_samples() as u64);
            for job in self.span.push(audio, covered, true) {
                self.publish(job)?;
            }
        }
        if self.position.is_multiple_of(320) {
            let covered = self
                .position
                .saturating_sub(self.segmenter.held_samples() as u64);
            if let Some(job) = self.span.advance(self.position, covered) {
                self.publish(job)?;
            }
        }
        Ok(())
    }
    pub fn finish(&mut self) -> Option<String> {
        if self.error.is_none() {
            let result = (|| {
                if let Some(audio) = self.segmenter.finish() {
                    for job in self.span.push(audio, self.position, false) {
                        self.publish(job)?;
                    }
                }
                if let Some(job) = self.span.finish() {
                    self.publish(job)?;
                }
                Ok::<_, String>(())
            })();
            if let Err(error) = result {
                self.failed(error);
            }
        }
        self.error.take()
    }
    fn failed(&mut self, error: String) {
        mark_failure(&self.failure, WRITER_FAILED);
        self.error = Some(error);
    }
    fn publish(&mut self, job: LiveChunk<Vec<i16>>) -> Result<(), String> {
        let job = match job {
            LiveChunk::Phrase {
                audio,
                covered_samples,
            } => LiveChunk::Phrase {
                audio: self.write_phrase(audio)?,
                covered_samples,
            },
            LiveChunk::Final { audio } => LiveChunk::Final {
                audio: audio
                    .map(|samples| self.write_phrase(samples))
                    .transpose()?,
            },
        };
        self.sender
            .try_send(job)
            .map_err(|_| "Live phrase queue is full or closed; original audio is retained".into())
    }
    fn write_phrase(&mut self, samples: Vec<i16>) -> Result<AudioFile, String> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("Phrase sequence exhausted")?;
        let prefix = format!(
            "phrase-{}-{}-{}",
            std::process::id(),
            self.session.0,
            self.sequence
        );
        let (path, file) = super::super::unique_audio::create(
            &self.directory,
            &prefix,
            super::super::files::private_options(),
        )
        .map_err(|e| e.to_string())?;
        let audio = AudioFile { path };
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer =
            hound::WavWriter::new(BufWriter::new(file), spec).map_err(|e| e.to_string())?;
        for sample in samples {
            writer.write_sample(sample).map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())?;
        Ok(audio)
    }
}
