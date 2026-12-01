//! Offline dictation finalization adapted from Orca's pinned STT recognizer.
//! See apps/stt-worker/THIRD_PARTY_NOTICES.md for source and MIT attribution.
use super::{MAX, RATE};

#[derive(Debug, PartialEq)]
pub enum LiveChunk<A> {
    /// Decode for the preview only. Coverage includes omitted silence.
    Phrase { audio: A, covered_samples: u64 },
    /// None reuses the only phrase's completed preview decode.
    Final { audio: Option<A> },
}

#[derive(Default)]
pub struct Span {
    audio: Vec<i16>,
    parts: usize,
    previews: usize,
    covered: u64,
    reported: u64,
    decoded: u64,
}
impl Span {
    pub fn push(
        &mut self,
        audio: Vec<i16>,
        covered: u64,
        preview: bool,
    ) -> Vec<LiveChunk<Vec<i16>>> {
        let mut ready = Vec::with_capacity(3);
        if self.audio.len() + audio.len() > MAX {
            ready.extend(self.finish());
        }
        self.audio.extend_from_slice(&audio);
        self.parts += 1;
        self.covered = covered;
        if preview {
            self.previews += 1;
            ready.push(LiveChunk::Phrase {
                audio,
                covered_samples: covered.saturating_sub(self.decoded),
            });
            self.decoded = covered;
        }
        ready
    }

    /// Called as audio advances, including silence and an unfinished phrase.
    pub fn advance(&mut self, position: u64, available: u64) -> Option<LiveChunk<Vec<i16>>> {
        if !self.audio.is_empty() && position.saturating_sub(self.reported) >= 20 * RATE as u64 {
            return self.finish();
        }
        if self.audio.is_empty() && available.saturating_sub(self.reported) >= 5 * RATE as u64 {
            self.reported = available;
        }
        None
    }

    pub fn finish(&mut self) -> Option<LiveChunk<Vec<i16>>> {
        if self.audio.is_empty() {
            return None;
        }
        let reuse = self.parts == 1 && self.previews == 1;
        let audio = std::mem::take(&mut self.audio);
        self.parts = 0;
        self.previews = 0;
        self.reported = self.covered;
        Some(LiveChunk::Final {
            audio: (!reuse).then_some(audio),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiple_phrases_finalize_together_without_punctuation_rewriting() {
        let mut span = Span::default();
        assert!(matches!(
            &span.push(vec![1; RATE], RATE as u64, true)[0],
            LiveChunk::Phrase { .. }
        ));
        span.push(vec![2; RATE], 2 * RATE as u64, true);
        assert!(
            span.advance(20 * RATE as u64 - 1, 2 * RATE as u64)
                .is_none()
        );
        let Some(LiveChunk::Final { audio: Some(audio) }) =
            span.advance(20 * RATE as u64, 2 * RATE as u64)
        else {
            panic!("Expected combined final")
        };
        assert_eq!(audio, [vec![1; RATE], vec![2; RATE]].concat());
        assert!(span.finish().is_none());
    }
    #[test]
    fn one_preview_is_reused_but_stop_tail_needs_a_decode() {
        let mut span = Span::default();
        span.push(vec![1; RATE], RATE as u64, true);
        assert_eq!(span.finish(), Some(LiveChunk::Final { audio: None }));
        assert!(span.push(vec![2; 17], RATE as u64 + 17, false).is_empty());
        assert_eq!(
            span.finish(),
            Some(LiveChunk::Final {
                audio: Some(vec![2; 17])
            })
        );
    }
    #[test]
    fn hard_bound_commits_before_adding_a_phrase_and_coverage_includes_silence() {
        let mut span = Span::default();
        span.push(vec![1; 19 * RATE], 19 * RATE as u64, true);
        let ready = span.push(vec![2; 12 * RATE], 40 * RATE as u64, true);
        assert_eq!(ready[0], LiveChunk::Final { audio: None });
        assert!(
            matches!(ready[1], LiveChunk::Phrase { covered_samples, .. } if covered_samples == 21 * RATE as u64)
        );
        assert_eq!(span.finish(), Some(LiveChunk::Final { audio: None }));
        assert!(span.advance(80 * RATE as u64, 80 * RATE as u64).is_none());
        span.push(vec![3; RATE], 81 * RATE as u64, true);
        assert!(span.advance(81 * RATE as u64, 81 * RATE as u64).is_none());
    }
}
