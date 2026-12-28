use serde::{Deserialize, Serialize};

// Public initial values. Personal prompts belong only in app-local configuration.
pub const INITIAL_SETTINGS: &str = include_str!("../assets/default-settings.json");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub version: u32,
    pub hotkey: String,
    pub paste_shortcut: PasteShortcut,
    pub model: String,
    pub device: Device,
    #[serde(default)]
    pub quantization: Quantization,
    pub language_mode: Language,
    pub enable_vad: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_paste: Option<LivePasteSettings>,
    pub keep_in_memory: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub start_at_login: bool,
    pub indicator_color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_acrylic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_transparency: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_amplification: Option<u8>,
    pub debug_logging: bool,
    #[serde(default)]
    pub custom_initial_prompt: String,
    pub beam_size: u8,
    pub settings_window_width: f64,
    pub settings_window_height: f64,
    pub settings_window_left: f64,
    pub settings_window_top: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_prompt_height: Option<f64>,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// Input-level segmentation policy; dBFS is RMS relative to full-scale PCM.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct LivePasteSettings {
    pub enabled: bool,
    /// Delivery for segmented capture; omitted fields preserve saved live behavior.
    #[serde(skip_serializing_if = "is_false")]
    pub paste_on_stop: bool,
    pub pause_ms: u16,
    pub silence_dbfs: i16,
}
impl Default for LivePasteSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            paste_on_stop: false,
            pause_ms: 600,
            silence_dbfs: -40,
        }
    }
}
impl LivePasteSettings {
    pub fn mode(self) -> TranscriptionMode {
        if !self.enabled {
            TranscriptionMode::AfterStop
        } else if self.paste_on_stop {
            TranscriptionMode::Chunked
        } else {
            TranscriptionMode::Live
        }
    }

    pub fn set_mode(&mut self, mode: TranscriptionMode) {
        self.enabled = mode != TranscriptionMode::AfterStop;
        self.paste_on_stop = mode == TranscriptionMode::Chunked;
    }

    pub fn validate(self) -> Result<(), String> {
        if !(200..=2000).contains(&self.pause_ms) {
            return Err("Live insertion pause must be 200..2000 ms".into());
        }
        if !(-70..=-15).contains(&self.silence_dbfs) {
            return Err("Silence threshold must be -70..-15 dBFS".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptionMode {
    AfterStop,
    Chunked,
    Live,
}

/// Shared appearance intent; adapters choose native material support, never defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayAppearance {
    pub acrylic: bool,
    pub transparency: u8,
    pub waveform_amplification: u8,
}
impl Default for OverlayAppearance {
    fn default() -> Self {
        // One common transparency value for both material modes.
        Self {
            acrylic: true,
            transparency: 40,
            waveform_amplification: 10,
        }
    }
}
impl OverlayAppearance {
    pub fn background_alpha(self) -> u8 {
        ((u16::from(100 - self.transparency.min(100)) * 255 + 50) / 100) as u8
    }
}

pub const HOTKEY_CHOICES: &[(&str, &str)] = &[
    ("ScrollLock", "ScrollLock"),
    ("Numpad0", "Numpad0"),
    ("Right Alt", "RightAlt"),
    ("Right Ctrl", "RightCtrl"),
    ("F8", "F8"),
    ("F12", "F12"),
];

/// Explicit product policy, selected by composition; never inferred from saved values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPlatform {
    Windows,
    Macos,
}

impl SettingsPlatform {
    pub fn hotkeys(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Windows => HOTKEY_CHOICES,
            Self::Macos => &[
                ("Right Option", "RightAlt"),
                ("Right Command", "RightCommand"),
                ("F8", "F8"),
                ("F12", "F12"),
            ],
        }
    }

    pub fn devices(self) -> &'static [(&'static str, Device)] {
        match self {
            Self::Windows => &[
                ("CUDA (auto CPU fallback)", Device::CudaAuto),
                ("CUDA only", Device::CudaOnly),
                ("CPU", Device::Cpu),
            ],
            // Auto/CPU fallback policy is not yet agreed for the Metal backend.
            Self::Macos => &[("Metal only", Device::MetalOnly), ("CPU", Device::Cpu)],
        }
    }

    pub fn paste_shortcuts(self) -> &'static [(&'static str, PasteShortcut)] {
        match self {
            Self::Windows => &[
                ("Ctrl+V", PasteShortcut::CtrlV),
                ("Ctrl+Shift+V", PasteShortcut::CtrlShiftV),
                ("Shift+Insert", PasteShortcut::ShiftInsert),
            ],
            Self::Macos => &[("Cmd+V", PasteShortcut::CmdV)],
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Device {
    Cpu,
    CudaOnly,
    CudaAuto,
    MetalOnly,
}

/// Whisper GPU weight precision. The host resolves `Auto` when loading a model.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Quantization {
    Off,
    #[default]
    Auto,
    Always,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    Auto,
    En,
    Ua,
    Bilingual,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PasteShortcut {
    CtrlV,
    CtrlShiftV,
    ShiftInsert,
    CmdV,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionOptions {
    pub device: Device,
    pub quantization: Quantization,
    pub language_mode: Language,
    pub enable_vad: bool,
    pub custom_initial_prompt: String,
    pub beam_size: u8,
}

impl From<&Settings> for TranscriptionOptions {
    fn from(settings: &Settings) -> Self {
        Self {
            device: crate::models::effective_device(&settings.model, settings.device),
            quantization: settings.quantization,
            language_mode: settings.language_mode,
            enable_vad: settings.enable_vad,
            custom_initial_prompt: settings.custom_initial_prompt.clone(),
            beam_size: settings.beam_size,
        }
    }
}

impl Settings {
    pub fn overlay_appearance(&self) -> OverlayAppearance {
        let defaults = OverlayAppearance::default();
        OverlayAppearance {
            acrylic: self.overlay_acrylic.unwrap_or(defaults.acrylic),
            transparency: self.overlay_transparency.unwrap_or(defaults.transparency),
            waveform_amplification: self
                .waveform_amplification
                .unwrap_or(defaults.waveform_amplification),
        }
    }
    pub fn overlay_appearance_for(&self, platform: SettingsPlatform) -> OverlayAppearance {
        let mut appearance = self.overlay_appearance();
        if platform == SettingsPlatform::Macos {
            appearance.acrylic = true;
            appearance.transparency = 100;
        }
        appearance
    }
    pub fn initial() -> Result<Self, String> {
        Self::from_json(INITIAL_SETTINGS)
    }

    pub fn initial_for(platform: SettingsPlatform) -> Result<Self, String> {
        let mut settings: Self =
            serde_json::from_str(INITIAL_SETTINGS).map_err(|e| e.to_string())?;
        if platform == SettingsPlatform::Macos {
            settings.hotkey = "RightAlt".into();
            settings.paste_shortcut = PasteShortcut::CmdV;
            settings.device = Device::MetalOnly;
            // TinyASR has not been qualified on a Mac yet, so it is opt-in there.
            settings.model = "large-v2".into();
        }
        settings.validate_for(platform)?;
        Ok(settings)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        Self::from_json_for(text, SettingsPlatform::Windows)
    }

    pub fn from_json_for(text: &str, platform: SettingsPlatform) -> Result<Self, String> {
        let mut value =
            serde_json::to_value(Self::initial_for(platform)?).map_err(|e| e.to_string())?;
        let supplied: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let fields = supplied
            .as_object()
            .ok_or("Settings must be a JSON object")?;
        for (key, field) in fields {
            value[key] = field.clone();
        }
        let mut settings: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
        // Right Control is no longer offered on macOS. Preserve every other
        // preference while moving this retired preset to the new default.
        if platform == SettingsPlatform::Macos
            && Hotkey::parse(&settings.hotkey).ok() == Hotkey::parse("RightCtrl").ok()
        {
            settings.hotkey = "RightAlt".into();
        }
        settings.validate_with_models(&crate::models::catalog_for(platform)?)?;
        Ok(settings)
    }

    pub fn validate_for(&self, platform: SettingsPlatform) -> Result<(), String> {
        self.validate_with_models(&crate::models::catalog_for(platform)?)?;
        if !platform
            .devices()
            .iter()
            .any(|(_, device)| *device == self.device)
        {
            return Err("The saved transcription device is not supported on this platform".into());
        }
        if !platform
            .paste_shortcuts()
            .iter()
            .any(|(_, shortcut)| *shortcut == self.paste_shortcut)
        {
            return Err("The saved paste shortcut is not supported on this platform".into());
        }
        // Preserve Windows custom parser-supported chords, but do not introduce
        // multi-key presets or reinterpret Windows keys on macOS.
        if platform == SettingsPlatform::Macos
            && !platform
                .hotkeys()
                .iter()
                .any(|(_, value)| Hotkey::parse(value).ok() == Hotkey::parse(&self.hotkey).ok())
        {
            return Err(
                "macOS recording keys must be Right Option, Right Command, F8 or F12".into(),
            );
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_with_models(&crate::models::catalog()?)
    }

    /// Validate shared fields against the explicitly supplied model catalog.
    pub fn validate_with_models(&self, models: &[crate::models::Model]) -> Result<(), String> {
        self.live_paste.unwrap_or_default().validate()?;
        if self
            .waveform_amplification
            .is_some_and(|value| !(1..=50).contains(&value))
        {
            return Err("Waveform amplification must be 1..50".into());
        }
        if self.overlay_transparency.is_some_and(|value| value > 100) {
            return Err("Overlay transparency must be 0..100 percent".into());
        }
        if self
            .initial_prompt_height
            .is_some_and(|height| !height.is_finite() || !(80.0..=600.0).contains(&height))
        {
            return Err("Initial prompt height must be 80..600 logical pixels".into());
        }
        if self.version != 1 {
            return Err("Unsupported settings version".into());
        }
        Hotkey::parse(&self.hotkey)?;
        if !models.iter().any(|model| model.name == self.model) {
            return Err(format!("Unsupported model: {}", self.model));
        }
        if !(1..=10).contains(&self.beam_size) {
            return Err("beamSize must be 1..10".into());
        }
        let color = self.indicator_color.as_bytes();
        if color.len() != 7 || color[0] != b'#' || !color[1..].iter().all(u8::is_ascii_hexdigit) {
            return Err("indicatorColor must be #RRGGBB".into());
        }
        if ![
            self.settings_window_width,
            self.settings_window_height,
            self.settings_window_left,
            self.settings_window_top,
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return Err("Window geometry must be finite".into());
        }
        if !(480.0..=1400.0).contains(&self.settings_window_width)
            || !(420.0..=1200.0).contains(&self.settings_window_height)
        {
            return Err("Window dimensions outside supported bounds".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub modifiers: u32,
    pub key: u32,
}

impl Hotkey {
    pub fn parse(text: &str) -> Result<Self, String> {
        let parts: Vec<_> = text.split('+').map(str::trim).collect();
        let (key, modifiers) = parts.split_last().ok_or("Empty hotkey")?;
        let mut flags = 0;
        for modifier in modifiers {
            let flag = match modifier.to_ascii_lowercase().as_str() {
                "alt" => 1,
                "ctrl" | "control" => 2,
                "shift" => 4,
                "win" => 8,
                _ => return Err("Unknown hotkey modifier".into()),
            };
            if flags & flag != 0 {
                return Err("Duplicate hotkey modifier".into());
            }
            flags |= flag;
        }
        let upper = key.to_ascii_uppercase();
        let key = match upper.as_str() {
            "SCROLLLOCK" => 0x91,
            "NUMPAD0" => 0x60,
            "RIGHTALT" | "RIGHT ALT" => 0xa5,
            "RIGHTCTRL" | "RIGHT CTRL" => 0xa3,
            "RIGHTCOMMAND" | "RIGHT COMMAND" | "RIGHTCMD" => 0x5c,
            "SPACE" => 0x20,
            "INSERT" => 0x2d,
            _ if upper.len() == 1 && upper.as_bytes()[0].is_ascii_alphanumeric() => {
                upper.as_bytes()[0] as u32
            }
            _ => upper
                .strip_prefix('F')
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| (1..=24).contains(n))
                .map(|n| 0x70 + n - 1)
                .ok_or("Unsupported hotkey key")?,
        };
        Ok(Self {
            modifiers: flags,
            key,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transcription_modes_preserve_legacy_choices_and_round_trip_with_prompts() {
        let mut settings = Settings::initial().unwrap();
        settings.custom_initial_prompt = "Збережений prompt 🙂".into();
        assert_eq!(
            settings.live_paste.unwrap().mode(),
            TranscriptionMode::Chunked
        );
        for mode in [
            TranscriptionMode::AfterStop,
            TranscriptionMode::Chunked,
            TranscriptionMode::Live,
        ] {
            settings.live_paste.as_mut().unwrap().set_mode(mode);
            let json = serde_json::to_string(&settings).unwrap();
            let restored = Settings::from_json(&json).unwrap();
            assert_eq!(restored, settings);
            assert_eq!(restored.live_paste.unwrap().mode(), mode);
            assert_eq!(restored.custom_initial_prompt, "Збережений prompt 🙂");
        }
        let old = Settings::from_json(r#"{"livePaste":{"enabled":false,"pauseMs":800}}"#).unwrap();
        assert_eq!(old.live_paste.unwrap().mode(), TranscriptionMode::AfterStop);
        assert_eq!(old.live_paste.unwrap().pause_ms, 800);
        assert!(!serde_json::to_string(&old).unwrap().contains("pasteOnStop"));
        let old_live = Settings::from_json(r#"{"livePaste":{"enabled":true}}"#).unwrap();
        assert_eq!(old_live.live_paste.unwrap().mode(), TranscriptionMode::Live);
    }
    #[test]
    fn quantization_defaults_to_auto_for_old_settings_and_round_trips() {
        let old = Settings::from_json(r#"{"model":"large-v3"}"#).unwrap();
        assert_eq!(old.quantization, Quantization::Auto);
        for choice in [Quantization::Off, Quantization::Auto, Quantization::Always] {
            let mut settings = old.clone();
            settings.quantization = choice;
            let saved = serde_json::to_string(&settings).unwrap();
            assert_eq!(Settings::from_json(&saved).unwrap().quantization, choice);
            assert_eq!(TranscriptionOptions::from(&settings).quantization, choice);
        }
    }
    #[test]
    fn live_options_default_on_validate_and_preserve_saved_choices_and_prompts() {
        let initial = Settings::initial().unwrap();
        assert_eq!(
            initial.live_paste.unwrap().mode(),
            TranscriptionMode::Chunked
        );
        let mut legacy = serde_json::to_value(&initial).unwrap();
        legacy.as_object_mut().unwrap().remove("livePaste");
        legacy["customInitialPrompt"] = "Збережений prompt".into();
        let old = Settings::from_json(&legacy.to_string()).unwrap();
        assert!(old.live_paste.unwrap_or_default().enabled);
        assert_eq!(old.custom_initial_prompt, "Збережений prompt");
        legacy["livePaste"] = serde_json::json!({"enabled": false});
        let disabled = Settings::from_json(&legacy.to_string()).unwrap();
        assert!(!disabled.live_paste.unwrap().enabled);
        assert_eq!(disabled.custom_initial_prompt, "Збережений prompt");
        assert_eq!(
            Settings::from_json(&serde_json::to_string(&disabled).unwrap()).unwrap(),
            disabled
        );
        let mut settings = old.clone();
        settings.custom_initial_prompt = "Збережений prompt".into();
        settings.live_paste = Some(LivePasteSettings {
            enabled: true,
            pause_ms: 900,
            silence_dbfs: -48,
            ..Default::default()
        });
        settings.validate().unwrap();
        assert_eq!(
            Settings::from_json(&serde_json::to_string(&settings).unwrap()).unwrap(),
            settings
        );
        for invalid in [
            LivePasteSettings {
                pause_ms: 199,
                ..Default::default()
            },
            LivePasteSettings {
                pause_ms: 2001,
                ..Default::default()
            },
            LivePasteSettings {
                silence_dbfs: -71,
                ..Default::default()
            },
            LivePasteSettings {
                silence_dbfs: -14,
                ..Default::default()
            },
        ] {
            settings.live_paste = Some(invalid);
            assert!(settings.validate().is_err());
        }
    }
    #[test]
    fn model_validation_uses_explicit_catalog_instead_of_windows_catalog() {
        let mut settings = Settings::initial_for(SettingsPlatform::Macos).unwrap();
        settings.model = "exclusive-model".into();
        settings.custom_initial_prompt = "Збережений prompt".into();
        let mut model = crate::models::catalog_for(SettingsPlatform::Macos)
            .unwrap()
            .remove(0);
        model.name = settings.model.clone();
        assert!(settings.validate_with_models(&[model]).is_ok());
        assert!(settings.validate_with_models(&[]).is_err());
        assert!(settings.validate().is_err());
        assert_eq!(settings.custom_initial_prompt, "Збережений prompt");
        for platform in [SettingsPlatform::Windows, SettingsPlatform::Macos] {
            for model in crate::models::catalog_for(platform).unwrap() {
                let mut settings = Settings::initial_for(platform).unwrap();
                settings.model = model.name;
                assert!(settings.validate_for(platform).is_ok());
                let json = serde_json::to_string(&settings).unwrap();
                assert_eq!(Settings::from_json_for(&json, platform).unwrap(), settings);
            }
        }
    }
    #[test]
    fn platform_defaults_are_explicit_and_saved_values_are_not_reinterpreted() {
        let windows = Settings::initial().unwrap();
        assert_eq!(
            windows,
            Settings::initial_for(SettingsPlatform::Windows).unwrap()
        );
        assert_eq!(windows.hotkey, "ScrollLock");
        assert_eq!(windows.device, Device::CudaOnly);
        assert_eq!(windows.model, crate::models::TINYASR_ID);
        let mac = Settings::initial_for(SettingsPlatform::Macos).unwrap();
        assert_eq!(mac.hotkey, "RightAlt");
        assert_eq!(mac.device, Device::MetalOnly);
        assert_eq!(mac.model, "large-v2");
        assert_eq!(mac.paste_shortcut, PasteShortcut::CmdV);
        assert_eq!(
            Settings::from_json_for("{}", SettingsPlatform::Macos).unwrap(),
            mac
        );
        let saved_whisper = Settings::from_json(r#"{"model":"large-v2"}"#).unwrap();
        assert_eq!(saved_whisper.model, "large-v2");
        let text = serde_json::to_string(&windows).unwrap();
        assert_eq!(
            Settings::from_json_for(&text, SettingsPlatform::Macos).unwrap(),
            windows
        );
        let text = serde_json::to_string(&saved_whisper).unwrap();
        let imported = Settings::from_json_for(&text, SettingsPlatform::Macos).unwrap();
        assert_eq!(imported, saved_whisper);
        assert!(imported.validate_for(SettingsPlatform::Macos).is_err());
        assert!(mac.validate_for(SettingsPlatform::Windows).is_err());
        let prompt = "My vocabulary\r\nЗбережений словник";
        let text = serde_json::json!({"customInitialPrompt": prompt, "beamSize": 7}).to_string();
        let saved = Settings::from_json_for(&text, SettingsPlatform::Macos).unwrap();
        assert_eq!(saved.custom_initial_prompt, prompt);
        assert_eq!(saved.beam_size, 7);
        assert_eq!(
            Settings::from_json_for(
                &serde_json::to_string(&saved).unwrap(),
                SettingsPlatform::Macos
            )
            .unwrap(),
            saved
        );
    }

    #[test]
    fn macos_presets_are_single_keys_and_reject_windows_policy() {
        let mut mac = Settings::initial_for(SettingsPlatform::Macos).unwrap();
        assert_eq!(SettingsPlatform::Macos.hotkeys().len(), 4);
        for (_, key) in SettingsPlatform::Macos.hotkeys() {
            mac.hotkey = (*key).into();
            assert_eq!(Hotkey::parse(key).unwrap().modifiers, 0);
            assert!(mac.validate_for(SettingsPlatform::Macos).is_ok());
        }
        for key in ["ScrollLock", "Numpad0", "Ctrl+Alt+Space"] {
            mac.hotkey = key.into();
            assert!(mac.validate_for(SettingsPlatform::Macos).is_err());
        }
        let migrated = Settings::from_json_for(
            r#"{"hotkey":"RightCtrl","customInitialPrompt":"keep this","waveformAmplification":30}"#,
            SettingsPlatform::Macos,
        ).unwrap();
        assert_eq!(migrated.hotkey, "RightAlt");
        assert_eq!(migrated.custom_initial_prompt, "keep this");
        assert_eq!(migrated.waveform_amplification, Some(30));
    }
    #[test]
    fn frozen_defaults_round_trip_without_changes() {
        let defaults = Settings::initial().unwrap();
        let actual = serde_json::to_value(&defaults).unwrap();
        let mut expected: serde_json::Value = serde_json::from_str(INITIAL_SETTINGS).unwrap();
        assert!(expected.get("customInitialPrompt").is_none());
        expected["customInitialPrompt"] = serde_json::json!("");
        assert_eq!(
            actual.as_object().unwrap().len(),
            expected.as_object().unwrap().len()
        );
        for (key, value) in expected.as_object().unwrap() {
            if value.is_number() {
                // JSON 638 and 638.0 represent the same DIP width.
                assert_eq!(actual[key].as_f64(), value.as_f64(), "{key}");
            } else {
                assert_eq!(&actual[key], value, "{key}");
            }
        }
        assert_eq!(
            defaults,
            Settings::from_json(&serde_json::to_string(&defaults).unwrap()).unwrap()
        );
    }
    #[test]
    fn public_defaults_have_no_prompt_and_saved_prompts_round_trip_verbatim() {
        assert!(
            Settings::initial()
                .unwrap()
                .custom_initial_prompt
                .is_empty()
        );
        let prompt = "Example vocabulary\r\nПриклад словника";
        let saved =
            Settings::from_json(&serde_json::json!({"customInitialPrompt": prompt}).to_string())
                .unwrap();
        assert_eq!(saved.custom_initial_prompt, prompt);
        assert_eq!(
            TranscriptionOptions::from(&saved).custom_initial_prompt,
            prompt
        );
        assert_eq!(
            Settings::from_json(&serde_json::to_string(&saved).unwrap()).unwrap(),
            saved
        );
    }

    #[test]
    fn partial_settings_preserve_defaults_and_invalid_values_fail() {
        assert_eq!(
            Settings::from_json("{}").unwrap(),
            Settings::initial().unwrap()
        );
        assert!(Settings::from_json(r#"{"beamSize":0}"#).is_err());
        assert!(Settings::from_json(r#"{"enableVad":"false"}"#).is_err());
        assert!(Settings::from_json("[]").is_err());
    }
    #[test]
    fn parses_hotkey_choices() {
        for (_, key) in HOTKEY_CHOICES {
            assert!(Hotkey::parse(key).is_ok(), "{key}");
        }
        assert_eq!(Hotkey::parse("Numpad0").unwrap().key, 0x60);
        assert_eq!(Hotkey::parse("Right Alt").unwrap().key, 0xa5);
        assert_eq!(Hotkey::parse("Right Ctrl").unwrap().key, 0xa3);
        for key in ["ScrollLock", "F8", "F9", "F10", "Ctrl+Alt+Space"] {
            assert!(Hotkey::parse(key).is_ok());
        }
        assert_eq!(
            Hotkey::parse("Ctrl+Alt+Space").unwrap(),
            Hotkey {
                modifiers: 3,
                key: 32
            }
        );
        assert!(Hotkey::parse("Ctrl+Ctrl+F8").is_err());
    }
    #[test]
    fn preferred_overlay_color_is_the_default_without_overwriting_saved_colors() {
        assert_eq!(Settings::initial().unwrap().indicator_color, "#E9563D");
        assert_eq!(
            Settings::from_json("{}").unwrap().indicator_color,
            "#E9563D"
        );
        assert_eq!(
            Settings::from_json(r##"{"indicatorColor":"#123456"}"##)
                .unwrap()
                .indicator_color,
            "#123456"
        );
    }
    #[test]
    fn startup_is_opt_in_and_round_trips_without_changing_old_defaults() {
        assert!(!Settings::initial().unwrap().start_at_login);
        let enabled = Settings::from_json(r#"{"startAtLogin":true}"#).unwrap();
        assert!(enabled.start_at_login);
        assert_eq!(
            Settings::from_json(&serde_json::to_string(&enabled).unwrap()).unwrap(),
            enabled
        );
    }

    #[test]
    fn macos_material_policy_preserves_saved_values_and_waveform() {
        let saved = Settings::from_json_for(
            r#"{"overlayAcrylic":false,"overlayTransparency":17,"waveformAmplification":7}"#,
            SettingsPlatform::Macos,
        )
        .unwrap();
        let appearance = saved.overlay_appearance_for(SettingsPlatform::Macos);
        assert!(appearance.acrylic);
        assert_eq!(appearance.transparency, 100);
        assert_eq!(appearance.waveform_amplification, 7);
        assert_eq!(saved.overlay_acrylic, Some(false));
        assert_eq!(saved.overlay_transparency, Some(17));
        let initial = Settings::initial_for(SettingsPlatform::Macos).unwrap();
        assert_eq!(
            initial
                .overlay_appearance_for(SettingsPlatform::Macos)
                .transparency,
            100
        );
        assert!(
            initial
                .overlay_appearance_for(SettingsPlatform::Macos)
                .acrylic
        );
    }

    #[test]
    fn overlay_appearance_defaults_and_common_transparency_round_trip() {
        let old = Settings::from_json("{}").unwrap();
        assert_eq!(old.overlay_appearance(), OverlayAppearance::default());
        assert!(old.overlay_appearance().acrylic);
        assert_eq!(old.overlay_appearance().transparency, 40);
        for acrylic in [false, true] {
            for transparency in [0, 40, 57, 100] {
                let text = format!(
                    r#"{{"overlayAcrylic":{acrylic},"overlayTransparency":{transparency}}}"#
                );
                let saved = Settings::from_json(&text).unwrap();
                let appearance = saved.overlay_appearance();
                assert_eq!(
                    appearance,
                    OverlayAppearance {
                        acrylic,
                        transparency,
                        ..OverlayAppearance::default()
                    }
                );
                assert_eq!(
                    appearance.background_alpha(),
                    match transparency {
                        0 => 255,
                        100 => 0,
                        40 => 153,
                        _ => 110,
                    }
                );
                assert_eq!(
                    Settings::from_json(&serde_json::to_string(&saved).unwrap()).unwrap(),
                    saved
                );
                assert_eq!(
                    TranscriptionOptions::from(&saved),
                    TranscriptionOptions::from(&old)
                );
            }
        }
        for invalid in [
            r#"{"overlayTransparency":101}"#,
            r#"{"overlayTransparency":-1}"#,
            r#"{"overlayTransparency":0.5}"#,
            r#"{"overlayAcrylic":"true"}"#,
        ] {
            assert!(Settings::from_json(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn waveform_amplification_defaults_validates_and_preserves_saved_settings() {
        let old = Settings::from_json("{}").unwrap();
        assert_eq!(old.overlay_appearance().waveform_amplification, 10);
        for platform in [SettingsPlatform::Windows, SettingsPlatform::Macos] {
            assert_eq!(
                Settings::initial_for(platform)
                    .unwrap()
                    .overlay_appearance()
                    .waveform_amplification,
                10
            );
        }
        for gain in [1, 10, 20, 30, 50] {
            let saved = Settings::from_json(&format!(
                r#"{{"waveformAmplification":{gain},"overlayTransparency":57}}"#
            ))
            .unwrap();
            assert_eq!(saved.overlay_appearance().waveform_amplification, gain);
            assert_eq!(saved.overlay_appearance().transparency, 57);
            assert_eq!(
                Settings::from_json(&serde_json::to_string(&saved).unwrap()).unwrap(),
                saved
            );
            assert_eq!(
                TranscriptionOptions::from(&saved),
                TranscriptionOptions::from(&old)
            );
        }
        for invalid in ["0", "51", "-1", "1.5", "\"20\""] {
            assert!(
                Settings::from_json(&format!(r#"{{"waveformAmplification":{invalid}}}"#)).is_err()
            );
        }
    }
}
