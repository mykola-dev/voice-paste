use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, bounded};
use rubato::{FftFixedIn, Resampler};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::BufWriter,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
    time::Instant,
};
use voicepaste_application::AudioCapture;
use voicepaste_core::SessionId;
use voicepaste_core::phrases::LiveChunk;
use voicepaste_core::waveform::Measurement;
mod live;
#[cfg(all(test, target_os = "windows"))]
mod live_tests;
use live::ChunkWriter;

const BLOCK: usize = 1024;
const QUEUE_BLOCKS: usize = 128;
const CAPTURING: u8 = 0;
const STREAM_FAILED: u8 = 1;
const QUEUE_FULL: u8 = 2;
const INVALID_SAMPLES: u8 = 3;
const WRITER_FAILED: u8 = 4;

struct Block {
    samples: [f32; BLOCK],
    len: usize,
}

pub struct AudioFile {
    pub path: PathBuf,
}
impl AudioFile {
    fn finish_write(self, result: Result<(), hound::Error>) -> Result<Self, String> {
        if let Err(error) = result {
            return Err(format!(
                "Cannot finalize the recording: {error}\nPartial audio data retained for recovery:\n{}",
                self.retain().display()
            ));
        }
        Ok(self)
    }
    pub fn remove(self) -> Result<(), String> {
        fs::remove_file(&self.path).map_err(|e| format!("Cannot remove recording: {e}"))
    }
    /// Transfer responsibility for the file to recovery instead of deleting it.
    pub fn retain(mut self) -> PathBuf {
        std::mem::take(&mut self.path)
    }
}
impl Drop for AudioFile {
    fn drop(&mut self) {
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub struct Recording {
    stream: Option<cpal::Stream>,
    writer: Option<JoinHandle<Result<WrittenAudio, String>>>,
    failure: Arc<AtomicU8>,
    chunks: Option<Receiver<LiveChunk<AudioFile>>>,
    pause_cuts: Option<Arc<AtomicBool>>,
}

struct WrittenAudio {
    audio: AudioFile,
    samples: u32,
    error: Option<String>,
}

impl Recording {
    fn stop(mut self) -> Result<(WrittenAudio, u8), String> {
        drop(self.stream.take()); // stop callbacks and close the producer first
        let written = self
            .writer
            .take()
            .ok_or("Missing audio writer")?
            .join()
            .map_err(|_| "Audio writer panicked")??;
        Ok((written, self.failure.load(Ordering::Acquire)))
    }

    fn finish(self) -> Result<AudioFile, String> {
        let (
            WrittenAudio {
                audio,
                samples,
                error,
            },
            failure,
        ) = self.stop()?;
        let cause = match (error, failure) {
            (Some(error), _) => format!("Could not write the complete recording: {error}"),
            (None, CAPTURING) => return Ok(audio),
            (None, STREAM_FAILED) => "The microphone stream stopped with an error.".into(),
            (None, QUEUE_FULL) => "The audio writer could not keep up with the microphone.".into(),
            (None, INVALID_SAMPLES) => "The microphone returned invalid audio samples.".into(),
            _ => "The audio writer stopped unexpectedly.".into(),
        };
        if samples == 0 {
            return Err(format!("{cause}\n\nNo audio was captured."));
        }
        Err(format!(
            "{cause}\n\nPartial recording saved to:\n{}",
            audio.retain().display()
        ))
    }
}
impl Drop for Recording {
    fn drop(&mut self) {
        drop(self.stream.take());
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

pub struct Microphone {
    temp: PathBuf,
    meter: Sender<Measurement>,
    clock: Instant,
}
impl Microphone {
    pub fn new(temp: PathBuf, meter: Sender<Measurement>, clock: Instant) -> Self {
        Self { temp, meter, clock }
    }
}

impl Microphone {
    fn start_config(
        &mut self,
        session: SessionId,
        live: Option<voicepaste_core::settings::LivePasteSettings>,
    ) -> Result<Recording, String> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or("No default microphone")?;
        let supported = device.default_input_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let channels = config.channels as usize;
        if channels == 0 || !(8000..=384000).contains(&config.sample_rate.0) {
            return Err("Unsupported microphone sample rate/channel count".into());
        }
        let prefix = format!("recording-{}-{}", std::process::id(), session.0);
        let (path, file) =
            super::unique_audio::create(&self.temp, &prefix, super::files::private_options())
                .map_err(|e| e.to_string())?;
        let owned = AudioFile { path };
        let (sender, receiver) = bounded(QUEUE_BLOCKS);
        let failure = Arc::new(AtomicU8::new(CAPTURING));
        let writer_failure = failure.clone();
        let (chunk_writer, chunks) = match live {
            Some(settings) => {
                let (writer, receiver) =
                    ChunkWriter::new(self.temp.clone(), session, settings, failure.clone())?;
                (Some(writer), Some(receiver))
            }
            None => (None, None),
        };
        let rate = config.sample_rate.0;
        let pause_cuts = chunk_writer.as_ref().map(ChunkWriter::pause_cut_control);
        let writer = thread::Builder::new()
            .name("audio-writer".into())
            .spawn(move || {
                let result = write_audio_with_chunks(file, owned, receiver, rate, chunk_writer);
                if !matches!(&result, Ok(written) if written.error.is_none()) {
                    mark_failure(&writer_failure, WRITER_FAILED);
                }
                result.map_err(|error| format!("Could not save the recording: {error}"))
            })
            .map_err(|e| e.to_string())?;
        let mut recording = Recording {
            stream: None,
            writer: Some(writer),
            failure: failure.clone(),
            chunks,
            pause_cuts,
        };
        let meter = Meter {
            sender: self.meter.clone(),
            clock: self.clock,
            session,
        };
        let stream = match format {
            cpal::SampleFormat::F32 => {
                input_stream::<f32>(&device, &config, sender, failure, channels, meter)
            }
            cpal::SampleFormat::I16 => {
                input_stream::<i16>(&device, &config, sender, failure, channels, meter)
            }
            cpal::SampleFormat::U16 => {
                input_stream::<u16>(&device, &config, sender, failure, channels, meter)
            }
            cpal::SampleFormat::I32 => {
                input_stream::<i32>(&device, &config, sender, failure, channels, meter)
            }
            _ => {
                drop(sender);
                return Err(format!("Unsupported microphone sample format: {format}"));
            }
        }?;
        recording.stream = Some(stream);
        recording
            .stream
            .as_ref()
            .ok_or("Missing microphone stream")?
            .play()
            .map_err(|e| e.to_string())?;
        Ok(recording)
    }
}
impl AudioCapture for Microphone {
    type Recording = Recording;
    type Audio = AudioFile;
    fn start(&mut self, session: SessionId) -> Result<Recording, String> {
        self.start_config(session, None)
    }
    fn start_live(
        &mut self,
        session: SessionId,
        settings: voicepaste_core::settings::LivePasteSettings,
    ) -> Result<Recording, String> {
        self.start_config(session, Some(settings))
    }
    fn next_chunk(
        &mut self,
        recording: &mut Recording,
    ) -> Option<Result<LiveChunk<AudioFile>, String>> {
        recording.chunks.as_ref()?.try_recv().ok().map(Ok)
    }
    fn lengthen_live_phrases(&mut self, recording: &mut Recording) -> Result<(), String> {
        recording
            .pause_cuts
            .as_ref()
            .ok_or("Missing live phrase control")?
            .store(false, Ordering::Release);
        Ok(())
    }
    fn finish_live(
        &mut self,
        mut recording: Recording,
    ) -> Result<(AudioFile, Vec<LiveChunk<AudioFile>>), String> {
        let receiver = recording.chunks.take().ok_or("Missing live phrase queue")?;
        let mut chunks: Vec<_> = receiver.try_iter().collect();
        let audio = recording.finish()?;
        chunks.extend(receiver.try_iter());
        Ok((audio, chunks))
    }
    fn finish(&mut self, recording: Recording) -> Result<AudioFile, String> {
        recording.finish()
    }
    fn discard(&mut self, recording: Recording) -> Result<(), String> {
        recording.stop()?.0.audio.remove()
    }
    fn failed(&self, recording: &Recording) -> bool {
        recording.failure.load(Ordering::Acquire) != CAPTURING
    }
}

struct Meter {
    sender: Sender<Measurement>,
    clock: Instant,
    session: SessionId,
}

fn mark_failure(failure: &AtomicU8, cause: u8) {
    let _ = failure.compare_exchange(CAPTURING, cause, Ordering::Release, Ordering::Relaxed);
}

fn input_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    sender: Sender<Block>,
    failure: Arc<AtomicU8>,
    channels: usize,
    meter: Meter,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let stream_failure = failure.clone();
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let timestamp = meter.clock.elapsed();
                if failure.load(Ordering::Acquire) != CAPTURING {
                    return;
                }
                if !data.len().is_multiple_of(channels) {
                    mark_failure(&failure, INVALID_SAMPLES);
                    return;
                }
                // Fixed stack blocks and a preallocated bounded channel: no file IO,
                // logging, blocking sends or per-callback heap allocation.
                let mut squares = 0.0f64;
                for chunk in data.chunks(BLOCK * channels) {
                    let mut block = Block {
                        samples: [0.0; BLOCK],
                        len: chunk.len() / channels,
                    };
                    for (output, frame) in
                        block.samples.iter_mut().zip(chunk.chunks_exact(channels))
                    {
                        *output = frame
                            .iter()
                            .map(|v| <f32 as cpal::FromSample<T>>::from_sample_(*v))
                            .sum::<f32>()
                            / channels as f32;
                        if !output.is_finite() {
                            mark_failure(&failure, INVALID_SAMPLES);
                            return;
                        }
                        squares += f64::from(*output).powi(2);
                    }
                    if let Err(error) = sender.try_send(block) {
                        mark_failure(
                            &failure,
                            if error.is_full() {
                                QUEUE_FULL
                            } else {
                                WRITER_FAILED
                            },
                        );
                        return;
                    }
                }
                if !data.is_empty() {
                    // Display handoff may drop a measurement when full; unlike
                    // PCM, it never aborts capture or blocks the audio callback.
                    let level = (squares / (data.len() / channels) as f64).sqrt().min(1.0) as f32;
                    let _ = meter.sender.try_send(Measurement {
                        session: meter.session,
                        timestamp,
                        level,
                    });
                }
            },
            move |_| {
                mark_failure(&stream_failure, STREAM_FAILED);
            },
            None,
        )
        .map_err(|e| e.to_string())
}

struct Converter {
    resampler: Option<FftFixedIn<f32>>,
    pending: Vec<f32>,
    output: VecDeque<f32>,
    skip: usize,
    rate: u32,
    input: u64,
    written: u64,
}

impl Converter {
    fn new(rate: u32) -> Result<Self, String> {
        let resampler = if rate == 16000 {
            None
        } else {
            Some(
                FftFixedIn::<f32>::new(rate as usize, 16000, BLOCK, 2, 1)
                    .map_err(|e| e.to_string())?,
            )
        };
        let skip = resampler.as_ref().map_or(0, Resampler::output_delay);
        Ok(Self {
            resampler,
            pending: Vec::with_capacity(BLOCK),
            output: VecDeque::new(),
            skip,
            rate,
            input: 0,
            written: 0,
        })
    }
    fn push(
        &mut self,
        samples: &[f32],
        mut write: impl FnMut(i16) -> Result<(), String>,
    ) -> Result<(), String> {
        self.input += samples.len() as u64;
        if self.resampler.is_none() {
            for value in samples {
                write(pcm16(*value))?;
                self.written += 1;
            }
            return Ok(());
        }
        for value in samples {
            self.pending.push(*value);
            if self.pending.len() == BLOCK {
                self.process(false)?;
            }
        }
        self.drain(&mut write)
    }
    fn process(&mut self, partial: bool) -> Result<(), String> {
        let resampler = self.resampler.as_mut().ok_or("Missing resampler")?;
        let output = if partial && self.pending.is_empty() {
            resampler.process_partial::<&[f32]>(None, None)
        } else if partial {
            resampler.process_partial(Some(&[self.pending.as_slice()]), None)
        } else {
            resampler.process(&[self.pending.as_slice()], None)
        }
        .map_err(|e| e.to_string())?;
        self.pending.clear();
        for &value in &output[0] {
            if self.skip > 0 {
                self.skip -= 1;
            } else {
                self.output.push_back(value);
            }
        }
        Ok(())
    }
    fn drain(&mut self, write: &mut impl FnMut(i16) -> Result<(), String>) -> Result<(), String> {
        let target = self.input * 16000 / self.rate as u64;
        while self.written < target {
            let Some(value) = self.output.pop_front() else {
                break;
            };
            write(pcm16(value))?;
            self.written += 1;
        }
        Ok(())
    }
    fn finish(&mut self, mut write: impl FnMut(i16) -> Result<(), String>) -> Result<(), String> {
        if self.resampler.is_none() {
            return Ok(());
        }
        let target = self.input * 16000 / self.rate as u64;
        for _ in 0..10 {
            self.process(true)?;
            self.drain(&mut write)?;
            if self.written == target {
                return Ok(());
            }
        }
        Err("Resampler tail could not be drained".into())
    }
}

fn pcm16(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * 32768.0)
        .round()
        .clamp(-32768.0, 32767.0) as i16
}

#[cfg(test)]
fn write_audio(
    file: File,
    audio: AudioFile,
    receiver: Receiver<Block>,
    rate: u32,
) -> Result<WrittenAudio, String> {
    write_audio_with_chunks(file, audio, receiver, rate, None)
}
fn write_audio_with_chunks(
    file: File,
    audio: AudioFile,
    receiver: Receiver<Block>,
    rate: u32,
    mut chunks: Option<ChunkWriter>,
) -> Result<WrittenAudio, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer =
        hound::WavWriter::new(BufWriter::new(file), spec).map_err(|e| e.to_string())?;
    let mut converter = Converter::new(rate)?;
    let result = (|| {
        for block in receiver {
            converter.push(&block.samples[..block.len], |sample| {
                if let Some(chunks) = &mut chunks {
                    chunks.push(sample);
                }
                writer.write_sample(sample).map_err(|e| e.to_string())
            })?;
        }
        converter.finish(|sample| {
            if let Some(chunks) = &mut chunks {
                chunks.push(sample);
            }
            writer.write_sample(sample).map_err(|e| e.to_string())
        })
    })();
    let samples = writer.duration();
    let audio = audio.finish_write(writer.finalize())?;
    Ok(WrittenAudio {
        audio,
        samples,
        error: result
            .err()
            .or_else(|| chunks.as_mut().and_then(ChunkWriter::finish)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    #[test]
    fn interrupted_capture_keeps_finalized_audio_but_cancel_discards_it() {
        let root =
            std::env::temp_dir().join(format!("voicepaste-audio-writer-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Directory(PathBuf);
        impl Drop for Directory {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _directory = Directory(root.clone());
        for cancel in [false, true] {
            let path = root.join(format!("fixture-{cancel}.wav"));
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            let audio = AudioFile { path: path.clone() };
            let (sender, receiver) = bounded(2);
            sender
                .send(Block {
                    samples: [0.25; BLOCK],
                    len: BLOCK,
                })
                .unwrap();
            sender
                .send(Block {
                    samples: [-0.25; BLOCK],
                    len: 137,
                })
                .unwrap();
            drop(sender);
            let recording = Recording {
                stream: None,
                writer: Some(thread::spawn(move || {
                    write_audio(file, audio, receiver, 48000)
                })),
                failure: Arc::new(AtomicU8::new(QUEUE_FULL)),
                chunks: None,
                pause_cuts: None,
            };
            if cancel {
                let (meter, _) = bounded(1);
                Microphone::new(root.clone(), meter, Instant::now())
                    .discard(recording)
                    .unwrap();
                assert!(!path.exists());
                continue;
            }
            let error = recording.finish().err().unwrap();
            assert!(error.contains("could not keep up"));
            assert!(error.contains(&path.display().to_string()));
            let mut wav = hound::WavReader::open(&path).unwrap();
            assert_eq!(wav.spec().channels, 1);
            assert_eq!(wav.spec().sample_rate, 16000);
            assert_eq!(wav.spec().bits_per_sample, 16);
            assert_eq!(wav.samples::<i16>().count(), (BLOCK + 137) * 16000 / 48000);
        }
    }
    #[test]
    fn pcm_clamps_without_wraparound() {
        assert_eq!(
            [pcm16(-2.0), pcm16(-1.0), pcm16(0.0), pcm16(1.0), pcm16(2.0)],
            [-32768, -32768, 0, 32767, 32767]
        );
    }
    #[test]
    fn resampling_preserves_duration_including_partial_tail() {
        for rate in [8000, 16000, 44100, 48000, 96000] {
            let mut converter = Converter::new(rate).unwrap();
            let input = vec![0.0; rate as usize + 137];
            let mut output = Vec::new();
            for chunk in input.chunks(727) {
                converter
                    .push(chunk, |v| {
                        output.push(v);
                        Ok(())
                    })
                    .unwrap();
            }
            converter
                .finish(|v| {
                    output.push(v);
                    Ok(())
                })
                .unwrap();
            assert_eq!(output.len(), input.len() * 16000 / rate as usize, "{rate}");
            assert!(output.iter().all(|v| *v == 0));
        }
    }
}
