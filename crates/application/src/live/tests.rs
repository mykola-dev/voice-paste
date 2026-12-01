use super::*;
use crate::Paste;
use std::time::Duration;
use voicepaste_core::{settings::PasteShortcut, statistics::Measurement};

struct Capture {
    chunks: VecDeque<LiveChunk<String>>,
    tail: Vec<LiveChunk<String>>,
    adaptations: usize,
}
impl AudioCapture for Capture {
    type Recording = SessionId;
    type Audio = String;
    fn start(&mut self, _: SessionId) -> Result<SessionId, String> {
        Err("Expected live capture".into())
    }
    fn start_live(
        &mut self,
        id: SessionId,
        _: voicepaste_core::settings::LivePasteSettings,
    ) -> Result<SessionId, String> {
        Ok(id)
    }
    fn next_chunk(&mut self, _: &mut SessionId) -> Option<Result<LiveChunk<String>, String>> {
        self.chunks.pop_front().map(Ok)
    }
    fn finish_live(&mut self, _: SessionId) -> Result<(String, Vec<LiveChunk<String>>), String> {
        Ok(("original".into(), std::mem::take(&mut self.tail)))
    }
    fn lengthen_live_phrases(&mut self, _: &mut SessionId) -> Result<(), String> {
        self.adaptations += 1;
        Ok(())
    }
    fn finish(&mut self, _: SessionId) -> Result<String, String> {
        Ok("original".into())
    }
    fn discard(&mut self, _: SessionId) -> Result<(), String> {
        self.chunks.clear();
        Ok(())
    }
    fn failed(&self, _: &SessionId) -> bool {
        false
    }
}
#[derive(Default)]
struct Clipboard {
    text: Vec<String>,
    fail: bool,
}
impl Paste<usize> for Clipboard {
    fn paste(&mut self, text: &str, target: usize, _: PasteShortcut) -> Result<(), String> {
        assert_eq!(target, 42);
        if self.fail {
            return Err("Paste input was blocked".into());
        }
        self.text.push(text.into());
        Ok(())
    }
}
fn phrase(name: &str) -> LiveChunk<String> {
    LiveChunk::Phrase {
        audio: name.into(),
        covered_samples: 16000,
    }
}
fn final_job(name: &str) -> LiveChunk<String> {
    LiveChunk::Final {
        audio: Some(name.into()),
    }
}
fn setup(
    chunks: Vec<LiveChunk<String>>,
    tail: Vec<LiveChunk<String>>,
) -> (Dictation<Capture, usize>, Settings, Clipboard) {
    let settings = Settings::initial().unwrap();
    let capture = Capture {
        chunks: chunks.into(),
        tail,
        adaptations: 0,
    };
    let mut app = Dictation::new(capture, Settings::validate);
    app.toggle(Duration::ZERO, &settings, 42).unwrap();
    (app, settings, Clipboard::default())
}
fn ack(
    app: &mut Dictation<Capture, usize>,
    job: &Submission<String, usize>,
    text: &str,
    paste: &mut Clipboard,
) -> Result<bool, String> {
    app.deliver_result(
        job.session,
        job.chunk,
        text,
        job.target,
        job.settings.paste_shortcut,
        paste,
    )
}

#[test]
fn previews_never_paste_and_combined_final_lands_once_with_corrected_punctuation() {
    let (mut app, settings, mut paste) = setup(
        vec![phrase("one"), phrase("two"), final_job("combined")],
        vec![final_job("tail")],
    );
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    assert!(app.poll_live(&mut paste).is_none());
    ack(&mut app, &first, "Я хотів.", &mut paste).unwrap();
    assert!(paste.text.is_empty());
    assert_eq!(app.live_preview(), Some((first.session, "Я хотів.")));
    let second = app.poll_live(&mut paste).unwrap().unwrap();
    assert!(!ack(&mut app, &first, "duplicate", &mut paste).unwrap());
    ack(&mut app, &second, "Сказати.", &mut paste).unwrap();
    assert!(paste.text.is_empty());
    let combined = app.poll_live(&mut paste).unwrap().unwrap();
    assert_eq!(combined.audio, "combined");
    ack(&mut app, &combined, "Я хотів сказати.", &mut paste).unwrap();
    assert_eq!(paste.text, ["Я хотів сказати."]);
    assert_eq!(app.live_preview(), Some((first.session, "")));
    assert_eq!(app.state(), State::Recording(first.session));
    app.toggle(Duration::from_secs(1), &settings, 999).unwrap();
    let tail = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &tail, "Ще фраза.", &mut paste).unwrap();
    assert!(!ack(&mut app, &tail, "duplicate tail", &mut paste).unwrap());
    assert!(app.poll_live(&mut paste).is_none());
    assert_eq!(app.state(), State::Idle);
    assert_eq!(paste.text, ["Я хотів сказати.", " Ще фраза."]);
}
#[test]
fn single_preview_final_is_reused_without_another_native_request() {
    let (mut app, settings, mut paste) = setup(
        vec![phrase("one"), LiveChunk::Final { audio: None }],
        vec![],
    );
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &first, "Одна фраза.", &mut paste).unwrap();
    assert!(paste.text.is_empty());
    assert!(app.poll_live(&mut paste).is_none());
    assert_eq!(paste.text, ["Одна фраза."]);
    assert_eq!(app.state(), State::Recording(first.session));
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    assert!(app.poll_live(&mut paste).is_none());
    assert_eq!(app.state(), State::Idle);
    assert_eq!(paste.text.len(), 1);
}
#[test]
fn stop_during_preview_drains_only_combined_final_without_pasting_preview() {
    let (mut app, settings, mut paste) =
        setup(vec![phrase("one")], vec![final_job("one plus unseen tail")]);
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    assert_eq!(app.state(), State::Draining(first.session));
    ack(&mut app, &first, "Wrong preview.", &mut paste).unwrap();
    assert!(paste.text.is_empty());
    let final_decode = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &final_decode, "Correct final.", &mut paste).unwrap();
    assert!(app.poll_live(&mut paste).is_none());
    assert_eq!(paste.text, ["Correct final."]);
    assert_eq!(app.state(), State::Idle);
}
#[test]
fn escape_drops_pending_preview_and_finals_and_rejects_old_results_after_restart() {
    for stop in [false, true] {
        let (mut app, settings, mut paste) = setup(vec![phrase("one"), final_job("final")], vec![]);
        let first = app.poll_live(&mut paste).unwrap().unwrap();
        if stop {
            app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
        }
        app.cancel(first.session).unwrap();
        assert!(!ack(&mut app, &first, "late", &mut paste).unwrap());
        app.toggle(Duration::from_secs(2), &settings, 42).unwrap();
        assert!(!ack(&mut app, &first, "old", &mut paste).unwrap());
        assert!(paste.text.is_empty());
        assert_eq!(app.live_preview().unwrap().1, "");
        app.shutdown().unwrap();
    }
}
#[test]
fn empty_final_and_failed_paste_preserve_original_for_recovery() {
    let (mut app, settings, mut paste) = setup(
        vec![phrase("silence"), LiveChunk::Final { audio: None }],
        vec![],
    );
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &first, "  ", &mut paste).unwrap();
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    assert!(app.poll_live(&mut paste).is_none());
    assert!(app.poll_live(&mut paste).unwrap().is_err());
    assert!(paste.text.is_empty());
    assert_eq!(app.abort_live().unwrap().unwrap(), "original");
    let (mut app, _, mut paste) = setup(vec![final_job("speech")], vec![]);
    let job = app.poll_live(&mut paste).unwrap().unwrap();
    paste.fail = true;
    assert!(ack(&mut app, &job, "Text", &mut paste).is_err());
    assert_eq!(app.abort_live().unwrap().unwrap(), "original");
}
#[test]
fn queue_overload_stays_bounded_and_stop_can_fold_both_accepted_queues() {
    let jobs = (0..20).map(|_| final_job("speech")).collect();
    let (mut app, _, mut paste) = setup(jobs, vec![]);
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    assert!(app.poll_live(&mut paste).unwrap().is_err());
    assert_eq!(app.abort_live().unwrap().unwrap(), "original");
    assert!(!ack(&mut app, &first, "late", &mut paste).unwrap());
    let jobs = (0..8).map(|_| final_job("speech")).collect();
    let tail = (0..8).map(|_| final_job("tail")).collect();
    let (mut app, settings, mut paste) = setup(jobs, tail);
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    ack(&mut app, &first, "first", &mut paste).unwrap();
    while let Some(job) = app.poll_live(&mut paste) {
        ack(&mut app, &job.unwrap(), "next", &mut paste).unwrap();
    }
    assert_eq!(paste.text.len(), 16);
    assert_eq!(app.state(), State::Idle);
}
#[test]
fn only_two_consecutive_current_preview_decodes_can_change_segmentation() {
    let (mut app, settings, mut paste) = setup((0..5).map(|_| phrase("word")).collect(), vec![]);
    let slow = Measurement {
        inference_us: 1_000_001,
        audio_samples: 16000,
        ..Default::default()
    };
    for index in 0..5 {
        let job = app.poll_live(&mut paste).unwrap().unwrap();
        assert!(
            !app.note_live_decode(SessionId(999), job.chunk, slow)
                .unwrap()
        );
        let measurement = if index == 1 {
            Measurement {
                inference_us: 100,
                ..slow
            }
        } else {
            slow
        };
        assert_eq!(
            app.note_live_decode(job.session, job.chunk, measurement)
                .unwrap(),
            index == 3
        );
        assert!(!app.note_live_decode(job.session, job.chunk, slow).unwrap());
        ack(&mut app, &job, "слово", &mut paste).unwrap();
    }
    assert_eq!(app.capture.adaptations, 1);
    app.cancel(SessionId(1)).unwrap();
    app.toggle(Duration::from_secs(2), &settings, 42).unwrap();
    app.capture.chunks.push_back(phrase("new"));
    let job = app.poll_live(&mut paste).unwrap().unwrap();
    assert!(!app.note_live_decode(job.session, job.chunk, slow).unwrap());
    assert_eq!(app.capture.adaptations, 1);
}
#[test]
fn preview_is_unicode_bounded_and_never_changes_the_clipboard() {
    let (mut app, _, mut paste) = setup(vec![phrase("long")], vec![]);
    let job = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &job, &"ї🙂".repeat(500), &mut paste).unwrap();
    assert_eq!(app.live_preview().unwrap().1.chars().count(), 240);
    assert!(paste.text.is_empty());
}
