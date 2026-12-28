//! Process loop and audio/text contracts shared by the inference worker programs.
//! Each program links only its own engines; see LICENSE-EXCEPTION.md.
pub mod audio;
pub mod text;
use std::{
    io,
    path::{Path, PathBuf},
    process::ExitCode,
};
use voicepaste_core::{settings::TranscriptionOptions, statistics::Measurement};
use voicepaste_protocol::{Request, Response, VERSION, read, write};

pub struct Transcribed {
    pub text: String,
    pub measurement: Measurement,
}

pub trait Engine {
    fn device(&self) -> &'static str;
    fn mels(&self) -> usize;
    fn model_loading_us(&self) -> u64;
    fn transcribe(&mut self, path: &Path) -> Result<Transcribed, String>;
}

/// `open` receives the model directory, the program's own directory and the options.
pub fn main<E: Engine>(
    open: impl FnOnce(&Path, &Path, TranscriptionOptions) -> Result<E, String>,
) -> ExitCode {
    match run(open) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Native worker: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run<E: Engine>(
    open: impl FnOnce(&Path, &Path, TranscriptionOptions) -> Result<E, String>,
) -> Result<(), String> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let Some(Request::Initialize {
        version,
        generation,
        model,
        audio_root,
        options,
    }) = read(&mut input)?
    else {
        return Err("Initialize must be the first worker message".into());
    };
    if version != VERSION {
        return Err("Unsupported IPC version".into());
    }
    let audio_root = audio_root.canonicalize().map_err(|e| e.to_string())?;
    let runtime: PathBuf = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .ok_or("Worker has no executable directory")?
        .to_owned();
    let mut engine = match open(&model, &runtime, options) {
        Ok(engine) => engine,
        Err(message) => {
            write(
                &mut output,
                &Response::Error {
                    generation,
                    id: None,
                    message,
                },
            )?;
            return Ok(());
        }
    };
    write(
        &mut output,
        &Response::Ready {
            version: VERSION,
            generation,
            device: engine.device().into(),
            mels: engine.mels(),
            model_loading_us: engine.model_loading_us(),
        },
    )?;
    while let Some(request) = read(&mut input)? {
        match request {
            Request::Shutdown => break,
            Request::Transcribe {
                generation: requested_generation,
                id,
                session,
                audio,
            } => {
                if requested_generation != generation {
                    return Err("Worker generation mismatch".into());
                }
                let result = audio
                    .canonicalize()
                    .map_err(|e| e.to_string())
                    .and_then(|audio| {
                        if !audio.starts_with(&audio_root) || audio == audio_root {
                            return Err("Audio path is outside owned session data".into());
                        }
                        engine.transcribe(&audio)
                    });
                let response = match result {
                    Ok(result) => Response::Result {
                        generation,
                        id,
                        session,
                        text: result.text,
                        measurement: result.measurement,
                    },
                    Err(message) => Response::Error {
                        generation,
                        id: Some(id),
                        message,
                    },
                };
                write(&mut output, &response)?;
            }
            Request::Initialize { .. } => return Err("Worker is already initialized".into()),
        }
    }
    Ok(())
}
