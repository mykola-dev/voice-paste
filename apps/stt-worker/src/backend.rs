//! Select native inference engines without duplicating worker/IPC ownership.
use std::path::Path;
use voicepaste_core::settings::TranscriptionOptions;

pub enum Pipeline {
    Whisper(Box<crate::pipeline::Pipeline>),
    Parakeet(Box<crate::parakeet::Pipeline>),
}

impl Pipeline {
    pub fn open(
        model: &Path,
        runtime: &Path,
        options: TranscriptionOptions,
    ) -> Result<Self, String> {
        let parakeet = voicepaste_core::models::find(voicepaste_core::models::PARAKEET_ID)?;
        if model.ends_with(Path::new(&parakeet.name).join(&parakeet.revision)) {
            crate::parakeet::Pipeline::open(model, runtime, options)
                .map(Box::new)
                .map(Self::Parakeet)
        } else {
            crate::pipeline::Pipeline::open(model, runtime, options)
                .map(Box::new)
                .map(Self::Whisper)
        }
    }

    pub fn device(&self) -> &'static str {
        match self {
            Self::Whisper(pipeline) => pipeline.device(),
            Self::Parakeet(pipeline) => pipeline.device,
        }
    }

    pub fn mels(&self) -> usize {
        match self {
            Self::Whisper(pipeline) => pipeline.mels(),
            Self::Parakeet(_) => 128,
        }
    }

    pub fn model_loading_us(&self) -> u64 {
        match self {
            Self::Whisper(pipeline) => pipeline.model_loading_us,
            Self::Parakeet(pipeline) => pipeline.model_loading_us,
        }
    }

    pub fn transcribe(&mut self, path: &Path) -> Result<crate::Transcribed, String> {
        match self {
            Self::Whisper(pipeline) => pipeline.transcribe(path),
            Self::Parakeet(pipeline) => pipeline.transcribe(path),
        }
    }
}
