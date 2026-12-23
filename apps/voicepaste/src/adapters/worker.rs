use super::{audio::AudioFile, paste::FocusTarget, storage::Storage};
use std::{
    io::Write,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use voicepaste_application::{Submission, Transcription, TranscriptionEvent};
use voicepaste_core::{
    SessionId,
    settings::{Device, Settings, TranscriptionOptions},
};
use voicepaste_protocol::{Generation, Request, RequestId, Response, VERSION};
mod startup;
mod transport;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows::Process;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Process;

pub struct Worker {
    storage: Arc<Storage>,
    process: Option<Process>,
    generation: Generation,
    next_request: u64,
    ready: bool,
    actual_device: String,
    statistics_filter: Option<voicepaste_core::statistics::Filter>,
    options: Option<TranscriptionOptions>,
    initial_device: Option<Device>,
    notice: Option<String>,
    cpu_notice_sent: bool,
    model: String,
    pending: Option<(RequestId, Submission<AudioFile, FocusTarget>)>,
    recovery: Option<Submission<AudioFile, FocusTarget>>,
    sent: bool,
    deadline: Option<Instant>,
    cuda_failure: Option<String>,
}

impl Worker {
    /// Intentional live cancellation owns the complete original in the capture
    /// session. Stop native readers before deleting disposable phrase files.
    pub fn cancel_live(&mut self) {
        drop(self.process.take());
        self.pending = None;
        self.recovery = None;
        self.release();
    }
    pub fn new(storage: Arc<Storage>) -> Self {
        Self {
            storage,
            process: None,
            generation: Generation(0),
            next_request: 0,
            ready: false,
            actual_device: String::new(),
            statistics_filter: None,
            options: None,
            initial_device: None,
            notice: None,
            cpu_notice_sent: false,
            model: String::new(),
            pending: None,
            recovery: None,
            sent: false,
            deadline: None,
            cuda_failure: None,
        }
    }
    fn initialize(&mut self, settings: &Settings) -> Result<(), String> {
        self.initialize_with_memory_query(settings, Process::memory_budget)
    }

    fn initialize_with_memory_query(
        &mut self,
        settings: &Settings,
        query: impl FnOnce(&Settings) -> Result<startup::MemoryBudget, String>,
    ) -> Result<(), String> {
        let options = TranscriptionOptions::from(settings);
        if self.process.is_some()
            && self.options.as_ref() == Some(&options)
            && self.model == settings.model
        {
            return Ok(());
        }
        self.release();
        let model = super::models::local_path(&self.storage.root, &settings.model)?;
        let statistics_filter = super::models::filter(settings)?;
        let memory = if options.device == Device::CudaAuto {
            match query(settings) {
                Ok(memory) => Some(memory),
                Err(error) => {
                    self.storage.log(&format!(
                        "VRAM preflight unavailable; retaining CUDA Auto recovery: {error}"
                    ));
                    None
                }
            }
        } else {
            None
        };
        let (device, notice) = startup::select(options.device, memory);
        let mut launch_settings = settings.clone();
        launch_settings.device = device;
        let mut launch_options = options.clone();
        launch_options.device = device;
        self.generation.0 = self
            .generation
            .0
            .checked_add(1)
            .ok_or("Worker generation exhausted")?;
        let mut process = Process::spawn(&self.storage.root, &launch_settings)?;
        process.send(&Request::Initialize {
            version: VERSION,
            generation: self.generation,
            model,
            audio_root: self.storage.temp.clone(),
            options: launch_options,
        })?;
        let timeout = if device == Device::CudaAuto { 45 } else { 180 };
        self.process = Some(process);
        self.options = Some(options);
        self.initial_device = Some(device);
        if let Some(message) = &notice {
            self.storage.log(message);
        }
        self.notice = notice;
        self.model = settings.model.clone();
        self.statistics_filter = Some(statistics_filter);
        self.deadline = Some(Instant::now() + Duration::from_secs(timeout));
        Ok(())
    }
    fn send_pending(&mut self) -> Result<(), String> {
        if self.ready
            && !self.sent
            && let Some((id, submission)) = &self.pending
        {
            self.process
                .as_mut()
                .ok_or("Worker not running")?
                .send(&Request::Transcribe {
                    generation: self.generation,
                    id: *id,
                    session: submission.session,
                    audio: submission.audio.path.clone(),
                })?;
            self.sent = true;
            let timeout = if self.can_retry_on_cpu() {
                // Allow startup headroom plus twice the audio duration.
                // Capture produces mono 16 kHz PCM16 WAVs.
                std::fs::metadata(&submission.audio.path)
                    .map(|file| 20 + file.len() / 16_000)
                    .unwrap_or(600)
                    .min(600)
            } else {
                600
            };
            self.deadline = Some(Instant::now() + Duration::from_secs(timeout));
        }
        Ok(())
    }
    fn can_retry_on_cpu(&self) -> bool {
        self.pending.is_some()
            && self.cuda_failure.is_none()
            && self.initial_device != Some(Device::Cpu)
            && self
                .options
                .as_ref()
                .is_some_and(|o| o.device == Device::CudaAuto)
            && (!self.ready || self.actual_device == "cuda")
    }

    fn retry_on_cpu(&mut self, message: String) -> Option<TranscriptionEvent<FocusTarget>> {
        if !self.can_retry_on_cpu() {
            return Some(self.failed(message));
        }
        let pending = self.pending.take()?;
        let mut settings = pending.1.settings.clone();
        settings.device = Device::Cpu;
        self.storage
            .log(&format!("{message}; retrying on CPU INT8"));
        // Initialize stops and joins the old process before launching the retry.
        // Keep the submission outside release() so it retains the original
        // target, settings, and WAV ownership.
        let result = self.initialize(&settings);
        if result.is_ok() {
            // Keep the caller's policy as the reuse key, not the retry's CPU
            // override. Later chunks with the same Auto settings must reuse
            // this worker rather than restart the failing CUDA backend.
            self.options = Some(TranscriptionOptions::from(&pending.1.settings));
            self.notice = Some(
                "Using CPU: CUDA failed or stopped responding. Continuing transcription on CPU."
                    .into(),
            );
        }
        self.pending = Some(pending);
        self.cuda_failure = Some(message);
        match result {
            Ok(()) => None,
            Err(error) => Some(self.failed(error)),
        }
    }

    fn failed(&mut self, message: String) -> TranscriptionEvent<FocusTarget> {
        let message = match self.cuda_failure.take() {
            Some(cuda) => format!("{cuda}\nCPU INT8 retry failed: {message}"),
            None => message,
        };
        let session = self.pending.as_ref().map(|(_, s)| s.session);
        // The child must stop using the file before ownership is transferred.
        drop(self.process.take());
        let retained = self.pending.take().map(|(_, s)| s);
        self.release();
        let message = if let Some(submission) = retained {
            let path = submission.audio.path.clone();
            self.recovery = Some(submission);
            format!(
                "{message}\nRecording retained for recovery: {}",
                path.display()
            )
        } else {
            message
        };
        TranscriptionEvent::Failed { session, message }
    }

    pub fn memory_status(&self) -> String {
        Process::memory_status(self.process.as_ref(), self.ready)
    }

    pub fn take_notice(&mut self) -> Option<String> {
        let notice = self.notice.take();
        if notice.is_some() {
            self.cpu_notice_sent = true;
        }
        notice
    }

    pub fn take_recovery(&mut self) -> Option<Submission<AudioFile, FocusTarget>> {
        self.recovery.take()
    }

    // No mic, clipboard or injection: an explicit file route through the same
    // resident worker transport, useful while bringing up the application.
    pub fn transcribe_file(
        &mut self,
        path: &std::path::Path,
        settings: &Settings,
    ) -> Result<String, String> {
        let destination = self.storage.temp.join(format!(
            "file-request-{}-{}.wav",
            std::process::id(),
            self.next_request
        ));
        let mut input = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut options = super::files::private_options();
        options.write(true).create_new(true);
        let mut output = options.open(&destination).map_err(|e| e.to_string())?;
        let owned = AudioFile { path: destination };
        std::io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
        output.flush().map_err(|e| e.to_string())?;
        drop(output);
        self.submit(Submission {
            session: SessionId(1),
            chunk: None,
            audio: owned,
            settings: settings.clone(),
            target: FocusTarget::current(),
        })?;
        loop {
            match self.poll() {
                Some(TranscriptionEvent::Completed { text, .. }) => return Ok(text),
                Some(TranscriptionEvent::Failed { message, .. }) => return Err(message),
                _ => thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}

impl Transcription<AudioFile, FocusTarget> for Worker {
    fn preload(&mut self, settings: &Settings) -> Result<(), String> {
        self.initialize(settings)
    }
    fn submit(&mut self, submission: Submission<AudioFile, FocusTarget>) -> Result<(), String> {
        if self.pending.is_some() {
            let path = submission.audio.retain();
            return Err(format!(
                "Transcription already in progress\nRecording retained for recovery: {}",
                path.display()
            ));
        }
        if let Err(error) = self.initialize(&submission.settings) {
            let path = submission.audio.path.clone();
            self.recovery = Some(submission);
            return Err(format!(
                "{error}\nRecording retained for recovery: {}",
                path.display()
            ));
        }
        let Some(next_request) = self.next_request.checked_add(1) else {
            let path = submission.audio.path.clone();
            self.recovery = Some(submission);
            return Err(format!(
                "Worker request counter exhausted\nRecording retained for recovery: {}",
                path.display()
            ));
        };
        self.next_request = next_request;
        self.pending = Some((RequestId(self.next_request), submission));
        if let Err(error) = self.send_pending() {
            let TranscriptionEvent::Failed { message, .. } = self.failed(error) else {
                unreachable!()
            };
            return Err(message);
        }
        Ok(())
    }
    fn poll(&mut self) -> Option<TranscriptionEvent<FocusTarget>> {
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return self.retry_on_cpu("Native worker timed out".into());
        }
        let result = match self.process.as_ref()?.poll() {
            Ok(response) => response,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                return self.retry_on_cpu("Native worker output disconnected".into());
            }
        };
        let response = match result {
            Ok(response) => response,
            Err(error) if error == transport::OUTPUT_CLOSED => return self.retry_on_cpu(error),
            Err(error) => return Some(self.failed(error)),
        };
        self.receive(response)
    }
    fn release(&mut self) {
        // Stop the child before retaining any incomplete recording for recovery.
        drop(self.process.take());
        if let Some((_, submission)) = self.pending.take() {
            let path = submission.audio.retain();
            self.storage.log(&format!(
                "Recording retained for recovery: {}",
                path.display()
            ));
        }
        self.ready = false;
        self.actual_device.clear();
        self.statistics_filter = None;
        self.sent = false;
        self.deadline = None;
        self.cuda_failure = None;
        self.initial_device = None;
        self.notice = None;
        self.cpu_notice_sent = false;
    }
}

impl Worker {
    fn receive(&mut self, response: Response) -> Option<TranscriptionEvent<FocusTarget>> {
        match response {
            Response::Ready {
                version,
                generation,
                device,
                mels,
                model_loading_us,
            } => {
                if version != VERSION
                    || generation != self.generation
                    || !matches!(mels, 80 | 128)
                    || self.ready
                {
                    return Some(self.failed("Invalid native worker readiness message".into()));
                }
                if !valid_device(
                    self.initial_device
                        .or(self.options.as_ref().map(|o| o.device)),
                    &device,
                ) || (self
                    .options
                    .as_ref()
                    .is_some_and(|o| o.device == voicepaste_core::settings::Device::CudaOnly)
                    && device != "cuda")
                {
                    return Some(self.failed("Native worker violated device policy".into()));
                }
                self.ready = true;
                self.actual_device = device.clone();
                if device == "cpu"
                    && self
                        .options
                        .as_ref()
                        .is_some_and(|options| options.device == Device::CudaAuto)
                    && !self.cpu_notice_sent
                    && self.notice.is_none()
                {
                    self.notice = Some("CUDA Auto is using CPU INT8".into());
                }
                self.deadline = None;
                if let Err(error) = self.send_pending() {
                    return Some(self.failed(error));
                }
                let statistics = self.statistics_filter.clone().map(|filter| {
                    voicepaste_core::statistics::ModelLoad {
                        filter,
                        device: device.clone(),
                        loading_us: model_loading_us,
                    }
                });
                Some(TranscriptionEvent::Ready { device, statistics })
            }
            Response::Result {
                generation,
                id,
                session,
                text,
                measurement,
            } => {
                if generation != self.generation
                    || !self.sent
                    || !self
                        .pending
                        .as_ref()
                        .is_some_and(|(expected, s)| *expected == id && s.session == session)
                {
                    return Some(self.failed("Mismatched native worker result".into()));
                }
                if text.trim().is_empty()
                    && !self
                        .pending
                        .as_ref()
                        .is_some_and(|(_, submission)| submission.chunk.is_some())
                {
                    return Some(self.failed("No speech detected".into()));
                }
                let (_, submission) = self.pending.take()?;
                self.cuda_failure = None;
                self.sent = false;
                self.deadline = None;
                // Export numeric metadata only. The session owner decides whether
                // this completion is still current before persisting a sample.
                let statistics = super::models::filter(&submission.settings).map(|filter| {
                    voicepaste_core::statistics::Sample::new(
                        filter,
                        &self.actual_device,
                        measurement,
                        &text,
                    )
                });
                let statistics = match statistics {
                    Ok(sample) => sample,
                    Err(error) => {
                        self.storage
                            .log(&format!("Transcription statistics unavailable: {error}"));
                        None
                    }
                };
                Some(TranscriptionEvent::Completed {
                    session,
                    chunk: submission.chunk,
                    text,
                    target: submission.target,
                    shortcut: submission.settings.paste_shortcut,
                    statistics,
                })
            }
            Response::Error {
                generation,
                id,
                message,
            } => {
                if generation != self.generation
                    || (id.is_some()
                        && !self
                            .pending
                            .as_ref()
                            .is_some_and(|(expected, _)| Some(*expected) == id))
                {
                    return Some(self.failed("Mismatched native worker error".into()));
                }
                if is_memory_error(&message) {
                    return self.retry_on_cpu(message);
                }
                Some(self.failed(message))
            }
        }
    }
}

fn is_memory_error(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    [
        "out of memory",
        "out_of_memory",
        "alloc_failed",
        "cudaerrormemoryallocation",
        "std::bad_alloc",
    ]
    .iter()
    .any(|pattern| message.contains(pattern))
}

fn valid_device(policy: Option<Device>, actual: &str) -> bool {
    match policy {
        Some(Device::MetalOnly) => actual == "metal",
        Some(Device::Cpu) => actual == "cpu",
        Some(Device::CudaOnly) => actual == "cuda",
        Some(Device::CudaAuto) => matches!(actual, "cpu" | "cuda"),
        None => false,
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.release();
        if let Some(submission) = self.recovery.take() {
            submission.audio.retain();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };
    use voicepaste_core::{settings::Device, statistics::Measurement};
    #[test]
    fn readiness_enforces_exact_device_policy_including_no_metal_fallback() {
        assert!(valid_device(Some(Device::MetalOnly), "metal"));
        for device in ["cpu", "cuda", ""] {
            assert!(!valid_device(Some(Device::MetalOnly), device));
        }
        assert!(!valid_device(Some(Device::Cpu), "metal"));
        assert!(!valid_device(Some(Device::CudaAuto), "metal"));
    }

    #[test]
    fn cuda_timeout_attempts_cpu_and_preserves_audio_if_retry_cannot_start() {
        let mut fixture = Fixture::new();
        let path = fixture.pending();
        let worker = &mut fixture.worker;
        worker.actual_device = "cuda".into();
        worker.options.as_mut().unwrap().device = Device::CudaAuto;
        let original = &mut worker.pending.as_mut().unwrap().1.settings;
        original.device = Device::CudaAuto;
        original.model = "invalid-test-model".into();
        worker.deadline = Some(Instant::now());

        let Some(TranscriptionEvent::Failed { session, message }) = worker.poll() else {
            panic!("expected failed CPU initialization");
        };
        assert_eq!(session, Some(SessionId(3)));
        assert!(message.contains("Native worker timed out\nCPU INT8 retry failed:"));
        let recovery = worker.take_recovery().unwrap();
        assert_eq!(recovery.settings.device, Device::CudaAuto);
        assert_eq!(recovery.audio.path, path);
        assert!(path.is_file());
        assert!(worker.poll().is_none());
    }

    #[test]
    fn cpu_retry_initialization_cannot_recursively_retry_again() {
        let mut fixture = Fixture::new();
        fixture.pending();
        let worker = &mut fixture.worker;
        worker.options.as_mut().unwrap().device = Device::CudaAuto;
        worker.ready = false;
        worker.cuda_failure = Some("CUDA timed out".into());
        assert!(!worker.can_retry_on_cpu());
    }

    #[test]
    fn preflight_cpu_selection_cannot_retry_cuda_while_loading() {
        let mut fixture = Fixture::new();
        fixture.pending();
        let worker = &mut fixture.worker;
        worker.options.as_mut().unwrap().device = Device::CudaAuto;
        worker.initial_device = Some(Device::Cpu);
        worker.ready = false;
        assert!(!worker.can_retry_on_cpu());
    }

    #[test]
    fn cpu_notice_is_delivered_once_before_or_after_readiness_without_changing_auto() {
        for announce_before_ready in [false, true] {
            let mut fixture = Fixture::new();
            let worker = &mut fixture.worker;
            worker.options.as_mut().unwrap().device = Device::CudaAuto;
            worker.initial_device = Some(Device::Cpu);
            worker.notice = Some("Using CPU: not enough free GPU memory".into());
            if announce_before_ready {
                assert!(worker.take_notice().unwrap().contains("not enough"));
            }
            assert!(matches!(
                worker.receive(Response::Ready {
                    version: VERSION,
                    generation: Generation(7),
                    device: "cpu".into(),
                    mels: 80,
                    model_loading_us: 1,
                }),
                Some(TranscriptionEvent::Ready { .. })
            ));
            if !announce_before_ready {
                assert!(worker.take_notice().unwrap().contains("not enough"));
            }
            assert!(worker.take_notice().is_none());
            assert_eq!(worker.options.as_ref().unwrap().device, Device::CudaAuto);
        }
    }

    #[test]
    #[ignore = "requires VOICEPASTE_LIVE_PACKAGE with prepared large-v3-turbo CPU runtime; no downloads"]
    fn packaged_cpu_recovery_reuses_worker_for_subsequent_auto_chunks() {
        check_packaged_cpu_reuse(false);
    }

    #[test]
    #[ignore = "requires VOICEPASTE_LIVE_PACKAGE with prepared large-v3-turbo CPU runtime; no downloads"]
    fn packaged_low_vram_starts_cpu_without_cuda_and_reuses_auto_worker() {
        check_packaged_cpu_reuse(true);
    }

    fn check_packaged_cpu_reuse(preflight: bool) {
        let root = PathBuf::from(std::env::var_os("VOICEPASTE_LIVE_PACKAGE").unwrap());
        let mut settings = Settings::initial().unwrap();
        settings.model = "large-v3-turbo".into();
        settings.device = Device::CudaAuto;
        let temp = root.join("data/temp");
        let storage = Arc::new(Storage {
            root,
            temp: temp.clone(),
            settings: settings.clone(),
        });
        let mut worker = Worker::new(storage);
        let submission = |chunk| {
            let (path, file) = crate::adapters::unique_audio::create(
                &temp,
                "cpu-recovery-test",
                crate::adapters::files::private_options(),
            )
            .unwrap();
            let mut wav = hound::WavWriter::new(
                file,
                hound::WavSpec {
                    channels: 1,
                    sample_rate: 16000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for _ in 0..1600 {
                wav.write_sample(0i16).unwrap();
            }
            wav.finalize().unwrap();
            Submission {
                session: SessionId(1),
                chunk: Some(voicepaste_core::ChunkId(chunk)),
                audio: AudioFile { path },
                settings: settings.clone(),
                target: FocusTarget::current(),
            }
        };
        if preflight {
            // Inject only the memory snapshot; launch and IPC use real effects.
            worker
                .initialize_with_memory_query(&settings, |_| {
                    Ok(startup::MemoryBudget {
                        available: 0,
                        required: 1,
                    })
                })
                .unwrap();
            assert_eq!(worker.initial_device, Some(Device::Cpu));
            assert!(
                worker
                    .take_notice()
                    .unwrap()
                    .contains("not enough free GPU memory")
            );
            worker.submit(submission(1)).unwrap();
        } else {
            // Inject an eligible CUDA failure, then use a real packaged CPU
            // worker. No GPU allocation or intentionally stalled native call.
            worker.options = Some(TranscriptionOptions::from(&settings));
            worker.actual_device = "cuda".into();
            worker.ready = true;
            worker.next_request = 1;
            worker.pending = Some((RequestId(1), submission(1)));
            if let Some(TranscriptionEvent::Failed { message, .. }) =
                worker.retry_on_cpu("Injected CUDA timeout".into())
            {
                panic!("Cannot start packaged CPU recovery: {message}");
            }
        }
        let recovered_generation = worker.generation;
        for chunk in 1..=2 {
            if chunk == 2 {
                worker.submit(submission(chunk)).unwrap();
                assert_eq!(worker.generation, recovered_generation);
                assert!(worker.ready, "CPU worker must remain loaded between chunks");
            }
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                assert!(Instant::now() < deadline, "CPU recovery test timed out");
                match worker.poll() {
                    Some(TranscriptionEvent::Ready { device, .. }) => assert_eq!(device, "cpu"),
                    Some(TranscriptionEvent::Completed { chunk: actual, .. }) => {
                        assert_eq!(actual, Some(voicepaste_core::ChunkId(chunk)));
                        assert_eq!(worker.actual_device, "cpu");
                        break;
                    }
                    Some(TranscriptionEvent::Failed { message, .. }) => panic!("{message}"),
                    None => thread::sleep(Duration::from_millis(10)),
                }
            }
        }
        if preflight {
            assert!(
                worker.take_notice().is_none(),
                "CPU notice must not repeat per chunk"
            );
        }
        worker.release();
    }

    #[test]
    fn memory_errors_trigger_fallback_without_misclassifying_other_failures() {
        assert!(is_memory_error("CUDA failed with error out of memory"));
        assert!(is_memory_error("CUBLAS_STATUS_ALLOC_FAILED"));
        assert!(!is_memory_error("No speech detected"));
        assert!(!is_memory_error("Invalid audio format"));
    }

    struct Fixture {
        worker: Worker,
        root: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::current_exe()
                .unwrap()
                .parent()
                .unwrap()
                .join(format!(
                    "worker-state-test-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            fs::create_dir(&root).unwrap();
            #[cfg(target_os = "windows")]
            let storage = Arc::new(Storage::open(&root).unwrap());
            #[cfg(target_os = "macos")]
            let storage = Arc::new(
                Storage::open_at(
                    root.join("data"),
                    root.join("test.log"),
                    root.join("agent.plist"),
                    root.join("app"),
                )
                .unwrap(),
            );
            let mut worker = Worker::new(storage);
            worker.generation = Generation(7);
            worker.options = Some(TranscriptionOptions::from(&worker.storage.settings));
            Self { worker, root }
        }
        fn pending(&mut self) -> PathBuf {
            let path = self.worker.storage.temp.join("owned.wav");
            fs::write(&path, b"owned audio fixture, not microphone data").unwrap();
            self.worker.pending = Some((
                RequestId(11),
                Submission {
                    session: SessionId(3),
                    chunk: None,
                    audio: AudioFile { path: path.clone() },
                    settings: self.worker.storage.settings.clone(),
                    target: FocusTarget::current(),
                },
            ));
            self.worker.sent = true;
            self.worker.ready = true;
            self.worker.actual_device = "cpu".into();
            path
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.worker.release();
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn result(generation: u64, request: u64, session: u64) -> Response {
        Response::Result {
            generation: Generation(generation),
            id: RequestId(request),
            session: SessionId(session),
            text: "Привіт, бро".into(),
            measurement: Measurement {
                inference_us: 100,
                audio_samples: 16000,
                vad_us: None,
                preparation_us: Some(20),
            },
        }
    }

    #[test]
    fn matching_result_returns_metadata_and_releases_audio_without_paste() {
        let mut fixture = Fixture::new();
        let audio = fixture.pending();
        let event = fixture.worker.receive(result(7, 11, 3));
        assert!(
            matches!(event, Some(TranscriptionEvent::Completed { session: SessionId(3), text, statistics: Some(_), .. }) if text == "Привіт, бро")
        );
        assert!(!audio.exists());
        assert!(fixture.worker.pending.is_none());
        assert!(fixture.worker.deadline.is_none());
        assert!(!fixture.worker.sent);
    }

    #[test]
    fn live_empty_result_keeps_its_chunk_identity_and_cancel_deletes_disposable_audio() {
        let mut fixture = Fixture::new();
        fixture.pending();
        let (_, submission) = fixture.worker.pending.as_mut().unwrap();
        submission.settings.live_paste = Some(voicepaste_core::settings::LivePasteSettings {
            enabled: true,
            ..Default::default()
        });
        submission.chunk = Some(voicepaste_core::ChunkId(4));
        let mut response = result(7, 11, 3);
        if let Response::Result { text, .. } = &mut response {
            text.clear();
        }
        assert!(
            matches!(fixture.worker.receive(response), Some(TranscriptionEvent::Completed { chunk: Some(voicepaste_core::ChunkId(4)), text, statistics: None, .. }) if text.is_empty())
        );
        let audio = fixture.pending();
        fixture.worker.cancel_live();
        assert!(!audio.exists());
        assert!(fixture.worker.pending.is_none());
        assert!(fixture.worker.take_recovery().is_none());
    }

    #[test]
    fn file_transcription_still_rejects_empty_text_when_live_settings_are_enabled() {
        let mut fixture = Fixture::new();
        fixture.pending();
        fixture
            .worker
            .pending
            .as_mut()
            .unwrap()
            .1
            .settings
            .live_paste = Some(voicepaste_core::settings::LivePasteSettings {
            enabled: true,
            ..Default::default()
        });
        let mut response = result(7, 11, 3);
        if let Response::Result { text, .. } = &mut response {
            text.clear();
        }
        assert!(matches!(
            fixture.worker.receive(response),
            Some(TranscriptionEvent::Failed { .. })
        ));
    }

    #[test]
    fn rejected_submission_retains_its_audio_and_reports_its_path() {
        let mut fixture = Fixture::new();
        let pending = fixture.pending();
        let path = fixture.worker.storage.temp.join("rejected.wav");
        fs::write(&path, b"recording").unwrap();
        let submission = Submission {
            session: SessionId(4),
            chunk: None,
            audio: AudioFile { path: path.clone() },
            settings: fixture.worker.storage.settings.clone(),
            target: FocusTarget::current(),
        };
        let error = fixture.worker.submit(submission).unwrap_err();
        assert!(error.contains(&path.display().to_string()));
        assert_eq!(fs::read(path).unwrap(), b"recording");
        assert!(pending.exists());
    }

    #[test]
    fn worker_failure_returns_the_original_recording_for_retry() {
        let mut fixture = Fixture::new();
        let path = fixture.pending();
        assert!(matches!(
            fixture.worker.receive(Response::Error {
                generation: Generation(7),
                id: Some(RequestId(11)),
                message: "decoder failed".into(),
            }),
            Some(TranscriptionEvent::Failed {
                session: Some(SessionId(3)),
                ..
            })
        ));
        let mut submission = fixture.worker.take_recovery().unwrap();
        assert_eq!(submission.audio.path, path);
        assert_eq!(submission.session, SessionId(3));
        submission.settings.enable_vad = false;
        assert!(!submission.settings.enable_vad);
        assert!(path.exists());
        let retained = submission.audio.retain();
        assert!(retained.exists());
    }

    #[test]
    fn empty_result_keeps_recording_available_for_retry() {
        let mut fixture = Fixture::new();
        let path = fixture.pending();
        let mut response = result(7, 11, 3);
        if let Response::Result { text, .. } = &mut response {
            *text = "  ".into();
        }
        assert!(matches!(
            fixture.worker.receive(response),
            Some(TranscriptionEvent::Failed { .. })
        ));
        let submission = fixture.worker.take_recovery().unwrap();
        assert_eq!(submission.audio.path, path);
        assert!(path.exists());
        submission.audio.retain();
    }

    #[test]
    fn stale_generation_request_or_session_fail_and_retain_pending_audio() {
        for ids in [(6, 11, 3), (7, 10, 3), (7, 11, 2)] {
            let mut fixture = Fixture::new();
            let audio = fixture.pending();
            assert!(matches!(
                fixture.worker.receive(result(ids.0, ids.1, ids.2)),
                Some(TranscriptionEvent::Failed {
                    session: Some(SessionId(3)),
                    ..
                })
            ));
            assert!(audio.exists());
            assert!(!fixture.worker.ready);
        }
    }

    #[test]
    fn invalid_readiness_and_cuda_policy_fail_without_submission() {
        for (version, generation, mels, device) in [
            (VERSION + 1, 7, 80, "cuda"),
            (VERSION, 6, 80, "cuda"),
            (VERSION, 7, 81, "cuda"),
            (VERSION, 7, 80, "cpu"),
            (VERSION, 7, 80, "unknown"),
        ] {
            let mut fixture = Fixture::new();
            fixture.worker.options.as_mut().unwrap().device = Device::CudaOnly;
            assert!(matches!(
                fixture.worker.receive(Response::Ready {
                    version,
                    generation: Generation(generation),
                    mels,
                    device: device.into(),
                    model_loading_us: 20,
                }),
                Some(TranscriptionEvent::Failed { session: None, .. })
            ));
            assert!(!fixture.worker.ready);
        }
    }

    #[test]
    fn timeout_and_explicit_release_retain_owned_submission() {
        let mut fixture = Fixture::new();
        let audio = fixture.pending();
        fixture.worker.deadline = Some(Instant::now());
        assert!(matches!(
            fixture.worker.poll(),
            Some(TranscriptionEvent::Failed {
                session: Some(SessionId(3)),
                ..
            })
        ));
        assert!(audio.exists());
        fs::remove_file(audio).unwrap();
        let audio = fixture.pending();
        fixture.worker.release();
        assert!(audio.exists());
        assert!(fixture.worker.poll().is_none());
    }
}
