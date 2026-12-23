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
    copied: Vec<String>,
    fail: bool,
    ambiguous: bool,
}
impl Paste<usize> for Clipboard {
    fn paste(&mut self, text: &str, target: usize, _: PasteShortcut) -> Result<(), String> {
        assert_eq!(target, 42);
        self.copied.push(text.into());
        if self.ambiguous {
            return Err("Partial input; automatic retry is unsafe".into());
        }
        if self.fail {
            return Err("Paste input was blocked".into());
        }
        self.text.push(text.into());
        Ok(())
    }
    fn paste_live(
        &mut self,
        text: &str,
        target: usize,
        shortcut: PasteShortcut,
    ) -> Result<LivePaste, String> {
        match self.paste(text, target, shortcut) {
            Ok(()) => Ok(LivePaste::Posted),
            Err(error) if !self.ambiguous => Ok(LivePaste::Deferred(error)),
            Err(error) => Err(error),
        }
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
    setup_mode(
        chunks,
        tail,
        voicepaste_core::settings::TranscriptionMode::Live,
    )
}
fn setup_mode(
    chunks: Vec<LiveChunk<String>>,
    tail: Vec<LiveChunk<String>>,
    mode: voicepaste_core::settings::TranscriptionMode,
) -> (Dictation<Capture, usize>, Settings, Clipboard) {
    let mut settings = Settings::initial().unwrap();
    settings.live_paste.get_or_insert_default().set_mode(mode);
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
fn chunked_mode_keeps_clipboard_untouched_until_stop_and_drains_tail_once() {
    use voicepaste_core::settings::TranscriptionMode;
    let (mut app, mut settings, mut paste) = setup_mode(
        vec![
            phrase("preview"),
            LiveChunk::Final { audio: None },
            final_job("second"),
        ],
        vec![final_job("tail")],
        TranscriptionMode::Chunked,
    );
    let preview = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &preview, "Перше.", &mut paste).unwrap();
    assert!(app.poll_live(&mut paste).is_none()); // Reuse the preview as final.
    let second = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &second, "Друге", &mut paste).unwrap();
    assert!(paste.copied.is_empty());
    assert!(!ack(&mut app, &second, "duplicate", &mut paste).unwrap());
    // An edited settings object cannot alter the running session's snapshot.
    settings
        .live_paste
        .as_mut()
        .unwrap()
        .set_mode(TranscriptionMode::Live);
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    assert!(matches!(app.state(), State::Draining(_)));
    let tail = app.poll_live(&mut paste).unwrap().unwrap();
    assert!(paste.copied.is_empty());
    ack(&mut app, &tail, ", кінець.", &mut paste).unwrap();
    assert!(paste.copied.is_empty());
    assert!(app.poll_live(&mut paste).is_none());
    assert_eq!(paste.copied, ["Перше. Друге, кінець."]);
    assert_eq!(paste.text, paste.copied);
    assert_eq!(app.state(), State::Idle);
    assert!(app.poll_live(&mut paste).is_none());
    assert!(!ack(&mut app, &tail, "late", &mut paste).unwrap());
    assert_eq!(paste.copied.len(), 1);
}

#[test]
fn chunked_stop_waits_for_in_flight_decode_and_failed_paste_keeps_complete_text() {
    use voicepaste_core::settings::TranscriptionMode;
    for blocked in [false, true] {
        let (mut app, settings, mut paste) = setup_mode(
            vec![final_job("first"), final_job("last")],
            vec![],
            TranscriptionMode::Chunked,
        );
        let first = app.poll_live(&mut paste).unwrap().unwrap();
        ack(&mut app, &first, "Один.", &mut paste).unwrap();
        let last = app.poll_live(&mut paste).unwrap().unwrap();
        app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
        assert!(app.poll_live(&mut paste).is_none());
        assert!(paste.copied.is_empty());
        ack(&mut app, &last, "Два.", &mut paste).unwrap();
        paste.fail = blocked;
        let result = app.poll_live(&mut paste);
        assert_eq!(paste.copied, ["Один. Два."]);
        if blocked {
            assert!(matches!(result, Some(Err(_))));
            assert_eq!(app.abort_live().unwrap().unwrap(), "original");
        } else {
            assert!(result.is_none());
            assert_eq!(app.state(), State::Idle);
        }
        assert!(app.poll_live(&mut paste).is_none());
        assert_eq!(paste.copied.len(), 1);
    }
}

#[test]
fn chunked_cancel_and_silence_do_not_touch_clipboard() {
    use voicepaste_core::settings::TranscriptionMode;
    let (mut app, settings, mut paste) =
        setup_mode(vec![final_job("first")], vec![], TranscriptionMode::Chunked);
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &first, "Discard me", &mut paste).unwrap();
    app.cancel(first.session).unwrap();
    assert!(app.poll_live(&mut paste).is_none());
    assert!(!ack(&mut app, &first, "late", &mut paste).unwrap());
    assert!(paste.copied.is_empty());
    app.toggle(Duration::from_secs(2), &settings, 42).unwrap();
    app.capture.chunks.push_back(final_job("silence"));
    let empty = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &empty, "  ", &mut paste).unwrap();
    app.toggle(Duration::from_secs(3), &settings, 0).unwrap();
    assert!(matches!(app.poll_live(&mut paste), Some(Err(error)) if error.contains("No speech")));
    assert!(paste.copied.is_empty());
    app.abort_live();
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
    let (mut app, settings, mut paste) = setup(vec![final_job("speech")], vec![]);
    let job = app.poll_live(&mut paste).unwrap().unwrap();
    paste.fail = true;
    assert!(ack(&mut app, &job, "Text", &mut paste).unwrap());
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    assert!(app.poll_live(&mut paste).unwrap().is_err());
    assert_eq!(paste.copied, ["Text", "Text"]);
    assert_eq!(app.abort_live().unwrap().unwrap(), "original");
}

#[test]
fn deferred_blocks_accumulate_until_focus_returns_without_repeating_posted_text() {
    let (mut app, settings, mut paste) =
        setup((0..4).map(|_| final_job("block")).collect(), vec![]);
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &first, "Вставлено.", &mut paste).unwrap();
    paste.fail = true;
    for text in ["Пропущено", ", ще."] {
        let job = app.poll_live(&mut paste).unwrap().unwrap();
        ack(&mut app, &job, text, &mut paste).unwrap();
        assert!(!ack(&mut app, &job, "duplicate", &mut paste).unwrap());
    }
    assert_eq!(paste.copied.last().unwrap(), " Пропущено, ще.");
    paste.fail = false;
    let last = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &last, "Повернувся.", &mut paste).unwrap();
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    assert!(app.poll_live(&mut paste).is_none());
    assert_eq!(paste.text, ["Вставлено.", " Пропущено, ще. Повернувся."]);
    assert_eq!(app.state(), State::Idle);
}

#[test]
fn stop_retries_pending_text_even_without_a_tail_and_retains_one_complete_clipboard() {
    for restored in [false, true] {
        let (mut app, settings, mut paste) =
            setup(vec![final_job("one"), final_job("two")], vec![]);
        paste.fail = true;
        for text in ["Один.", "Два."] {
            let job = app.poll_live(&mut paste).unwrap().unwrap();
            ack(&mut app, &job, text, &mut paste).unwrap();
        }
        let attempts = paste.copied.len();
        assert!(app.poll_live(&mut paste).is_none());
        assert_eq!(paste.copied.len(), attempts); // No polling retry while recording.
        app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
        paste.fail = !restored;
        let result = app.poll_live(&mut paste);
        assert_eq!(paste.copied, ["Один.", "Один. Два.", "Один. Два."]);
        if restored {
            assert!(result.is_none());
            assert_eq!(paste.text, ["Один. Два."]);
            assert_eq!(app.state(), State::Idle);
            assert!(app.poll_live(&mut paste).is_none());
        } else {
            assert!(matches!(result, Some(Err(error)) if error.contains("could not be inserted")));
            assert_eq!(app.abort_live().unwrap().unwrap(), "original");
            assert!(app.poll_live(&mut paste).is_none());
        }
    }
}

#[test]
fn stop_tail_joins_backlog_and_empty_finals_do_not_discard_it() {
    let (mut app, settings, mut paste) = setup(
        vec![final_job("first"), final_job("empty")],
        vec![final_job("tail")],
    );
    paste.fail = true;
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &first, "Перше.", &mut paste).unwrap();
    let empty = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &empty, "  ", &mut paste).unwrap();
    assert_eq!(paste.copied, ["Перше."]);
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    let tail = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &tail, "Кінець.", &mut paste).unwrap();
    assert!(app.poll_live(&mut paste).unwrap().is_err());
    assert_eq!(paste.copied, ["Перше.", "Перше. Кінець.", "Перше. Кінець."]);
    app.abort_live();
}

#[test]
fn cancel_discards_backlog_and_ambiguous_injection_does_not_retry() {
    let (mut app, settings, mut paste) = setup(vec![final_job("first")], vec![]);
    paste.fail = true;
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    ack(&mut app, &first, "Старе.", &mut paste).unwrap();
    app.cancel(first.session).unwrap();
    app.toggle(Duration::from_secs(2), &settings, 42).unwrap();
    assert!(!ack(&mut app, &first, "late", &mut paste).unwrap());
    app.capture.chunks.push_back(final_job("new"));
    let next = app.poll_live(&mut paste).unwrap().unwrap();
    paste.fail = false;
    paste.ambiguous = true;
    assert!(
        ack(&mut app, &next, "Нове.", &mut paste)
            .unwrap_err()
            .contains("Partial")
    );
    assert_eq!(paste.copied, ["Старе.", "Нове."]);
    assert_eq!(app.abort_live().unwrap().unwrap(), "original");
    assert!(app.poll_live(&mut paste).is_none());
}

#[test]
fn uninserted_text_has_a_bound_without_truncating_previous_blocks() {
    let mut live = Live::<String, usize>::new(SessionId(1), false);
    live.append_text(&"x".repeat(PENDING_TEXT_LIMIT)).unwrap();
    assert!(live.append_text("overflow").is_err());
    assert_eq!(live.pending_text.len(), PENDING_TEXT_LIMIT);
}
#[test]
fn queue_overload_stays_bounded_and_stop_can_fold_both_accepted_queues() {
    let jobs = (0..BACKLOG_LIMIT + 2)
        .map(|_| final_job("speech"))
        .collect();
    let (mut app, _, mut paste) = setup(jobs, vec![]);
    let first = app.poll_live(&mut paste).unwrap().unwrap();
    let error = (0..=BACKLOG_LIMIT / CAPTURE_BATCH).find_map(|_| app.poll_live(&mut paste));
    assert!(error.unwrap().is_err());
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
fn stalled_decoder_keeps_recording_and_delivers_every_queued_phrase_in_order() {
    use voicepaste_core::settings::TranscriptionMode;
    let jobs = (0..100).map(|i| final_job(&i.to_string())).collect();
    let (mut app, settings, mut paste) = setup_mode(jobs, vec![], TranscriptionMode::Chunked);
    let mut job = app.poll_live(&mut paste).unwrap().unwrap();
    // No decode result arrives while capture keeps producing phrases.
    for _ in 0..50 {
        assert!(app.poll_live(&mut paste).is_none());
        assert_eq!(app.state(), State::Recording(job.session));
    }
    app.toggle(Duration::from_secs(1), &settings, 0).unwrap();
    loop {
        let text = job.audio.clone();
        ack(&mut app, &job, &text, &mut paste).unwrap();
        match app.poll_live(&mut paste) {
            Some(next) => job = next.unwrap(),
            None => break,
        }
    }
    let expected: Vec<_> = (0..100).map(|i| i.to_string()).collect();
    assert_eq!(paste.text, [expected.join(" ")]);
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
