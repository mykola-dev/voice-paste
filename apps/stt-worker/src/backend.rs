//! Select native inference engines without duplicating worker/IPC ownership.
use std::path::Path;
use voicepaste_core::settings::TranscriptionOptions;
use voicepaste_worker::{Engine, Transcribed};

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
        let selected = |id| {
            voicepaste_core::models::find(id)
                .map(|entry| model.ends_with(Path::new(&entry.name).join(&entry.revision)))
        };
        if selected(voicepaste_core::models::PARAKEET_ID)? {
            crate::parakeet::Pipeline::open(model, runtime, options)
                .map(Box::new)
                .map(Self::Parakeet)
        } else {
            crate::pipeline::Pipeline::open(model, runtime, options)
                .map(Box::new)
                .map(Self::Whisper)
        }
    }
}

impl Engine for Pipeline {
    fn device(&self) -> &'static str {
        match self {
            Self::Whisper(pipeline) => pipeline.device(),
            Self::Parakeet(pipeline) => pipeline.device,
        }
    }

    fn mels(&self) -> usize {
        match self {
            Self::Whisper(pipeline) => pipeline.mels(),
            Self::Parakeet(_) => 128,
        }
    }

    fn model_loading_us(&self) -> u64 {
        match self {
            Self::Whisper(pipeline) => pipeline.model_loading_us,
            Self::Parakeet(pipeline) => pipeline.model_loading_us,
        }
    }

    fn transcribe(&mut self, path: &Path) -> Result<Transcribed, String> {
        match self {
            Self::Whisper(pipeline) => pipeline.transcribe(path),
            Self::Parakeet(pipeline) => pipeline.transcribe(path),
        }
    }
}
