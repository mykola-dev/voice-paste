//! NeMo export ABI: waveform -> pinned nemo128 frontend -> encoder -> TDT joint.
//! Reference graph contract: istupakov/onnx-asr (MIT), models/nemo.py.
use ort::{execution_providers::CUDAExecutionProvider, session::Session, value::Tensor};
use std::{fs, path::Path};

pub struct Features {
    data: Vec<f32>,
    frames: usize,
    length: i64,
}

pub struct Engine {
    frontend: Session,
    encoder: Session,
    joint: Session,
    vocabulary: Vec<String>,
}

fn session(path: &Path, cuda: bool, profile: Option<&Path>) -> Result<Session, String> {
    let mut builder = Session::builder()
        .map_err(|e| e.to_string())?
        .with_intra_threads(4)
        .map_err(|e| e.to_string())?
        .with_inter_threads(1)
        .map_err(|e| e.to_string())?;
    if cuda {
        builder = builder
            .with_execution_providers([CUDAExecutionProvider::default().build().error_on_failure()])
            .map_err(|e| format!("CUDA initialization failed: {e}"))?;
    }
    if let Some(profile) = profile {
        builder = builder.with_profiling(profile).map_err(|e| e.to_string())?;
    }
    builder.commit_from_file(path).map_err(|e| e.to_string())
}

impl Engine {
    pub fn open(model: &Path, cuda: bool) -> Result<Self, String> {
        let vocabulary = parse_vocabulary(
            &fs::read_to_string(model.join("vocab.txt")).map_err(|e| e.to_string())?,
        )?;
        let profiles = if cuda {
            Some(
                tempfile::Builder::new()
                    .prefix("voicepaste-cuda-check-")
                    .tempdir()
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        let encoder_profile = profiles.as_ref().map(|dir| dir.path().join("encoder"));
        let joint_profile = profiles.as_ref().map(|dir| dir.path().join("joint"));
        let mut engine = Self {
            // Feature extraction and Silero stay on CPU; neural inference uses
            // the requested device. Dynamic INT8 graphs are CPU kernels only.
            frontend: session(&model.join("nemo128.onnx"), false, None)?,
            encoder: session(
                &model.join(if cuda {
                    "encoder-model.onnx"
                } else {
                    "encoder-model.int8.onnx"
                }),
                cuda,
                encoder_profile.as_deref(),
            )?,
            joint: session(
                &model.join(if cuda {
                    "decoder_joint-model.onnx"
                } else {
                    "decoder_joint-model.int8.onnx"
                }),
                cuda,
                joint_profile.as_deref(),
            )?,
            vocabulary,
        };
        if let Some(profiles) = profiles {
            // ORT legitimately schedules shape metadata on CPU even with CUDA.
            // Verify executed neural kernels, not merely provider registration.
            // Warm-up uses silence and profiles stop before any user audio runs.
            let validation = (|| {
                let features = engine.prepare(&vec![0.0; 16000])?;
                engine.decode(features).map(|_| ())
            })();
            // Finish both profiles even on warm-up/validation failure, before
            // deleting their uniquely owned directory or returning an engine.
            let paths = [engine.encoder.end_profiling(), engine.joint.end_profiling()];
            let validation = validation.and_then(|()| {
                for path in paths {
                    let path = path.map_err(|e| e.to_string())?;
                    let path = Path::new(&path);
                    if !path.starts_with(profiles.path())
                        || fs::metadata(path).map_err(|e| e.to_string())?.len() > 32 * 1024 * 1024
                    {
                        return Err("Invalid CUDA verification profile".to_string());
                    }
                    verify_cuda_profile(&fs::read_to_string(path).map_err(|e| e.to_string())?)?;
                }
                Ok(())
            });
            if let Err(error) = validation {
                drop(engine);
                profiles
                    .close()
                    .map_err(|e| format!("{error}; CUDA profile cleanup failed: {e}"))?;
                return Err(error);
            }
            profiles.close().map_err(|e| e.to_string())?;
        }
        Ok(engine)
    }

    pub fn prepare(&mut self, audio: &[f32]) -> Result<Features, String> {
        if audio.is_empty() || audio.len() > 30 * 16000 || !audio.iter().all(|x| x.is_finite()) {
            return Err("Invalid Parakeet audio chunk".into());
        }
        // NeMo reflection padding needs a minimum input length. Keep the true
        // waveform length so padding never becomes additional recognized speech.
        let mut padded = audio.to_vec();
        padded.resize(padded.len().max(512), 0.0);
        let output = self.frontend.run(ort::inputs![
            "waveforms" => Tensor::from_array(([1, padded.len()], padded)).map_err(|e| e.to_string())?,
            "waveforms_lens" => Tensor::from_array(([1], vec![audio.len() as i64])).map_err(|e| e.to_string())?
        ]).map_err(|e| e.to_string())?;
        let (shape, data) = output["features"]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let length = output["features_lens"]
            .try_extract_tensor::<i64>()
            .map_err(|e| e.to_string())?
            .1;
        if shape.len() != 3
            || shape[0] != 1
            || shape[1] != 128
            || shape[2] <= 0
            || length.len() != 1
            || length[0] < 0
            || length[0] > shape[2]
        {
            return Err("Invalid NeMo frontend output".into());
        }
        Ok(Features {
            data: data.to_vec(),
            frames: shape[2] as usize,
            length: length[0],
        })
    }

    pub fn decode(&mut self, features: Features) -> Result<String, String> {
        let output = self.encoder.run(ort::inputs![
            "audio_signal" => Tensor::from_array(([1, 128, features.frames], features.data)).map_err(|e| e.to_string())?,
            "length" => Tensor::from_array(([1], vec![features.length])).map_err(|e| e.to_string())?
        ]).map_err(|e| e.to_string())?;
        let (shape, encoded) = output["outputs"]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let lengths = output["encoded_lengths"]
            .try_extract_tensor::<i64>()
            .map_err(|e| e.to_string())?
            .1;
        if shape.len() != 3
            || shape[0] != 1
            || shape[1] != 1024
            || shape[2] <= 0
            || lengths.len() != 1
            || lengths[0] < 0
            || lengths[0] > shape[2]
        {
            return Err("Invalid Parakeet encoder output".into());
        }
        let stride = shape[2] as usize;
        let frames = lengths[0] as usize;
        let blank = self.vocabulary.len() - 1;
        let mut previous = blank as i32;
        let mut h = vec![0.0f32; 2 * 640];
        let mut c = h.clone();
        let mut text = String::new();
        let mut frame = 0;
        let mut repeated = 0;
        while frame < frames {
            let signal: Vec<_> = (0..1024)
                .map(|band| encoded[band * stride + frame])
                .collect();
            let output = self.joint.run(ort::inputs![
                "encoder_outputs" => Tensor::from_array(([1, 1024, 1], signal)).map_err(|e| e.to_string())?,
                "targets" => Tensor::from_array(([1, 1], vec![previous])).map_err(|e| e.to_string())?,
                "target_length" => Tensor::from_array(([1], vec![1i32])).map_err(|e| e.to_string())?,
                "input_states_1" => Tensor::from_array(([2, 1, 640], h.clone())).map_err(|e| e.to_string())?,
                "input_states_2" => Tensor::from_array(([2, 1, 640], c.clone())).map_err(|e| e.to_string())?
            ]).map_err(|e| e.to_string())?;
            let logits = output["outputs"]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?
                .1;
            if logits.len() != self.vocabulary.len() + 5 {
                return Err("Invalid TDT logits".into());
            }
            let token = argmax(&logits[..self.vocabulary.len()])?;
            let duration = argmax(&logits[self.vocabulary.len()..])?;
            if token != blank {
                h = state(&output["output_states_1"])?;
                c = state(&output["output_states_2"])?;
                previous = token as i32;
                text.push_str(&self.vocabulary[token]);
            }
            repeated += 1;
            let advance = duration.max(usize::from(token == blank || repeated >= 10));
            if advance > 0 {
                frame += advance;
                repeated = 0;
            }
        }
        Ok(text.replace('▁', " ").trim().to_owned())
    }
}

fn verify_cuda_profile(profile: &str) -> Result<(), String> {
    let events: Vec<serde_json::Value> =
        serde_json::from_str(profile).map_err(|e| e.to_string())?;
    let mut gpu_compute = false;
    for event in events {
        let Some(args) = event.get("args") else {
            continue;
        };
        let Some(op) = args.get("op_name").and_then(|value| value.as_str()) else {
            continue;
        };
        let provider = args.get("provider").and_then(|value| value.as_str());
        if matches!(
            op,
            "MatMul"
                | "Gemm"
                | "FusedMatMul"
                | "Conv"
                | "FusedConv"
                | "LSTM"
                | "GRU"
                | "RNN"
                | "Attention"
                | "MultiHeadAttention"
                | "LayerNormalization"
                | "Softmax"
        ) {
            match provider {
                Some("CUDAExecutionProvider") => gpu_compute = true,
                Some("CPUExecutionProvider") => {
                    return Err(format!("CUDA neural inference fell back to CPU for {op}"));
                }
                _ => {}
            }
        }
    }
    if !gpu_compute {
        return Err("CUDA neural execution was not confirmed".into());
    }
    Ok(())
}

fn state(value: &ort::value::DynValue) -> Result<Vec<f32>, String> {
    let (shape, data) = value
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;
    if shape.as_ref() != [2, 1, 640] || !data.iter().all(|v| v.is_finite()) {
        return Err("Invalid TDT recurrent state".into());
    }
    Ok(data.to_vec())
}

fn argmax(values: &[f32]) -> Result<usize, String> {
    if values.is_empty() || !values.iter().all(|v| v.is_finite()) {
        return Err("Invalid TDT scores".into());
    }
    // Match ONNX/NumPy argmax: the first index wins ties.
    Ok((1..values.len()).fold(0, |best, index| {
        if values[index] > values[best] {
            index
        } else {
            best
        }
    }))
}

fn parse_vocabulary(text: &str) -> Result<Vec<String>, String> {
    let mut vocabulary = Vec::new();
    for line in text.lines() {
        let (token, id) = line.rsplit_once(' ').ok_or("Invalid Parakeet vocabulary")?;
        if id.parse::<usize>().map_err(|e| e.to_string())? != vocabulary.len() || token.is_empty() {
            return Err("Parakeet vocabulary IDs must be contiguous".into());
        }
        vocabulary.push(token.to_owned());
    }
    if vocabulary.len() != 8193 || vocabulary.last().map(String::as_str) != Some("<blk>") {
        return Err("Unsupported Parakeet vocabulary".into());
    }
    Ok(vocabulary)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_native_scores_and_vocabulary_fail_closed() {
        assert!(argmax(&[]).is_err());
        assert!(argmax(&[f32::NAN]).is_err());
        assert_eq!(argmax(&[-1., 3., 2.]).unwrap(), 1);
        assert_eq!(argmax(&[3., 3., 2.]).unwrap(), 0);
        assert!(parse_vocabulary("hello 1\n<blk> 0").is_err());
        assert!(parse_vocabulary("hello 0").is_err());
    }

    #[test]
    fn cuda_verification_requires_neural_gpu_work_and_rejects_cpu_compute() {
        assert!(
            verify_cuda_profile(
                r#"[{"args":{"op_name":"Shape","provider":"CPUExecutionProvider"}}]"#
            )
            .is_err()
        );
        assert!(verify_cuda_profile(r#"[{"args":{"op_name":"MatMul","provider":"CUDAExecutionProvider"}},{"args":{"op_name":"Shape","provider":"CPUExecutionProvider"}}]"#).is_ok());
        assert!(verify_cuda_profile(r#"[{"args":{"op_name":"MatMul","provider":"CUDAExecutionProvider"}},{"args":{"op_name":"Conv","provider":"CPUExecutionProvider"}}]"#).is_err());
    }
}
