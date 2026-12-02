use crate::adapters::{
    audio::Microphone,
    models::Preparation,
    paste::{ClipboardPaste, FocusTarget},
    storage::Storage,
    worker::Worker,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use voicepaste_application::settings::SettingsBoundary;
use voicepaste_application::{Dictation, Transcription, TranscriptionEvent};
use voicepaste_core::settings::{Settings, TranscriptionOptions};
use voicepaste_core::{SessionId, State};

pub enum Command {
    Toggle {
        now: Duration,
        target: FocusTarget,
    },
    Cancel(SessionId),
    RecoveryChoice {
        session: SessionId,
        retry: bool,
    },
    SaveSettings {
        id: u64,
        settings: Settings,
    },
    Memory {
        id: u64,
    },
    ModelAvailability {
        id: u64,
        model: String,
    },
    Statistics {
        id: u64,
        filter: voicepaste_core::statistics::Filter,
    },
    ResetStatistics {
        id: u64,
    },
    DownloadModel {
        model: String,
    },
    CancelModelDownload {
        generation: u64,
    },
    Quit,
}
pub enum Event {
    PreparationStarted {
        generation: u64,
        model: String,
    },
    ModelPreparationFailed {
        model: String,
        message: String,
    },
    ModelPreparationCancelled {
        model: String,
    },
    ModelReady {
        model: String,
    },
    StatisticsReset {
        id: u64,
        result: Result<(), String>,
    },
    Statistics {
        id: u64,
        filter: voicepaste_core::statistics::Filter,
        result: Result<Vec<voicepaste_core::statistics::Summary>, String>,
    },
    ModelAvailability {
        id: u64,
        model: String,
        ready: bool,
    },
    State(State),
    Error(String),
    CaptureFailed(String),
    Recovery {
        session: SessionId,
        message: String,
    },
    CaptureCompleted,
    Info(String),
    SettingsSaved {
        id: u64,
        result: Result<Settings, String>,
    },
    Memory {
        id: u64,
        message: String,
    },
    ModelStatus {
        message: String,
        preparing: bool,
        downloading: bool,
    },
}

pub struct Runtime {
    pub commands: SyncSender<Command>,
    pub events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
    pub clock: Instant,
    pub levels: crossbeam_channel::Receiver<voicepaste_core::waveform::Measurement>,
    shutdown: Arc<AtomicBool>,
}

impl Runtime {
    pub fn start(
        storage: Arc<Storage>,
        capture_preview: bool,
        validate_settings: fn(&Settings) -> Result<(), String>,
    ) -> Result<Self, String> {
        let clock = Instant::now();
        let (meter, levels) = crossbeam_channel::bounded(voicepaste_core::waveform::CAPACITY);
        let (commands, receiver) = mpsc::sync_channel(8);
        let (sender, events) = mpsc::sync_channel(64);
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = shutdown.clone();
        let thread = thread::Builder::new()
            .name("dictation".into())
            .spawn(move || {
                let microphone = Microphone::new(storage.temp.clone(), meter, clock);
                let mut app = Dictation::new(microphone, validate_settings);
                let mut worker = Worker::new(storage.clone());
                let mut recovery: Option<voicepaste_application::Submission<crate::adapters::audio::AudioFile, FocusTarget>> = None;
                let mut statistics = crate::adapters::statistics::Statistics::open(&storage.root.join("data/transcription-stats.sqlite"));
                if let Err(error) = &statistics { storage.log(&format!("Transcription statistics unavailable: {error}")); }
                let mut paste = ClipboardPaste {
                    shutdown: thread_shutdown.clone(),
                };
                let mut preferences = SettingsBoundary::new(storage.settings.clone());
                let mut model_ready = capture_preview;
                let mut preparation_generation = 1u64;
                let mut preparation = if capture_preview { None } else {
                    prepare(&storage,preferences.current(),&sender,&thread_shutdown)
                };
                let mut last_progress = Instant::now();
                if preparation.is_some() && !reliable(&sender, Event::PreparationStarted { generation: preparation_generation, model: preferences.current().model.clone() }, &thread_shutdown) { return; }
                loop {
                    if thread_shutdown.load(Ordering::Acquire) {
                        if app.live_session().is_some() {
                            storage.log(&fail_live(&mut app, &mut worker, "Live dictation stopped by shutdown".into()));
                        }
                        // Stop capture before disk commits or native-child waits;
                        // quitting must not keep the microphone live behind UI teardown.
                        if let Err(error)=app.shutdown(){storage.log(&error);}
                        // An accepted Save remains a persistence obligation even
                        // when OS Quit ends the UI before its completion arrives.
                        while let Ok(command)=receiver.try_recv(){
                            if let Command::SaveSettings{settings,..}=command
                                && let Err(error)=voicepaste_application::settings::save(&*storage,settings,validate_settings){storage.log(&format!("Settings save during shutdown failed: {error}"));}
                        }
                        break;
                    }
                    // Commit deferred preferences before accepting another Start,
                    // including the first command after a transcription finished.
                    let previous = preferences.current().clone();
                    if preferences.apply_at_idle(app.state() == State::Idle) {
                        let current = preferences.current();
                        if previous.model != current.model || TranscriptionOptions::from(&previous) != TranscriptionOptions::from(current) || !current.keep_in_memory {
                            worker.release();
                        }
                        if (previous.model != current.model || previous.device != current.device) && !capture_preview {
                            drop(preparation.take()); model_ready=false;
                            preparation_generation = preparation_generation.checked_add(1).expect("Preparation generation exhausted");
                            if !reliable(&sender, Event::PreparationStarted { generation: preparation_generation, model: current.model.clone() }, &thread_shutdown) { break; }
                            preparation=prepare(&storage,current,&sender,&thread_shutdown);
                        } else if model_ready && !capture_preview && current.keep_in_memory
                            && let Err(error) = worker.preload(current) { report(&storage,&sender,error); }
                    }
                    match receiver.recv_timeout(Duration::from_millis(100)) {
                        Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Ok(Command::CancelModelDownload { generation }) => {
                            if !current_preparation(generation, preparation_generation, preparation.is_some()) { continue; }
                            if preparation.is_some(){
                                drop(preparation.take());model_ready=false;
                                if !reliable(&sender, Event::ModelPreparationCancelled { model: preferences.current().model.clone() }, &thread_shutdown) { break; }
                                if !reliable(&sender, Event::ModelStatus{message:"Model preparation cancelled; partial download retained".into(),preparing:false,downloading:false}, &thread_shutdown) { break; }
                            }
                        }
                        Ok(Command::DownloadModel { model }) => {
                            if app.state()!=State::Idle {report(&storage,&sender,"Wait until dictation is idle before downloading a model".into());continue;}
                            if model != preferences.current().model || preparation.is_some() { continue; }
                            worker.release();drop(preparation.take());model_ready=false;
                            preparation_generation = preparation_generation.checked_add(1).expect("Preparation generation exhausted");
                            if !reliable(&sender, Event::PreparationStarted { generation: preparation_generation, model }, &thread_shutdown) { break; }
                            match crate::adapters::models::Preparation::start_with_download(storage.root.clone(),preferences.current(),true) {
                                Ok(task)=>preparation=Some(task),
                                Err(error)=>{
                                    storage.log(&error);
                                    if !reliable(&sender, Event::ModelStatus { message: error.clone(), preparing:false, downloading:false }, &thread_shutdown) { break; }
                                    if !reliable(&sender, Event::ModelPreparationFailed { model:preferences.current().model.clone(), message:error }, &thread_shutdown) { break; }
                                },
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                        Ok(Command::SaveSettings { id, settings }) => {
                            let result = voicepaste_application::settings::save(&*storage, settings, validate_settings);
                            if let Ok(settings) = &result { preferences.saved(settings.clone()); }
                            if !reliable(&sender, Event::SettingsSaved { id, result }, &thread_shutdown) { break; }
                        }
                        Ok(Command::Memory { id }) => { let _ = sender.try_send(Event::Memory { id, message: worker.memory_status() }); }
                        Ok(Command::Statistics { id, filter }) => {
                            let result = statistics.as_ref().map_err(Clone::clone).and_then(|db| db.query(&filter));
                            if !reliable(&sender, Event::Statistics { id, filter, result }, &thread_shutdown) { break; }
                        }
                        Ok(Command::ResetStatistics { id }) => {
                            let result = statistics.as_mut().map_err(|error| error.clone()).and_then(|db| db.reset());
                            if let Err(error) = &result { storage.log(&format!("Statistics reset failed: {error}")); }
                            if !reliable(&sender, Event::StatisticsReset { id, result }, &thread_shutdown) { break; }
                        }
                        Ok(Command::ModelAvailability { id, model }) => {
                            // Read-only inventory; never provisions or loads a draft selection.
                            let ready = crate::adapters::models::local_path(&storage.root, &model).is_ok();
                            if !reliable(&sender, Event::ModelAvailability { id, model, ready }, &thread_shutdown) { break; }
                        }
                        Ok(Command::Cancel(id)) => {
                            let cancel_live = app.live_session() == Some(id);
                            if let Err(error) = app.cancel(id) {
                                report(&storage, &sender, error);
                            }
                            if cancel_live { worker.cancel_live(); }
                            if !reliable(&sender, Event::State(app.state()), &thread_shutdown) { break; }
                        }
                        Ok(Command::RecoveryChoice { session, retry }) => {
                            if recovery.as_ref().is_some_and(|s| s.session == session) {
                                let mut submission = recovery.take().expect("matching recovery");
                                if retry {
                                    submission.settings.enable_vad = false;
                                    if let Err(error) = worker.submit(submission) {
                                        if let Some(submission) = worker.take_recovery() { submission.audio.retain(); }
                                        app.complete(session);
                                        report(&storage, &sender, error);
                                    }
                                } else {
                                    let path = submission.audio.retain();
                                    app.complete(session);
                                    report(&storage, &sender, format!("Recording retained for recovery: {}", path.display()));
                                }
                                if !reliable(&sender, Event::State(app.state()), &thread_shutdown) { break; }
                            }
                        }
                        Ok(Command::Toggle { now, target }) => {
                            if preferences.current().debug_logging {
                                storage.log(&format!("Toggle at {} ms; before {:?}", now.as_millis(), app.state()));
                            }
                            if !model_ready {
                                let _ = sender.try_send(Event::Info("Model is not ready. Check Settings for status; start recording again to retry a failed download. Partial files are retained.".into()));
                                continue;
                            }
                            let was_recording = matches!(app.state(), State::Recording(_));
                            let mut session_settings = preferences.current().clone();
                            if capture_preview {
                                session_settings.live_paste = Some(voicepaste_core::settings::LivePasteSettings {
                                    enabled: false,
                                    ..Default::default()
                                });
                            }
                            match app.toggle(now, &session_settings, target) {
                                Ok(Some(submission)) => {
                                    let id = submission.session;
                                    if !reliable(&sender, Event::State(app.state()), &thread_shutdown) { break; }
                                    if capture_preview {
                                        match submission.audio.remove() {
                                            Ok(()) => {
                                                let _ = sender.try_send(Event::CaptureCompleted);
                                            }
                                            Err(error) => report(&storage, &sender, error),
                                        }
                                        app.complete(id);
                                    } else if let Err(error) = worker.submit(submission) {
                                        if let Some(submission) = worker.take_recovery() {
                                            if submission.settings.enable_vad {
                                                storage.log(&error);
                                                recovery = Some(submission);
                                                if !reliable(&sender, Event::Recovery { session: id, message: error }, &thread_shutdown) { break; }
                                            } else {
                                                submission.audio.retain();
                                                app.complete(id);
                                                report(&storage, &sender, error);
                                            }
                                        } else {
                                            app.complete(id);
                                            report(&storage, &sender, error);
                                        }
                                    }
                                }
                                Ok(None) => {
                                    if !capture_preview
                                        && matches!(app.state(), State::Recording(_))
                                        && let Err(error) = worker.preload(preferences.current())
                                    {
                                        report(&storage, &sender, error);
                                    }
                                }
                                Err(error) if was_recording => {
                                    let error = if app.live_session().is_some() { fail_live(&mut app, &mut worker, error) } else { error };
                                    if !report_capture_failure(&storage, &sender, &thread_shutdown, error) { break; }
                                }
                                Err(error) => report(&storage, &sender, error),
                            }
                            if !reliable(&sender, Event::State(app.state()), &thread_shutdown) { break; }
                            if preferences.current().debug_logging {
                                storage.log(&format!("Toggle finished; state {:?}", app.state()));
                            }
                        }
                    }
                    if let Some(result) = preparation.as_mut().and_then(Preparation::poll) {
                        if let Some(task) = &preparation {
                            storage.log(&format!("Model preparation: {}; network_download={}", task.progress.snapshot(), task.progress.downloading()));
                        }
                        drop(preparation.take());
                        model_ready = result.is_ok();
                        if model_ready && !reliable(&sender, Event::ModelReady { model: preferences.current().model.clone() }, &thread_shutdown) { break; }
                        let message = match result {
                            Ok(_) => format!("{} is ready (verified model and runtime)", preferences.current().model),
                            Err(error) => {
                                storage.log(&error);
                                let event = if error.contains("cancelled") {
                                    Event::ModelPreparationCancelled { model: preferences.current().model.clone() }
                                } else {
                                    Event::ModelPreparationFailed { model: preferences.current().model.clone(), message: format!("Could not prepare the selected model and inference runtime. Verified files and resumable downloads are retained. Try Start recording again to retry.\n\n{error}") }
                                };
                                if !reliable(&sender, event, &thread_shutdown) { break; }
                                error
                            },
                        };
                        if !reliable(&sender,Event::ModelStatus {message,preparing:false,downloading:false},&thread_shutdown) { break; }
                        if model_ready && preferences.current().keep_in_memory
                            && let Err(error) = worker.preload(preferences.current()) { report(&storage,&sender,error); }
                    }
                    if last_progress.elapsed() >= Duration::from_millis(250) {
                        if let Some(task) = &preparation { let _ = sender.try_send(Event::ModelStatus { message:task.progress.snapshot(), preparing:true, downloading:task.progress.downloading() }); }
                        last_progress=Instant::now();
                    }
                    let before_live = app.state();
                    if !capture_preview && let Some(result) = app.poll_live(&mut paste) {
                        let result = result.and_then(|submission| worker.submit(submission));
                        if let Err(error) = result {
                            let error = fail_live(&mut app, &mut worker, error);
                            storage.log(&error);
                            if !reliable(&sender, Event::State(app.state()), &thread_shutdown)
                                || !reliable(&sender, Event::Error(error), &thread_shutdown) { break; }
                        }
                    }
                    if app.state() != before_live && !reliable(&sender, Event::State(app.state()), &thread_shutdown) { break; }
                    while let Some(event) = worker.poll() {
                        match event {
                            TranscriptionEvent::Ready { device, statistics: sample } => {
                                if let Some(sample) = sample
                                    && let Err(error) = statistics.as_ref().map_err(Clone::clone).and_then(|db| db.record_load(&sample))
                                {
                                    storage.log(&format!("Model loading statistics not recorded: {error}"));
                                }
                                storage.log(&format!("Native worker ready on {device}"));
                                if preferences.current().device
                                    == voicepaste_core::settings::Device::CudaAuto
                                    && device == "cpu"
                                {
                                    let _ = sender.try_send(Event::Info(
                                            "CUDA Auto is using CPU INT8".into(),
                                    ));
                                }
                            }
                            TranscriptionEvent::Completed {
                                session,
                                chunk,
                                text,
                                target,
                                shortcut,
                                statistics: sample,
                            } => {
                                let accepted = app.accepts(session, chunk);
                                let is_live = app.live_session() == Some(session);
                                let adaptation = sample.as_ref().map_or(Ok(false), |sample|
                                    app.note_live_decode(session, chunk, sample.measurement));
                                if matches!(&adaptation, Ok(true)) {
                                    storage.log("Live phrase decoding fell behind twice; using bounded 30-second phrases until Stop");
                                }
                                if let Err(error) = adaptation.and_then(|_|
                                    app.deliver_result(session, chunk, &text, target, shortcut, &mut paste))
                                {
                                    if is_live {
                                        let error = fail_live(&mut app, &mut worker, error);
                                        storage.log(&error);
                                        if !reliable(&sender, Event::State(app.state()), &thread_shutdown)
                                            || !reliable(&sender, Event::Error(error), &thread_shutdown) { break; }
                                    } else { report(&storage, &sender, error); }
                                }
                                if accepted && let Some(sample) = sample
                                    && let Err(error) = statistics.as_ref().map_err(Clone::clone).and_then(|db| db.record(&sample))
                                {
                                    storage.log(&format!("Transcription statistics not recorded: {error}"));
                                }
                                if !reliable(&sender, Event::State(app.state()), &thread_shutdown) { break; }
                            }
                            TranscriptionEvent::Failed { session, message } => {
                                if app.live_session().is_some() && session.is_none_or(|id| app.live_session() == Some(id)) {
                                    let message = fail_live(&mut app, &mut worker, message);
                                    storage.log(&message);
                                    if !reliable(&sender, Event::State(app.state()), &thread_shutdown)
                                        || !reliable(&sender, Event::Error(message), &thread_shutdown) { break; }
                                    continue;
                                }
                                let failed = worker.take_recovery();
                                if let Some(submission) = failed {
                                    if app.state() == State::Transcribing(submission.session) && submission.settings.enable_vad {
                                        let id = submission.session;
                                        storage.log(&message);
                                        recovery = Some(submission);
                                        if !reliable(&sender, Event::Recovery { session: id, message }, &thread_shutdown) { break; }
                                        continue;
                                    }
                                    let path = submission.audio.retain();
                                    storage.log(&format!("Recording retained for recovery: {}", path.display()));
                                }
                                if let Some(session) = session {
                                    app.complete(session);
                                }
                                report(&storage, &sender, message);
                                if !reliable(&sender, Event::State(app.state()), &thread_shutdown) { break; }
                            }
                        }
                    }
                    if !preferences.current().keep_in_memory && app.state() == State::Idle {
                        worker.release();
                    }
                    let was_live = app.live_session().is_some();
                    if let Some(result) = app.finish_failed_recording() {
                        if was_live { worker.cancel_live(); }
                        let message = match result {
                            Ok(audio) => format!("Recording interrupted.\n\nRecording saved to:\n{}", audio.retain().display()),
                            Err(error) => error,
                        };
                        if !report_capture_failure(&storage, &sender, &thread_shutdown, message) { break; }
                    }
                }
                if app.live_session().is_some() {
                    storage.log(&fail_live(&mut app, &mut worker, "Live dictation stopped by shutdown".into()));
                }
                if let Some(submission) = recovery.take() {
                    let path = submission.audio.retain();
                    storage.log(&format!("Recording retained for recovery: {}", path.display()));
                }
                if let Err(error) = app.shutdown() {
                    storage.log(&error);
                }
                drop(preparation);
                worker.release();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            commands,
            events,
            thread: Some(thread),
            clock,
            levels,
            shutdown,
        })
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        // The flag is authoritative, even with a full command queue. Wake an
        // idle receiver if possible; never block shutdown trying to enqueue Quit.
        let _ = self.commands.try_send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn fail_live(
    app: &mut Dictation<Microphone, FocusTarget>,
    worker: &mut Worker,
    mut message: String,
) -> String {
    let recording = app.abort_live();
    worker.cancel_live();
    // A failed chunk is not a safe replay source after earlier phrases were pasted.
    // Preserve the complete original, without offering automatic whole-session retry.
    drop(worker.take_recovery());
    if let Some(result) = recording {
        match result {
            Ok(audio) => message.push_str(&format!(
                "\nOriginal recording retained for recovery:\n{}",
                audio.retain().display()
            )),
            Err(error) => message.push_str(&format!("\n{error}")),
        }
    }
    message
}

fn reliable(sender: &SyncSender<Event>, mut event: Event, shutdown: &AtomicBool) -> bool {
    loop {
        if shutdown.load(Ordering::Acquire) {
            return false;
        }
        match sender.try_send(event) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(returned)) => {
                event = returned;
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn report(storage: &Storage, sender: &SyncSender<Event>, error: String) {
    storage.log(&error);
    let _ = sender.try_send(Event::Error(error));
}

fn report_capture_failure(
    storage: &Storage,
    sender: &SyncSender<Event>,
    shutdown: &AtomicBool,
    error: String,
) -> bool {
    storage.log(&error);
    reliable(sender, Event::State(State::Idle), shutdown)
        && reliable(sender, Event::CaptureFailed(error), shutdown)
}

fn current_preparation(requested: u64, current: u64, active: bool) -> bool {
    active && requested == current
}

fn prepare(
    storage: &Storage,
    settings: &Settings,
    sender: &SyncSender<Event>,
    shutdown: &AtomicBool,
) -> Option<Preparation> {
    match Preparation::start_with_download(storage.root.clone(), settings, true) {
        Ok(task) => Some(task),
        Err(error) => {
            storage.log(&error);
            let _ = reliable(
                sender,
                Event::ModelStatus {
                    message: error.clone(),
                    preparing: false,
                    downloading: false,
                },
                shutdown,
            );
            let _ = reliable(
                sender,
                Event::ModelPreparationFailed {
                    model: settings.model.clone(),
                    message: error,
                },
                shutdown,
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_cannot_target_a_replacement_or_finished_preparation() {
        assert!(current_preparation(1, 1, true));
        assert!(!current_preparation(1, 2, true));
        assert!(!current_preparation(1, 1, false));
        assert!(!current_preparation(2, 3, true)); // retry of the same model
    }

    #[test]
    fn full_event_queue_does_not_prevent_shutdown_or_receiver_disconnect() {
        for disconnected in [false, true] {
            let (sender, receiver) = mpsc::sync_channel(1);
            let mut receiver = Some(receiver);
            assert!(sender.try_send(Event::CaptureCompleted).is_ok());
            let shutdown = Arc::new(AtomicBool::new(false));
            let signal = shutdown.clone();
            let (done, completed) = mpsc::channel();
            let task = thread::spawn(move || {
                done.send(reliable(&sender, Event::CaptureCompleted, &signal))
                    .unwrap();
            });
            if disconnected {
                drop(receiver.take());
            } else {
                shutdown.store(true, Ordering::Release);
            }
            let result = completed.recv_timeout(Duration::from_secs(1));
            // Always unblock the thread before joining, including a failed check.
            shutdown.store(true, Ordering::Release);
            drop(receiver);
            task.join().unwrap();
            assert!(!result.unwrap());
        }
    }

    #[test]
    fn shutdown_does_not_block_on_a_full_command_queue() {
        let (commands, receiver) = mpsc::sync_channel(1);
        commands.send(Command::Quit).unwrap();
        let (_, events) = mpsc::sync_channel(1);
        let (_, levels) = crossbeam_channel::bounded(1);
        let shutdown = Arc::new(AtomicBool::new(false));
        let mut runtime = Runtime {
            commands,
            events,
            thread: None,
            clock: Instant::now(),
            levels,
            shutdown: shutdown.clone(),
        };
        let (done, completed) = mpsc::channel();
        let task = thread::spawn(move || {
            runtime.shutdown();
            done.send(()).unwrap();
        });
        let result = completed.recv_timeout(Duration::from_secs(1));
        // Unblock the old implementation before joining even when it fails.
        drop(receiver);
        task.join().unwrap();
        assert!(
            result.is_ok(),
            "shutdown waited for space in the command queue"
        );
        assert!(shutdown.load(Ordering::Acquire));
    }
}
