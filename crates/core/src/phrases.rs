//! Bounded PCM segmentation independent of capture, inference and native effects.
use crate::settings::LivePasteSettings;
mod span;
pub use span::{LiveChunk, Span};
const RATE: usize = 16000;
const FRAME: usize = 320; // 20 ms; timing is based on samples, never UI ticks.
const MAX: usize = 30 * RATE;
const PREROLL: usize = RATE * 4 / 10;

pub struct Segmenter {
    frame: Vec<i16>,
    audio: Vec<i16>,
    speaking: bool,
    speech_frames: usize,
    quiet_frames: usize,
    pause_frames: usize,
    threshold_power: f64,
    cuts_at_pauses: bool,
}
impl Segmenter {
    pub fn new(settings: LivePasteSettings) -> Result<Self, String> {
        settings.validate()?;
        Ok(Self {
            frame: Vec::with_capacity(FRAME),
            audio: Vec::new(),
            speaking: false,
            speech_frames: 0,
            quiet_frames: 0,
            pause_frames: usize::from(settings.pause_ms).div_ceil(20),
            threshold_power: 10f64.powf(f64::from(settings.silence_dbfs) / 10.0),
            cuts_at_pauses: true,
        })
    }

    pub fn disable_pause_cuts(&mut self) {
        self.cuts_at_pauses = false;
    }

    pub fn held_samples(&self) -> usize {
        self.audio.len() + self.frame.len()
    }

    pub fn push(&mut self, sample: i16) -> Option<Vec<i16>> {
        self.frame.push(sample);
        if self.frame.len() < FRAME {
            return None;
        }
        let speech = speech_level(&self.frame, self.threshold_power);
        if !self.speaking && speech {
            self.speaking = true;
            self.speech_frames = 0;
            self.quiet_frames = 0;
        }
        self.audio.append(&mut self.frame);
        if !self.speaking {
            if self.audio.len() > PREROLL {
                self.audio.drain(..self.audio.len() - PREROLL);
            }
            return None;
        }
        self.speech_frames += usize::from(speech);
        self.quiet_frames = if speech { 0 } else { self.quiet_frames + 1 };
        if self.cuts_at_pauses && self.quiet_frames >= self.pause_frames && self.speech_frames >= 13
        {
            self.speaking = false;
            return Some(std::mem::take(&mut self.audio));
        }
        if self.audio.len() >= MAX {
            // Quietest 100-ms window in the final five seconds; keep the tail
            // for the next phrase, without overlap or dropped PCM at hard cuts.
            let window = RATE / 10;
            let split = ((MAX - 5 * RATE)..=(MAX - window))
                .step_by(window / 2)
                .min_by_key(|&start| {
                    self.audio[start..start + window]
                        .iter()
                        .map(|&x| i64::from(x).pow(2))
                        .sum::<i64>()
                })
                .map_or(MAX, |start| start + window / 2);
            let tail = self.audio.split_off(split);
            let ready = std::mem::replace(&mut self.audio, tail);
            self.speech_frames = 0;
            self.quiet_frames = 0;
            // The retained tail already contains speech. Its evidence must not
            // disappear, or a pause immediately after the 30-s cut never flushes.
            for frame in self.audio.chunks(FRAME) {
                let speech = speech_level(frame, self.threshold_power);
                self.speech_frames += usize::from(speech);
                self.quiet_frames = if speech { 0 } else { self.quiet_frames + 1 };
            }
            return Some(ready);
        }
        None
    }

    pub fn finish(&mut self) -> Option<Vec<i16>> {
        if self.speaking {
            self.audio.append(&mut self.frame);
            self.speaking = false;
            Some(std::mem::take(&mut self.audio))
        } else {
            self.frame.clear();
            self.audio.clear();
            None
        }
    }
}

fn speech_level(samples: &[i16], threshold: f64) -> bool {
    samples
        .iter()
        .map(|&x| (f64::from(x) / 32768.).powi(2))
        .sum::<f64>()
        / samples.len() as f64
        >= threshold
}

#[cfg(test)]
mod tests {
    use super::*;
    fn feed(segmenter: &mut Segmenter, level: i16, count: usize) -> Vec<Vec<i16>> {
        (0..count).filter_map(|_| segmenter.push(level)).collect()
    }
    #[test]
    fn pause_boundary_is_sample_based_and_short_pauses_do_not_cut() {
        let mut s = Segmenter::new(LivePasteSettings::default()).unwrap();
        assert!(feed(&mut s, 0, RATE).is_empty());
        assert!(feed(&mut s, 3000, RATE).is_empty());
        assert!(feed(&mut s, 0, RATE * 59 / 100).is_empty());
        let cuts = feed(&mut s, 0, RATE / 100);
        assert_eq!(cuts.len(), 1);
        assert!(cuts[0].contains(&3000));
        assert!(s.finish().is_none());
    }
    #[test]
    fn threshold_changes_detection_and_stop_flushes_the_tail() {
        let mut low = Segmenter::new(LivePasteSettings {
            silence_dbfs: -60,
            ..Default::default()
        })
        .unwrap();
        let mut high = Segmenter::new(LivePasteSettings {
            silence_dbfs: -15,
            ..Default::default()
        })
        .unwrap();
        feed(&mut low, 1000, RATE);
        feed(&mut high, 1000, RATE);
        assert!(low.finish().is_some());
        assert!(high.finish().is_none());
    }
    #[test]
    fn continuous_speech_is_bounded_and_preserved_across_hard_cuts() {
        let mut s = Segmenter::new(LivePasteSettings::default()).unwrap();
        let mut chunks = feed(&mut s, 3000, 65 * RATE + 17);
        chunks.push(s.finish().unwrap());
        assert!(chunks.iter().all(|chunk| chunk.len() <= MAX));
        assert_eq!(chunks.iter().map(Vec::len).sum::<usize>(), 65 * RATE + 17);
    }
    #[test]
    fn pause_immediately_after_a_hard_cut_flushes_the_retained_speech_tail() {
        let mut s = Segmenter::new(LivePasteSettings::default()).unwrap();
        assert_eq!(feed(&mut s, 3000, 30 * RATE).len(), 1);
        let tail = feed(&mut s, 0, RATE * 6 / 10);
        assert_eq!(tail.len(), 1);
        assert!(tail[0].contains(&3000));
        assert!(s.finish().is_none());
    }

    #[test]
    fn disabling_pause_cuts_keeps_hard_bound_stop_tail_and_every_sample() {
        let mut s = Segmenter::new(LivePasteSettings::default()).unwrap();
        s.disable_pause_cuts();
        let mut original = Vec::new();
        for _ in 0..32 {
            original.extend(vec![3000; RATE]);
            original.extend(vec![0; RATE]);
        }
        let mut chunks: Vec<_> = original
            .iter()
            .filter_map(|&sample| s.push(sample))
            .collect();
        chunks.push(s.finish().unwrap());
        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|chunk| chunk.len() <= MAX));
        assert_eq!(chunks.concat(), original);
        assert!(s.finish().is_none());
        let mut next = Segmenter::new(LivePasteSettings::default()).unwrap();
        feed(&mut next, 3000, RATE);
        assert_eq!(feed(&mut next, 0, RATE).len(), 1);
    }
}
