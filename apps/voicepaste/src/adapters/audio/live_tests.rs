//! Opt-in native regression: real PCM writer -> finalized phrase -> packaged
//! worker -> shared application delivery. No microphone, clipboard or UI harness.
use super::*;
use crate::adapters::{paste::FocusTarget, storage::Storage, worker::Worker};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use voicepaste_application::{Dictation, Paste, Transcription, TranscriptionEvent};
use voicepaste_core::{
    State,
    settings::{Device, LivePasteSettings, PasteShortcut, Settings},
};

struct Capture {
    microphone: Microphone,
    recording: Option<Recording>,
}
impl AudioCapture for Capture {
    type Recording = Recording;
    type Audio = AudioFile;
    fn start(&mut self, _: SessionId) -> Result<Recording, String> {
        Err("Expected live capture".into())
    }
    fn start_live(&mut self, _: SessionId, _: LivePasteSettings) -> Result<Recording, String> {
        self.recording
            .take()
            .ok_or("Recording already started".into())
    }
    fn next_chunk(
        &mut self,
        recording: &mut Recording,
    ) -> Option<Result<LiveChunk<AudioFile>, String>> {
        self.microphone.next_chunk(recording)
    }
    fn lengthen_live_phrases(&mut self, recording: &mut Recording) -> Result<(), String> {
        self.microphone.lengthen_live_phrases(recording)
    }
    fn finish(&mut self, recording: Recording) -> Result<AudioFile, String> {
        self.microphone.finish(recording)
    }
    fn finish_live(
        &mut self,
        recording: Recording,
    ) -> Result<(AudioFile, Vec<LiveChunk<AudioFile>>), String> {
        self.microphone.finish_live(recording)
    }
    fn discard(&mut self, recording: Recording) -> Result<(), String> {
        self.microphone.discard(recording)
    }
    fn failed(&self, recording: &Recording) -> bool {
        self.microphone.failed(recording)
    }
}
#[derive(Default)]
struct Delivered(Vec<String>);
impl Paste<FocusTarget> for Delivered {
    fn paste(&mut self, text: &str, _: FocusTarget, _: PasteShortcut) -> Result<(), String> {
        self.0.push(text.into());
        Ok(())
    }
}
fn feed(sender: &Sender<Block>, samples: &[i16]) {
    for samples in samples.chunks(BLOCK) {
        let mut block = Block {
            samples: [0.; BLOCK],
            len: samples.len(),
        };
        for (out, &input) in block.samples.iter_mut().zip(samples) {
            *out = input as f32 / 32768.;
        }
        sender.send(block).unwrap();
    }
}
fn pump(
    app: &mut Dictation<Capture, FocusTarget>,
    worker: &mut Worker,
    delivered: &mut Delivered,
    expected: usize,
    device: Device,
) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while if expected == 0 {
        app.live_preview().is_none_or(|(_, text)| text.is_empty())
    } else {
        delivered.0.len() < expected
    } {
        assert!(Instant::now() < deadline, "Live pipeline timed out");
        if let Some(submission) = app.poll_live(delivered) {
            worker.submit(submission.unwrap()).unwrap();
        }
        while let Some(event) = worker.poll() {
            match event {
                TranscriptionEvent::Ready { device: actual, .. } => {
                    assert_eq!(actual, if device == Device::Cpu { "cpu" } else { "cuda" })
                }
                TranscriptionEvent::Completed {
                    session,
                    chunk,
                    text,
                    target,
                    shortcut,
                    statistics,
                } => {
                    if let Some(sample) = statistics {
                        app.note_live_decode(session, chunk, sample.measurement)
                            .unwrap();
                    }
                    assert!(
                        app.deliver_result(session, chunk, &text, target, shortcut, delivered)
                            .unwrap()
                    );
                }
                TranscriptionEvent::Failed { message, .. } => {
                    panic!("Native live pipeline failed: {message}")
                }
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[ignore = "requires VOICEPASTE_LIVE_PACKAGE canonical build and VOICEPASTE_LIVE_FIXTURE synthetic PCM16 WAV; no downloads"]
fn packaged_worker_previews_then_commits_combined_span_and_stop_tail_once() {
    let root =
        PathBuf::from(std::env::var_os("VOICEPASTE_LIVE_PACKAGE").expect("Missing package path"));
    let fixture = PathBuf::from(
        std::env::var_os("VOICEPASTE_LIVE_FIXTURE").expect("Missing synthetic fixture"),
    );
    let device = if std::env::var("VOICEPASTE_LIVE_DEVICE").as_deref() == Ok("cpu") {
        Device::Cpu
    } else {
        Device::CudaOnly
    };
    let mut wav = hound::WavReader::open(fixture).unwrap();
    assert_eq!(
        (
            wav.spec().channels,
            wav.spec().sample_rate,
            wav.spec().bits_per_sample
        ),
        (1, 16000, 16)
    );
    let samples: Vec<i16> = wav.samples().collect::<Result<_, _>>().unwrap();
    let base = root.parent().unwrap().join("cache/research");
    let directory = base.join(format!(
        "live-native-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&directory).unwrap();
    struct Directory(PathBuf);
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _directory = Directory(directory.clone());
    let mut settings = Settings::initial().unwrap();
    settings.model = std::env::var("VOICEPASTE_LIVE_MODEL")
        .unwrap_or_else(|_| voicepaste_core::models::PARAKEET_ID.into());
    // The fixture is English; engines with a fixed language must not guess.
    settings.language_mode = voicepaste_core::settings::Language::En;
    settings.device = device;
    settings.live_paste = Some(LivePasteSettings {
        enabled: true,
        pause_ms: 600,
        ..Default::default()
    });
    let storage = Arc::new(Storage {
        root,
        temp: directory.clone(),
        settings: settings.clone(),
    });
    let mut worker = Worker::new(storage);
    let (path, file) = super::super::unique_audio::create(
        &directory,
        "original",
        super::super::files::private_options(),
    )
    .unwrap();
    let original_path = path.clone();
    let (sender, receiver) = bounded(QUEUE_BLOCKS);
    let failure = Arc::new(AtomicU8::new(CAPTURING));
    let (chunk_writer, chunks) = ChunkWriter::new(
        directory.clone(),
        SessionId(1),
        settings.live_paste.unwrap(),
        failure.clone(),
    )
    .unwrap();
    let pause_cuts = Some(chunk_writer.pause_cut_control());
    let recording = Recording {
        stream: None,
        writer: Some(thread::spawn(move || {
            write_audio_with_chunks(
                file,
                AudioFile { path },
                receiver,
                16000,
                Some(chunk_writer),
            )
        })),
        failure,
        chunks: Some(chunks),
        pause_cuts,
    };
    let (meter, _) = bounded(1);
    let capture = Capture {
        microphone: Microphone::new(directory, meter, Instant::now()),
        recording: Some(recording),
    };
    let mut app = Dictation::new(capture, Settings::validate);
    let mut delivered = Delivered::default();
    app.toggle(Duration::ZERO, &settings, FocusTarget::current())
        .unwrap();
    feed(&sender, &samples);
    feed(&sender, &vec![0; 16000]);
    pump(&mut app, &mut worker, &mut delivered, 0, device);
    assert!(delivered.0.is_empty(), "Preview must not reach the target");
    feed(&sender, &samples);
    feed(&sender, &vec![0; 48000]);
    pump(&mut app, &mut worker, &mut delivered, 1, device);
    assert_eq!(app.state(), State::Recording(SessionId(1)));
    assert!(original_path.exists());
    feed(&sender, &samples);
    drop(sender);
    assert!(
        app.toggle(Duration::from_secs(1), &settings, FocusTarget::current())
            .unwrap()
            .is_none()
    );
    assert_eq!(app.state(), State::Draining(SessionId(1)));
    pump(&mut app, &mut worker, &mut delivered, 2, device);
    assert!(app.poll_live(&mut delivered).is_none());
    assert_eq!(app.state(), State::Idle);
    assert!(!original_path.exists());
    assert_eq!(delivered.0.len(), 2);
    assert_eq!(
        delivered.0[0]
            .to_lowercase()
            .matches("quick brown fox")
            .count(),
        2
    );
    assert_eq!(
        delivered.0[1]
            .to_lowercase()
            .matches("quick brown fox")
            .count(),
        1
    );
    assert!(
        delivered
            .0
            .iter()
            .all(|text| text.to_lowercase().contains("quick brown fox"))
    );
    worker.release();
    println!(
        "Native {device:?}: previews never pasted; two phrases finalized together while Recording; Stop tail delivered once; original cleaned after drain."
    );
}

#[test]
fn phrase_queue_overload_preserves_every_original_pcm_sample() {
    let base = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let directory = base.join(format!(
        "live-overload-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&directory).unwrap();
    struct Directory(PathBuf);
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _directory = Directory(directory.clone());
    let (path, file) = super::super::unique_audio::create(
        &directory,
        "original",
        super::super::files::private_options(),
    )
    .unwrap();
    let full_path = path.clone();
    let (sender, receiver) = bounded(QUEUE_BLOCKS);
    let failure = Arc::new(AtomicU8::new(CAPTURING));
    let (chunk_writer, chunks) = ChunkWriter::new(
        directory,
        SessionId(1),
        LivePasteSettings::default(),
        failure.clone(),
    )
    .unwrap();
    let pause_cuts = Some(chunk_writer.pause_cut_control());
    let recording = Recording {
        stream: None,
        writer: Some(thread::spawn(move || {
            write_audio_with_chunks(
                file,
                AudioFile { path },
                receiver,
                16000,
                Some(chunk_writer),
            )
        })),
        failure,
        chunks: Some(chunks),
        pause_cuts,
    };
    let mut expected = Vec::new();
    for _ in 0..10 {
        expected.extend_from_slice(&vec![3000; 16000]);
        expected.extend_from_slice(&vec![0; 9600]);
    }
    feed(&sender, &expected);
    drop(sender);
    let error = recording.finish().err().unwrap();
    assert!(error.contains("phrase queue"));
    assert!(error.contains(&full_path.display().to_string()));
    let actual: Vec<i16> = hound::WavReader::open(full_path)
        .unwrap()
        .samples()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn failed_wav_finalization_retains_partial_bytes_and_reports_the_path() {
    let root = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let (path, mut file) = super::super::unique_audio::create(
        &root,
        "failed-finalize",
        super::super::files::private_options(),
    )
    .unwrap();
    std::io::Write::write_all(&mut file, b"partial PCM bytes").unwrap();
    drop(file);
    let error = AudioFile { path: path.clone() }
        .finish_write(Err(hound::Error::IoError(std::io::Error::other(
            "injected finalization failure",
        ))))
        .err()
        .unwrap();
    assert!(error.contains(&path.display().to_string()));
    assert_eq!(fs::read(&path).unwrap(), b"partial PCM bytes");
    fs::remove_file(path).unwrap();
}
