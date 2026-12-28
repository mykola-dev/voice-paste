//! Pinned inference artifacts and device requirements; no filesystem or native APIs.
use crate::{models::Artifact, settings::Device};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const STT_WORKER: &str = "voicepaste-stt-worker.exe";
pub const TINYASR_WORKER: &str = "voicepaste-tinyasr-worker.exe";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub kind: String,
    pub archive: Artifact,
    pub files: Vec<Artifact>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub schema: u32,
    pub release: String,
    pub packs: Vec<Pack>,
}

pub fn safe_path(value: &str) -> bool {
    !value.is_empty()
        && value.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with([' ', '.'])
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && !matches!(
                    part.split('.')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_uppercase()
                        .as_str(),
                    "CON"
                        | "PRN"
                        | "AUX"
                        | "NUL"
                        | "COM1"
                        | "COM2"
                        | "COM3"
                        | "COM4"
                        | "COM5"
                        | "COM6"
                        | "COM7"
                        | "COM8"
                        | "COM9"
                        | "LPT1"
                        | "LPT2"
                        | "LPT3"
                        | "LPT4"
                        | "LPT5"
                        | "LPT6"
                        | "LPT7"
                        | "LPT8"
                        | "LPT9"
                )
                && !part.eq_ignore_ascii_case("data")
                && !part.eq_ignore_ascii_case("config.json")
        })
}

/// TinyASR's GPL engine has its own program, apart from proprietary GPU libraries.
/// Names are Windows file names; macOS bundles the same programs without `.exe`.
pub fn worker(model: &str) -> &'static str {
    if model == crate::models::TINYASR_ID {
        TINYASR_WORKER
    } else {
        STT_WORKER
    }
}

impl Catalog {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != 1 || !safe_path(&self.release) || self.release.contains('/') {
            return Err("Unsupported runtime catalog".into());
        }
        let mut kinds = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for pack in &self.packs {
            if !matches!(pack.kind.as_str(), "base" | "cublas" | "parakeet-cuda")
                || !kinds.insert(pack.kind.as_str())
                || pack.files.is_empty()
                || pack.archive.path.contains('/')
                || !pack.archive.path.ends_with(".zip")
            {
                return Err("Invalid runtime pack".into());
            }
            for file in std::iter::once(&pack.archive).chain(&pack.files) {
                if !safe_path(&file.path)
                    || file.bytes == 0
                    || file.sha256.len() != 64
                    || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err("Invalid pinned runtime artifact".into());
                }
            }
            for file in &pack.files {
                if !paths.insert(file.path.to_ascii_lowercase()) {
                    return Err("Overlapping runtime artifacts".into());
                }
            }
        }
        if kinds != BTreeSet::from(["base", "cublas", "parakeet-cuda"])
            || !paths.contains(STT_WORKER)
        {
            return Err("Incomplete runtime catalog".into());
        }
        Ok(())
    }

    pub fn selected(&self, model: &str, device: Device) -> Vec<&Pack> {
        let device = crate::models::effective_device(model, device);
        self.packs
            .iter()
            .filter(|pack| {
                pack.kind == "base"
                    || (device != Device::Cpu
                        && (pack.kind == "cublas" || model == crate::models::PARAKEET_ID))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_does_not_fetch_unused_backends_or_gpu_on_cpu() {
        let file = Artifact {
            path: "fixture".into(),
            bytes: 1,
            sha256: "a".repeat(64),
        };
        let catalog = Catalog {
            schema: 1,
            release: "v1.0.0".into(),
            packs: ["base", "cublas", "parakeet-cuda"]
                .map(|kind| Pack {
                    kind: kind.into(),
                    archive: file.clone(),
                    files: vec![],
                })
                .into(),
        };
        for model in ["large-v3", crate::models::PARAKEET_ID] {
            assert_eq!(catalog.selected(model, Device::Cpu).len(), 1);
        }
        for device in [Device::CudaAuto, Device::CudaOnly] {
            assert_eq!(catalog.selected("large-v3", device).len(), 2);
            assert_eq!(catalog.selected(crate::models::TINYASR_ID, device).len(), 1);
            assert_eq!(
                catalog.selected(crate::models::PARAKEET_ID, device).len(),
                3
            );
        }
    }
    #[test]
    fn only_tinyasr_uses_the_gpl_worker_program() {
        assert_eq!(worker(crate::models::TINYASR_ID), TINYASR_WORKER);
        for model in ["large-v3", crate::models::PARAKEET_ID] {
            assert_eq!(worker(model), STT_WORKER);
        }
    }
    #[test]
    fn runtime_paths_cannot_escape_or_own_user_data() {
        for path in [
            "../bad",
            "C:/bad",
            "a\\b",
            "a//b",
            "CON.dll",
            "a/COM1",
            "a.",
            "data/a",
            "config.json",
        ] {
            assert!(!safe_path(path), "{path}");
        }
        assert!(safe_path("notices/native/ONNX-LICENSE.txt"));
    }
}
