use std::time::Duration;
mod live;
pub mod settings;
use live::Live;
pub use voicepaste_core::phrases::LiveChunk;
pub type FinishedLive<A> = (A, Vec<LiveChunk<A>>);
use voicepaste_core::{
    SessionId, State,
    settings::{PasteShortcut, Settings},
};

/// The consumer carries an adapter-owned target by value, without interpreting
/// it. Native identities never enter application logic; live delivery clones only
/// adapter-provided borrowed snapshots, while regular delivery transfers ownership.
pub trait Paste<T> {
    fn paste(&mut self, text: &str, target: T, shortcut: PasteShortcut) -> Result<(), String>;

    /// Deferred means no paste keystroke was posted and retrying is safe.
    /// Posted acknowledges dispatch only, not acceptance by an arbitrary editor.
    /// An error may be ambiguous and must not be retried automatically.
    fn paste_live(
        &mut self,
        text: &str,
        target: T,
        shortcut: PasteShortcut,
    ) -> Result<LivePaste, String> {
        self.paste(text, target, shortcut)
            .map(|()| LivePaste::Posted)
    }
}

pub enum LivePaste {
    Posted,
    Deferred(String),
}

pub enum TranscriptionEvent<T> {
    Ready {
        device: String,
        statistics: Option<voicepaste_core::statistics::ModelLoad>,
    },
    Completed {
        session: SessionId,
        chunk: Option<voicepaste_core::ChunkId>,
        text: String,
        target: T,
        shortcut: PasteShortcut,
        statistics: Option<voicepaste_core::statistics::Sample>,
    },
    Failed {
        session: Option<SessionId>,
        message: String,
    },
}

pub trait Transcription<A, T> {
    fn preload(&mut self, settings: &Settings) -> Result<(), String>;
    fn submit(&mut self, submission: Submission<A, T>) -> Result<(), String>;
    fn poll(&mut self) -> Option<TranscriptionEvent<T>>;
    fn release(&mut self);
}

pub trait AudioCapture {
    type Recording;
    type Audio;
    fn start(&mut self, session: SessionId) -> Result<Self::Recording, String>;
    fn finish(&mut self, recording: Self::Recording) -> Result<Self::Audio, String>;
    fn discard(&mut self, recording: Self::Recording) -> Result<(), String>;
    fn failed(&self, recording: &Self::Recording) -> bool;
    fn start_live(
        &mut self,
        _: SessionId,
        _: voicepaste_core::settings::LivePasteSettings,
    ) -> Result<Self::Recording, String> {
        Err("Live segmentation is not supported by this audio adapter".into())
    }
    fn next_chunk(
        &mut self,
        _: &mut Self::Recording,
    ) -> Option<Result<LiveChunk<Self::Audio>, String>> {
        None
    }
    fn lengthen_live_phrases(&mut self, _: &mut Self::Recording) -> Result<(), String> {
        Err("Adaptive live segmentation is not supported by this audio adapter".into())
    }
    fn finish_live(&mut self, _: Self::Recording) -> Result<FinishedLive<Self::Audio>, String> {
        Err("Live segmentation is not supported by this audio adapter".into())
    }
}

pub struct Submission<A, T> {
    pub session: SessionId,
    pub chunk: Option<voicepaste_core::ChunkId>,
    pub audio: A,
    pub settings: Settings,
    pub target: T,
}

struct Active<R, T> {
    id: SessionId,
    recording: R,
    settings: Settings,
    target: T,
}

pub struct Dictation<C: AudioCapture, T> {
    capture: C,
    validate_settings: fn(&Settings) -> Result<(), String>,
    state: State,
    active: Option<Active<C::Recording, T>>,
    next_id: u64,
    last_toggle: Option<Duration>,
    live: Option<Live<C::Audio, T>>,
}

impl<C: AudioCapture, T> Dictation<C, T> {
    pub fn new(capture: C, validate_settings: fn(&Settings) -> Result<(), String>) -> Self {
        Self {
            capture,
            validate_settings,
            state: State::Idle,
            active: None,
            next_id: 0,
            last_toggle: None,
            live: None,
        }
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn finish_failed_recording(&mut self) -> Option<Result<C::Audio, String>> {
        let active = self
            .active
            .take_if(|active| self.capture.failed(&active.recording))?;
        self.state = State::Idle;
        self.live = None;
        Some(self.capture.finish(active.recording))
    }

    pub fn toggle(
        &mut self,
        now: Duration,
        settings: &Settings,
        target: T,
    ) -> Result<Option<Submission<C::Audio, T>>, String> {
        if self
            .last_toggle
            .is_some_and(|last| now.saturating_sub(last) < Duration::from_millis(300))
        {
            return Ok(None);
        }
        self.last_toggle = Some(now);
        match self.state {
            State::Idle => {
                (self.validate_settings)(settings)?;
                self.next_id = self
                    .next_id
                    .checked_add(1)
                    .ok_or("Session counter exhausted")?;
                let id = SessionId(self.next_id);
                let live = settings.live_paste.unwrap_or_default();
                let recording = if live.enabled {
                    self.capture.start_live(id, live)?
                } else {
                    self.capture.start(id)?
                };
                self.live = live.enabled.then(|| Live::new(id, live.paste_on_stop));
                self.active = Some(Active {
                    id,
                    recording,
                    settings: settings.clone(),
                    target,
                });
                self.state = State::Recording(id);
                Ok(None)
            }
            State::Recording(_) => {
                let active = self.active.take().ok_or("Missing recording owner")?;
                self.state = State::Idle;
                if let Some(live) = &mut self.live {
                    let (audio, chunks) = self.capture.finish_live(active.recording)?;
                    live.ended = Some((audio, active.settings, active.target));
                    self.state = State::Draining(active.id);
                    return live.enqueue(chunks).map(|()| None);
                }
                let audio = self.capture.finish(active.recording)?;
                self.state = State::Transcribing(active.id);
                Ok(Some(Submission {
                    session: active.id,
                    chunk: None,
                    audio,
                    settings: active.settings,
                    target: active.target,
                }))
            }
            State::Transcribing(_) | State::Draining(_) => Ok(None),
        }
    }

    pub fn cancel(&mut self, id: SessionId) -> Result<(), String> {
        if self.state != State::Recording(id) && self.live_session() != Some(id) {
            return Ok(());
        }
        self.state = State::Idle;
        self.live = None;
        if let Some(active) = self.active.take() {
            self.capture.discard(active.recording)?;
        }
        Ok(())
    }

    // Only a matching completion permits paste. A stale response cannot finish a
    // newer session; the adapter must check this before clipboard mutation.
    pub fn complete(&mut self, id: SessionId) -> bool {
        if self.live.is_some() {
            return false;
        }
        if self.state != State::Transcribing(id) {
            return false;
        }
        self.state = State::Idle;
        true
    }

    pub fn deliver(
        &mut self,
        id: SessionId,
        text: &str,
        target: T,
        shortcut: PasteShortcut,
        paste: &mut impl Paste<T>,
    ) -> Result<bool, String> {
        self.deliver_result(id, None, text, target, shortcut, paste)
    }

    pub fn deliver_result(
        &mut self,
        id: SessionId,
        chunk: Option<voicepaste_core::ChunkId>,
        text: &str,
        target: T,
        shortcut: PasteShortcut,
        paste: &mut impl Paste<T>,
    ) -> Result<bool, String> {
        if let Some(live) = &mut self.live {
            if live.id != id || chunk.is_none() || live.in_flight.map(|pending| pending.id) != chunk
            {
                return Ok(false);
            }
            let pending = live.in_flight.take().ok_or("Missing live decode")?;
            let text = text.trim();
            if matches!(pending.kind, live::DecodeKind::Preview { .. }) {
                live.preview(text);
                return Ok(true);
            }
            live.tentative.clear();
            live.single_text = None;
            live.append_text(text)?;
            if !text.is_empty() && !live.paste_on_stop {
                live.try_paste(target, shortcut, paste)?;
            }
            return Ok(true);
        }
        if chunk.is_some() {
            return Ok(false);
        }
        if !self.complete(id) {
            return Ok(false);
        }
        if text.trim().is_empty() {
            return Err("No speech detected".into());
        }
        paste.paste(text, target, shortcut)?;
        Ok(true)
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        self.state = State::Idle;
        self.live = None;
        if let Some(active) = self.active.take() {
            self.capture.discard(active.recording)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    fn once_after_stop_settings() -> Settings {
        let mut settings = Settings::initial().unwrap();
        settings.live_paste = Some(voicepaste_core::settings::LivePasteSettings {
            enabled: false,
            ..Default::default()
        });
        settings
    }

    // Intentionally neither Copy, Clone nor Default, and not an OS identifier.
    struct Target {
        name: &'static str,
        released: Rc<RefCell<Vec<&'static str>>>,
    }
    impl Drop for Target {
        fn drop(&mut self) {
            self.released.borrow_mut().push(self.name);
        }
    }
    struct TargetPaste(Vec<&'static str>);
    impl Paste<Target> for TargetPaste {
        fn paste(&mut self, _: &str, target: Target, _: PasteShortcut) -> Result<(), String> {
            self.0.push(target.name);
            Ok(())
        }
    }

    #[test]
    fn dictation_uses_injected_catalog_validation() {
        fn validate(settings: &Settings) -> Result<(), String> {
            let mut model = voicepaste_core::models::catalog()?.remove(0);
            model.name = "exclusive-model".into();
            settings.validate_with_models(&[model])
        }
        let mut settings = once_after_stop_settings();
        settings.model = "exclusive-model".into();
        let mut app = Dictation::new(Capture, validate);
        app.toggle(Duration::ZERO, &settings, ()).unwrap();
        assert!(matches!(app.state(), State::Recording(_)));
        app.shutdown().unwrap();
        let mut windows = Dictation::new(Capture, Settings::validate);
        assert!(windows.toggle(Duration::ZERO, &settings, ()).is_err());
        assert_eq!(windows.state(), State::Idle);
    }

    #[test]
    fn opaque_target_moves_from_start_through_completion_and_is_released_once() {
        let released = Rc::new(RefCell::new(Vec::new()));
        let target = |name| Target {
            name,
            released: released.clone(),
        };
        let settings = once_after_stop_settings();
        let mut app = Dictation::new(Capture, Settings::validate);
        let mut paste = TargetPaste(Vec::new());
        app.toggle(Duration::ZERO, &settings, target("start"))
            .unwrap();
        app.toggle(Duration::from_millis(10), &settings, target("debounced"))
            .unwrap();
        let submission = app
            .toggle(Duration::from_secs(1), &settings, target("stop"))
            .unwrap()
            .unwrap();
        assert_eq!(&*released.borrow(), &["debounced", "stop"]);
        assert_eq!(submission.target.name, "start");
        assert!(
            !app.deliver(
                SessionId(99),
                "stale",
                target("stale"),
                settings.paste_shortcut,
                &mut paste
            )
            .unwrap()
        );
        assert!(paste.0.is_empty());
        assert!(
            app.deliver(
                submission.session,
                "Привіт",
                submission.target,
                settings.paste_shortcut,
                &mut paste
            )
            .unwrap()
        );
        assert_eq!(paste.0, ["start"]);
        assert_eq!(
            &*released.borrow(),
            &["debounced", "stop", "stale", "start"]
        );
    }

    #[test]
    fn cancel_and_shutdown_release_owned_targets_without_paste() {
        let released = Rc::new(RefCell::new(Vec::new()));
        let target = |name| Target {
            name,
            released: released.clone(),
        };
        let settings = once_after_stop_settings();
        let mut app = Dictation::new(Capture, Settings::validate);
        app.toggle(Duration::ZERO, &settings, target("cancel"))
            .unwrap();
        app.cancel(SessionId(1)).unwrap();
        app.toggle(Duration::from_secs(1), &settings, target("shutdown"))
            .unwrap();
        app.shutdown().unwrap();
        assert_eq!(&*released.borrow(), &["cancel", "shutdown"]);
    }
    struct Clipboard {
        calls: usize,
        fail: bool,
    }
    impl Paste<usize> for Clipboard {
        fn paste(&mut self, _: &str, _: usize, _: PasteShortcut) -> Result<(), String> {
            self.calls += 1;
            if self.fail {
                Err("Injection blocked; clipboard retained".into())
            } else {
                Ok(())
            }
        }
    }
    #[test]
    fn stale_and_empty_results_never_mutate_clipboard() {
        let mut app = Dictation::new(Capture, Settings::validate);
        let settings = once_after_stop_settings();
        let mut paste = Clipboard {
            calls: 0,
            fail: false,
        };
        app.toggle(Duration::ZERO, &settings, 1).unwrap();
        let submission = app
            .toggle(Duration::from_secs(1), &settings, 1)
            .unwrap()
            .unwrap();
        assert!(
            !app.deliver(
                SessionId(999),
                "late",
                1,
                settings.paste_shortcut,
                &mut paste
            )
            .unwrap()
        );
        assert_eq!(app.state(), State::Transcribing(submission.session));
        assert!(
            app.deliver(
                submission.session,
                "  ",
                1,
                settings.paste_shortcut,
                &mut paste
            )
            .is_err()
        );
        assert_eq!(paste.calls, 0);
        assert_eq!(app.state(), State::Idle);
    }
    #[test]
    fn failed_paste_recovers_without_repeating_injection() {
        let mut app = Dictation::new(Capture, Settings::validate);
        let settings = once_after_stop_settings();
        let mut paste = Clipboard {
            calls: 0,
            fail: true,
        };
        app.toggle(Duration::ZERO, &settings, 1).unwrap();
        let submission = app
            .toggle(Duration::from_secs(1), &settings, 1)
            .unwrap()
            .unwrap();
        assert!(
            app.deliver(
                submission.session,
                "Привіт",
                1,
                settings.paste_shortcut,
                &mut paste
            )
            .is_err()
        );
        assert_eq!(paste.calls, 1);
        assert_eq!(app.state(), State::Idle);
        assert!(
            !app.deliver(
                submission.session,
                "duplicate",
                1,
                settings.paste_shortcut,
                &mut paste
            )
            .unwrap()
        );
        assert_eq!(paste.calls, 1);
    }
    struct Capture;
    impl AudioCapture for Capture {
        type Recording = SessionId;
        type Audio = SessionId;
        fn start(&mut self, id: SessionId) -> Result<SessionId, String> {
            Ok(id)
        }
        fn finish(&mut self, id: SessionId) -> Result<SessionId, String> {
            Ok(id)
        }
        fn discard(&mut self, _: SessionId) -> Result<(), String> {
            Ok(())
        }
        fn failed(&self, _: &SessionId) -> bool {
            false
        }
    }
    #[test]
    fn debounce_snapshot_busy_and_stale_completion() {
        let mut app = Dictation::new(Capture, Settings::validate);
        let settings = once_after_stop_settings();
        app.toggle(Duration::ZERO, &settings, 42).unwrap();
        app.toggle(Duration::from_millis(299), &settings, 43)
            .unwrap();
        assert_eq!(app.state(), State::Recording(SessionId(1)));
        let mut changed = settings.clone();
        changed.beam_size = 7;
        let audio = app
            .toggle(Duration::from_millis(300), &changed, 43)
            .unwrap()
            .unwrap();
        assert_eq!(audio.settings, settings);
        assert_eq!(audio.target, 42);
        assert!(
            app.toggle(Duration::from_secs(1), &settings, 0)
                .unwrap()
                .is_none()
        );
        assert!(!app.complete(SessionId(2)));
        assert!(app.complete(audio.session));
    }
    #[test]
    fn cancel_is_recording_and_session_specific() {
        let mut app = Dictation::new(Capture, Settings::validate);
        let settings = once_after_stop_settings();
        app.toggle(Duration::ZERO, &settings, 0).unwrap();
        app.cancel(SessionId(9)).unwrap();
        assert_eq!(app.state(), State::Recording(SessionId(1)));
        app.cancel(SessionId(1)).unwrap();
        assert_eq!(app.state(), State::Idle);
        app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
        app.cancel(SessionId(1)).unwrap();
        assert_eq!(app.state(), State::Recording(SessionId(2)));
        app.shutdown().unwrap();
        assert_eq!(app.state(), State::Idle);
    }
}
