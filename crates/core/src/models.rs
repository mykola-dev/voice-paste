use serde::Deserialize;

pub const PARAKEET_ID: &str = "parakeet-tdt-0.6b-v3";
pub const TINYASR_ID: &str = "tinyasr-en-ru-uk";

/// Device a model actually runs on. A CPU-only engine keeps the saved choice
/// intact for other models without requesting or reporting a GPU.
pub fn effective_device(model: &str, saved: crate::settings::Device) -> crate::settings::Device {
    if model == TINYASR_ID {
        crate::settings::Device::Cpu
    } else {
        saved
    }
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct Artifact {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct Model {
    pub name: String,
    pub repository: String,
    pub revision: String,
    pub files: Vec<Artifact>,
}
#[derive(Deserialize)]
struct Catalog {
    models: Vec<Model>,
    #[serde(default)]
    vad: Option<Model>,
}

pub fn catalog() -> Result<Vec<Model>, String> {
    let catalog: Catalog = serde_json::from_str(include_str!("../assets/model-artifacts.json"))
        .map_err(|e| e.to_string())?;
    Ok(catalog.models)
}
pub fn catalog_for(platform: crate::settings::SettingsPlatform) -> Result<Vec<Model>, String> {
    if platform == crate::settings::SettingsPlatform::Windows {
        return catalog();
    }
    let catalog: Catalog =
        serde_json::from_str(include_str!("../assets/macos-model-artifacts.json"))
            .map_err(|e| e.to_string())?;
    // TinyASR files are identical on both platforms, so they are pinned once.
    let mut models = catalog.models;
    models.push(find(TINYASR_ID)?);
    Ok(models)
}
pub fn find_for(name: &str, platform: crate::settings::SettingsPlatform) -> Result<Model, String> {
    catalog_for(platform)?
        .into_iter()
        .find(|model| model.name == name)
        .ok_or_else(|| format!("Unsupported model: {name}"))
}
pub fn macos_vad() -> Result<Model, String> {
    let catalog: Catalog =
        serde_json::from_str(include_str!("../assets/macos-model-artifacts.json"))
            .map_err(|e| e.to_string())?;
    catalog
        .vad
        .ok_or("Missing pinned macOS VAD artifact".into())
}
pub fn find(name: &str) -> Result<Model, String> {
    catalog()?
        .into_iter()
        .find(|model| model.name == name)
        .ok_or_else(|| format!("Unsupported model: {name}"))
}

/// Visible label for the Settings model dropdown. Internal ids, saved configs
/// and on-disk model folders stay unchanged; the label identifies the model family.
pub fn display_name(name: &str) -> String {
    if name == PARAKEET_ID {
        "Parakeet TDT v3".into()
    } else if name == TINYASR_ID {
        "TinyASR".into()
    } else {
        format!("Whisper {name}")
    }
}

/// Reverse of `display_name` for dropdown selections. Labels that do not match
/// a catalog model pass through unchanged, preserving previously accepted
/// custom values instead of corrupting them.
pub fn id_from_display(label: &str) -> String {
    id_from_display_in(label, &catalog().unwrap_or_default())
}

pub fn id_from_display_for(label: &str, platform: crate::settings::SettingsPlatform) -> String {
    id_from_display_in(label, &catalog_for(platform).unwrap_or_default())
}

pub fn id_from_display_in(label: &str, models: &[Model]) -> String {
    if let Some(model) = models
        .iter()
        .find(|model| display_name(&model.name) == label)
    {
        return model.name.clone();
    }
    match label.strip_prefix("Whisper ") {
        Some(id) if models.iter().any(|model| model.name == id) => id.to_owned(),
        _ => label.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parakeet_is_pinned_and_distinct_from_whisper() {
        let model = find(PARAKEET_ID).unwrap();
        assert_eq!(display_name(&model.name), "Parakeet TDT v3");
        assert_eq!(id_from_display("Parakeet TDT v3"), PARAKEET_ID);
        assert_eq!(model.revision.len(), 40);
        assert_eq!(model.files.len(), 7);
        for path in [
            "encoder-model.int8.onnx",
            "decoder_joint-model.int8.onnx",
            "nemo128.onnx",
            "vocab.txt",
            "encoder-model.onnx",
            "encoder-model.onnx.data",
            "decoder_joint-model.onnx",
        ] {
            let artifact = model.files.iter().find(|file| file.path == path).unwrap();
            assert!(artifact.bytes > 0);
            assert_eq!(artifact.sha256.len(), 64);
            assert!(artifact.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()));
        }
        let mut settings =
            crate::settings::Settings::from_json(crate::settings::INITIAL_SETTINGS).unwrap();
        let prompt = "Keep my saved vocabulary Україна";
        settings.custom_initial_prompt = prompt.into();
        settings.model = PARAKEET_ID.into();
        settings.device = crate::settings::Device::Cpu;
        settings.validate().unwrap();
        assert_eq!(settings.custom_initial_prompt, prompt);
        settings.device = crate::settings::Device::CudaOnly;
        settings.validate().unwrap();
        settings.device = crate::settings::Device::CudaAuto;
        settings.validate().unwrap();
    }
    #[test]
    fn tinyasr_is_pinned_and_always_runs_on_cpu() {
        use crate::settings::Device;
        let model = find(TINYASR_ID).unwrap();
        assert_eq!(model.revision.len(), 40);
        for path in [
            "models/en-ru-uk.tzf.gz",
            "models/silero_vad.onnx.gz",
            "models/tinylid.bin.gz",
        ] {
            let artifact = model.files.iter().find(|file| file.path == path).unwrap();
            assert!(artifact.bytes > 0);
            assert_eq!(artifact.sha256.len(), 64);
        }
        let mut settings =
            crate::settings::Settings::from_json(crate::settings::INITIAL_SETTINGS).unwrap();
        settings.model = TINYASR_ID.into();
        settings.device = Device::CudaOnly;
        settings.validate().unwrap();
        let options = crate::settings::TranscriptionOptions::from(&settings);
        assert_eq!(options.device, Device::Cpu);
        assert_eq!(settings.device, Device::CudaOnly);
        let filter = crate::statistics::Filter::from_settings(&settings).unwrap();
        assert_eq!(filter.device, Device::Cpu);
        assert_eq!(
            effective_device(PARAKEET_ID, Device::CudaAuto),
            Device::CudaAuto
        );
    }
    #[test]
    fn macos_catalog_has_full_size_ggml_models_independent_vad_and_shared_tinyasr() {
        let mut models = catalog_for(crate::settings::SettingsPlatform::Macos).unwrap();
        let tinyasr = models.pop().unwrap();
        assert_eq!(tinyasr.name, TINYASR_ID);
        assert_eq!(tinyasr.revision, find(TINYASR_ID).unwrap().revision);
        assert_eq!(
            models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["large-v2", "large-v3", "large-v3-turbo"]
        );
        for model in &models {
            assert_eq!(model.revision.len(), 40);
            assert_eq!(model.files.len(), 1);
            assert_eq!(model.files[0].path, format!("ggml-{}.bin", model.name));
            assert!(model.files[0].bytes > 1_500_000_000);
            assert_eq!(model.files[0].sha256.len(), 64);
            assert!(model.files[0].sha256.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        let vad = macos_vad().unwrap();
        assert_eq!(vad.name, "silero-v6.2.0");
        assert_eq!(vad.files[0].bytes, 885098);
        assert_eq!(vad.files[0].sha256.len(), 64);
        assert_ne!(find("large-v2").unwrap().revision, models[0].revision);
    }

    #[test]
    fn display_labels_round_trip_through_catalog_ids() {
        for platform in [
            crate::settings::SettingsPlatform::Windows,
            crate::settings::SettingsPlatform::Macos,
        ] {
            for model in catalog_for(platform).unwrap() {
                assert_eq!(
                    id_from_display_for(&display_name(&model.name), platform),
                    model.name
                );
            }
        }
    }

    #[test]
    fn reverse_mapping_uses_only_the_supplied_catalog() {
        let mut model = catalog().unwrap().remove(0);
        model.name = "exclusive-model".into();
        let label = display_name(&model.name);
        assert_eq!(id_from_display_in(&label, &[model]), "exclusive-model");
        assert_eq!(id_from_display_in(&label, &[]), label);
        assert_eq!(id_from_display(&label), label);
    }

    #[test]
    fn large_v3_is_available_separately_from_turbo() {
        let model = find("large-v3").unwrap();
        assert_eq!(display_name(&model.name), "Whisper large-v3");
        assert_eq!(model.repository, "Systran/faster-whisper-large-v3");
        assert_ne!(model.repository, find("large-v3-turbo").unwrap().repository);
        assert_eq!(model.revision.len(), 40);
        for path in [
            "config.json",
            "model.bin",
            "preprocessor_config.json",
            "tokenizer.json",
            "vocabulary.json",
        ] {
            let artifact = model.files.iter().find(|file| file.path == path).unwrap();
            assert!(artifact.bytes > 0);
            assert_eq!(artifact.sha256.len(), 64);
            assert!(artifact.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()));
        }
        assert_eq!(model.files.len(), 5);
    }

    #[test]
    fn unknown_labels_pass_through_unchanged() {
        assert_eq!(id_from_display("large-v2"), "large-v2");
        assert_eq!(id_from_display("custom-model"), "custom-model");
        assert_eq!(
            id_from_display("Whisper custom-model"),
            "Whisper custom-model"
        );
    }
}
