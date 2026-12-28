//! The PCM recording contract between the host and every worker.
use std::path::Path;
pub const RATE: usize = 16000;

pub fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let mut wav = hound::WavReader::open(path).map_err(|e| e.to_string())?;
    let spec = wav.spec();
    if spec.channels != 1
        || spec.sample_rate != RATE as u32
        || spec.bits_per_sample != 16
        || spec.sample_format != hound::SampleFormat::Int
    {
        return Err("STT requires PCM16 mono 16 kHz WAV".into());
    }
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(wav.duration() as usize)
        .map_err(|e| format!("Not enough memory for audio: {e}"))?;
    for sample in wav.samples::<i16>() {
        samples.push(sample.map_err(|e| e.to_string())? as f32 / 32768.0);
    }
    Ok(samples)
}
