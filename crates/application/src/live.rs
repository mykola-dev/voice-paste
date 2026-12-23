//! One ordered, bounded live session. The worker still owns native requests/retries.
use super::{AudioCapture, Dictation, LiveChunk, LivePaste, Paste, Settings, Submission};
use std::collections::VecDeque;
use voicepaste_core::{ChunkId, SessionId, State};
// Jobs taken from capture per pump; also the capture adapter's own queue size.
const CAPTURE_BATCH: usize = 8;
// Jobs own files, not PCM, so a stalled or slow decoder must not end a healthy
// recording. The bound only stops a decoder that never catches up.
const BACKLOG_LIMIT: usize = 4096;
// Bound retention even during an indefinitely unattended recording.
const PENDING_TEXT_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) enum DecodeKind {
    Preview { covered_samples: u64 },
    Final,
}
#[derive(Clone, Copy)]
pub(super) struct Pending {
    pub id: ChunkId,
    pub kind: DecodeKind,
}

pub(super) struct Live<A, T> {
    pub id: SessionId,
    queue: VecDeque<LiveChunk<A>>,
    pub in_flight: Option<Pending>,
    next_chunk: u64,
    pub pasted: bool,
    pub paste_on_stop: bool,
    pending_text: String,
    paste_error: Option<String>,
    pub ended: Option<(A, Settings, T)>,
    pub tentative: String,
    pub single_text: Option<String>,
    slow_decodes: u8,
    measured: Option<ChunkId>,
}

impl<A, T> Live<A, T> {
    pub fn new(id: SessionId, paste_on_stop: bool) -> Self {
        Self {
            id,
            queue: VecDeque::new(),
            in_flight: None,
            next_chunk: 0,
            pasted: false,
            paste_on_stop,
            pending_text: String::new(),
            paste_error: None,
            ended: None,
            tentative: String::new(),
            single_text: None,
            slow_decodes: 0,
            measured: None,
        }
    }
    pub fn append_text(&mut self, text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        let space = (self.pasted || !self.pending_text.is_empty())
            && !text.starts_with(['.', ',', '!', '?', ';', ':', ')', ']', '}']);
        if self
            .pending_text
            .len()
            .saturating_add(text.len())
            .saturating_add(usize::from(space))
            > PENDING_TEXT_LIMIT
        {
            return Err("Uninserted live text exceeded the retention limit; original audio retained for recovery".into());
        }
        if space {
            self.pending_text.push(' ');
        }
        self.pending_text.push_str(text);
        Ok(())
    }
    pub fn try_paste(
        &mut self,
        target: T,
        shortcut: voicepaste_core::settings::PasteShortcut,
        paste: &mut impl Paste<T>,
    ) -> Result<(), String> {
        if self.pending_text.is_empty() {
            return Ok(());
        }
        let attempt = if self.paste_on_stop {
            // One paste after drain, preserving native restore/clipboard fallback.
            paste
                .paste(&self.pending_text, target, shortcut)
                .map(|()| LivePaste::Posted)
        } else {
            paste.paste_live(&self.pending_text, target, shortcut)
        }?;
        match attempt {
            LivePaste::Posted => {
                self.pending_text.clear();
                self.paste_error = None;
                self.pasted = true;
            }
            LivePaste::Deferred(error) => self.paste_error = Some(error),
        }
        Ok(())
    }
    pub fn preview(&mut self, text: &str) {
        self.single_text = Some(text.to_owned());
        if !text.is_empty() {
            if !self.tentative.is_empty()
                && !text.starts_with(['.', ',', '!', '?', ';', ':', ')', ']', '}'])
            {
                self.tentative.push(' ');
            }
            self.tentative.push_str(text);
            // The preview is transient, bounded and never copied to the target.
            let start = self
                .tentative
                .char_indices()
                .rev()
                .nth(239)
                .map_or(0, |(i, _)| i);
            self.tentative.drain(..start);
        }
    }
    pub fn enqueue(
        &mut self,
        chunks: impl IntoIterator<Item = LiveChunk<A>>,
    ) -> Result<(), String> {
        // Stop folds the bounded capture queue (8) plus resampler/finalization
        // jobs (at most six) into this queue, without rejecting work that already
        // fitted both live stages.
        let limit = if self.ended.is_some() {
            BACKLOG_LIMIT + CAPTURE_BATCH + 6
        } else {
            BACKLOG_LIMIT
        };
        for chunk in chunks {
            if self.queue.len() >= limit {
                return Err("Live transcription queue is full; recording stopped without discarding the original audio".into());
            }
            self.queue.push_back(chunk);
        }
        Ok(())
    }
}
impl<C: AudioCapture, T> Dictation<C, T> {
    pub fn live_session(&self) -> Option<SessionId> {
        self.live.as_ref().map(|live| live.id)
    }
    pub fn live_preview(&self) -> Option<(SessionId, &str)> {
        self.live
            .as_ref()
            .map(|live| (live.id, live.tentative.as_str()))
    }
    pub fn note_live_decode(
        &mut self,
        id: SessionId,
        chunk: Option<ChunkId>,
        measurement: voicepaste_core::statistics::Measurement,
    ) -> Result<bool, String> {
        if !self.accepts(id, chunk) {
            return Ok(false);
        }
        let Some(active) = &mut self.active else {
            return Ok(false);
        };
        let live = self.live.as_mut().ok_or("Missing live session")?;
        let Some(Pending {
            kind: DecodeKind::Preview { covered_samples },
            ..
        }) = live.in_flight
        else {
            return Ok(false);
        };
        if live.slow_decodes >= 2 || live.measured == chunk {
            return Ok(false);
        }
        live.measured = chunk;
        let work = u128::from(measurement.inference_us)
            + u128::from(measurement.preparation_us.unwrap_or(0))
            + u128::from(measurement.vad_us.unwrap_or(0));
        let slow = covered_samples > 0 && work * 16000 > u128::from(covered_samples) * 1_000_000;
        live.slow_decodes = if slow { live.slow_decodes + 1 } else { 0 };
        if live.slow_decodes != 2 {
            return Ok(false);
        }
        self.capture.lengthen_live_phrases(&mut active.recording)?;
        Ok(true)
    }
    pub fn accepts(&self, id: SessionId, chunk: Option<ChunkId>) -> bool {
        if let Some(live) = &self.live {
            live.id == id && chunk.is_some() && live.in_flight.map(|pending| pending.id) == chunk
        } else {
            chunk.is_none() && self.state == State::Transcribing(id)
        }
    }

    /// Stop new work and return the full original recording for recovery.
    /// Recovery never automatically replays already inserted phrases.
    pub fn abort_live(&mut self) -> Option<Result<C::Audio, String>> {
        let live = self.live.take()?;
        self.state = State::Idle;
        if let Some(active) = self.active.take() {
            Some(self.capture.finish(active.recording))
        } else {
            live.ended.map(|(audio, _, _)| Ok(audio))
        }
    }

    /// Bounded work per pump; one native request in flight, no UI or IO assumptions.
    pub fn poll_live(
        &mut self,
        paste: &mut impl Paste<T>,
    ) -> Option<Result<Submission<C::Audio, T>, String>>
    where
        T: Clone,
    {
        let live = self.live.as_mut()?;
        if let Some(active) = &mut self.active {
            if self.capture.failed(&active.recording) {
                return Some(Err(
                    "Live capture was interrupted; pending insertion stopped".into(),
                ));
            }
            for _ in 0..CAPTURE_BATCH {
                match self.capture.next_chunk(&mut active.recording) {
                    Some(Ok(chunk)) => {
                        if let Err(error) = live.enqueue([chunk]) {
                            return Some(Err(error));
                        }
                    }
                    Some(Err(error)) => return Some(Err(error)),
                    None => break,
                }
            }
        }
        if live.in_flight.is_some() {
            return None;
        }
        if let Some(job) = live.queue.pop_front() {
            let (settings, target) = if let Some(active) = &self.active {
                (&active.settings, &active.target)
            } else if let Some((_, settings, target)) = &live.ended {
                (settings, target)
            } else {
                return Some(Err("Missing live recording owner".into()));
            };
            let Some(next) = live.next_chunk.checked_add(1) else {
                return Some(Err("Live chunk sequence exhausted".into()));
            };
            live.next_chunk = next;
            let id = ChunkId(next);
            let (audio, kind) = match job {
                LiveChunk::Phrase {
                    audio,
                    covered_samples,
                } => (Some(audio), DecodeKind::Preview { covered_samples }),
                LiveChunk::Final { audio } => (audio, DecodeKind::Final),
            };
            let settings = settings.clone();
            let target = target.clone();
            live.in_flight = Some(Pending { id, kind });
            if audio.is_none() {
                let Some(text) = live.single_text.take() else {
                    return Some(Err("Missing preview for finalization".into()));
                };
                let session = live.id;
                return match self.deliver_result(
                    session,
                    Some(id),
                    &text,
                    target,
                    settings.paste_shortcut,
                    paste,
                ) {
                    Ok(_) => None,
                    Err(error) => Some(Err(error)),
                };
            }
            return Some(Ok(Submission {
                session: live.id,
                chunk: Some(id),
                audio: audio?,
                settings,
                target,
            }));
        }
        if live.ended.is_some() {
            // One last attempt, including Stop with silence/no new final block.
            // On failure return to the existing recovery owner, never poll-retry.
            if !live.pending_text.is_empty() {
                let (_, settings, target) = live.ended.as_ref()?;
                if let Err(error) = live.try_paste(target.clone(), settings.paste_shortcut, paste) {
                    return Some(Err(error));
                }
                if !live.pending_text.is_empty() {
                    return Some(Err(format!(
                        "Live text could not be inserted. {}",
                        live.paste_error
                            .as_deref()
                            .unwrap_or("Manual paste is required")
                    )));
                }
            }
            if !live.pasted {
                return Some(Err("No speech detected during live dictation".into()));
            }
            self.live = None;
            self.state = State::Idle;
        }
        None
    }
}

#[cfg(test)]
mod tests;
