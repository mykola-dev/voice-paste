//! GPUI owns the complete Settings layout, input state, scroll viewport and frame.
//! This adapter submits drafts; it never saves files or changes the worker itself.
use gpui_kit::component::{
    ActiveTheme, Colorize, Disableable, IndexPath, Selectable, TitleBar,
    button::{Button, ButtonGroup, ButtonVariants},
    checkbox::Checkbox,
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    scroll::{Scrollbar, ScrollbarMode},
    select::{SearchableVec, Select, SelectState},
    slider::{Slider, SliderState},
};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, Entity, FontWeight, Pixels, ScrollHandle,
    Subscription, TestSupportExt, Window, WindowBounds, WindowOptions, div, point, prelude::*, px,
    size,
};
use std::{cell::Cell, rc::Rc};
#[cfg(all(test, target_os = "windows"))]
use voicepaste_core::settings::HOTKEY_CHOICES;
use voicepaste_core::settings::{
    Device, Hotkey, Language, Quantization, Settings, SettingsPlatform, TranscriptionMode,
};
use voicepaste_core::statistics::{Filter as StatisticsFilter, Summary as StatisticsSummary};

type Choice = Entity<SelectState<SearchableVec<String>>>;

mod profile;
use profile::CURRENT as PROFILE;
const PLATFORM: SettingsPlatform = PROFILE.platform;

pub(super) fn overlay_appearance(
    settings: &Settings,
) -> voicepaste_core::settings::OverlayAppearance {
    settings.overlay_appearance_for(PLATFORM)
}
pub struct SettingsWindow {
    handle: AnyWindowHandle,
    view: Entity<SettingsView>,
    closed: Rc<Cell<bool>>,
    pub id: u64,
}

// The Windows dictation session uses the full status/query surface. macOS
// currently connects persistence/menu lifecycle; backend queries follow later.
#[cfg_attr(target_os = "macos", allow(dead_code))]
impl SettingsWindow {
    pub fn open(base: Settings, id: u64, log_path: &str, cx: &mut App) -> Result<Self, String> {
        base.validate_for(PLATFORM)?;
        let closed = Rc::new(Cell::new(false));
        let close = closed.clone();
        let bounds = initial_bounds(&base, cx);
        let models = voicepaste_core::models::catalog_for(PLATFORM)?
            .into_iter()
            .map(|m| voicepaste_core::models::display_name(&m.name))
            .collect();
        let (handle, view) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui_kit::TitlebarOptions {
                    title: Some("VoicePaste Settings".into()),
                    ..TitleBar::title_bar_options()
                }),
                window_min_size: Some(size(px(480.), px(420.))),
                // Present placement without the backend's synthetic-Alt activation.
                // platform shows/foregrounds this HWND after releasing the App borrow.
                focus: false,
                ..TitleBar::window_options()
            },
            cx,
            |window, cx| {
                window.on_window_should_close(cx, move |_, _| {
                    close.set(true);
                    true
                });
                cx.new(|cx| {
                    SettingsView::new(
                        base,
                        models,
                        log_path.to_owned(),
                        closed.clone(),
                        window,
                        cx,
                    )
                })
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            handle,
            view,
            closed,
            id,
        })
    }
    pub fn is_closed(&self) -> bool {
        self.closed.get()
    }
    pub fn handle(&self) -> AnyWindowHandle {
        self.handle
    }
    pub fn take_save(&self, cx: &mut App) -> Option<Settings> {
        self.view.update(cx, |view, _| view.request.take())
    }
    pub fn saved(&self, result: &Result<Settings, String>, cx: &mut App) {
        if self.is_closed() {
            return;
        }
        let close_after_save = self.view.update(cx, |view, cx| {
            view.busy = false;
            view.error = result.as_ref().err().cloned().unwrap_or_default();
            cx.notify();
            view.close_after_save
        });
        if result.is_ok() && close_after_save {
            self.close(cx);
        }
    }
    pub fn close(&self, cx: &mut App) {
        if !self.closed.replace(true) {
            let _ = self
                .handle
                .update(cx, |_, window, _| window.remove_window());
        }
    }
    pub fn model_query(&self, cx: &App) -> Option<String> {
        self.view.read(cx).model_query.clone()
    }
    pub fn model_queried(&self, cx: &mut App) {
        self.view.update(cx, |view, _| view.model_query = None);
    }
    pub fn refresh_model_query(&self, cx: &mut App) {
        self.view.update(cx, |view, _| {
            view.model_query = Some(view.status_model.clone())
        });
    }
    pub fn availability(&self, model: &str, ready: bool, cx: &mut App) {
        self.view.update(cx, |view, cx| {
            if view.status_model == model {
                view.status = if ready {
                    "The model is ready"
                } else {
                    "The model needs to be downloaded"
                }
                .into();
                cx.notify();
            }
        });
    }
    pub fn memory(&self, message: &str, cx: &mut App) {
        self.view.update(cx, |view, cx| {
            if view.memory != message {
                view.memory = message.into();
                cx.notify();
            }
        });
    }
    pub fn statistics_query(&self, refresh: bool, cx: &App) -> Option<StatisticsFilter> {
        let view = self.view.read(cx);
        if view.statistics_reset_pending {
            return None;
        }
        let filter = view.statistics_filter(cx)?;
        (refresh || view.statistics_requested.as_ref() != Some(&filter)).then_some(filter)
    }
    pub fn statistics_queried(&self, filter: StatisticsFilter, cx: &mut App) {
        self.view
            .update(cx, |view, _| view.statistics_requested = Some(filter));
    }
    pub fn statistics(
        &self,
        filter: StatisticsFilter,
        result: Result<Vec<StatisticsSummary>, String>,
        cx: &mut App,
    ) {
        self.view.update(cx, |view, cx| {
            if !view.statistics_reset_pending
                && view.statistics_filter(cx).as_ref() == Some(&filter)
            {
                let next = Some((filter, result));
                if view.statistics_result != next {
                    view.statistics_result = next;
                    cx.notify();
                }
            }
        });
    }
    pub fn take_statistics_reset(&self, cx: &mut App) -> bool {
        self.view.update(cx, |view, _| {
            std::mem::take(&mut view.statistics_reset_requested)
        })
    }
    pub fn statistics_reset(&self, result: &Result<(), String>, cx: &mut App) {
        self.view.update(cx, |view, cx| {
            view.statistics_reset_pending = false;
            view.statistics_reset_requested = false;
            view.statistics_reset_error = result.as_ref().err().cloned().unwrap_or_default();
            if result.is_ok() {
                view.statistics_result = None;
                view.statistics_requested = None;
            }
            cx.notify();
        });
    }
}

fn initial_bounds(base: &Settings, cx: &App) -> Bounds<Pixels> {
    let desired = Bounds::new(
        point(
            px(base.settings_window_left as f32),
            px(base.settings_window_top as f32),
        ),
        size(
            px(base.settings_window_width as f32),
            px(base.settings_window_height as f32),
        ),
    );
    let displays = cx.displays();
    let display = displays
        .iter()
        .find(|d| d.visible_bounds().intersects(&desired))
        .cloned()
        .or_else(|| cx.primary_display());
    let Some(display) = display else {
        return desired;
    };
    let work = display.visible_bounds();
    let width = desired.size.width.min(work.size.width);
    let height = desired.size.height.min(work.size.height);
    Bounds::new(
        point(
            desired
                .origin
                .x
                .max(work.origin.x)
                .min(work.right() - width),
            desired
                .origin
                .y
                .max(work.origin.y)
                .min(work.bottom() - height),
        ),
        size(width, height),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsPage {
    Keys,
    Transcription,
    Appearance,
    System,
}

impl SettingsPage {
    const ALL: [Self; 4] = [
        Self::Keys,
        Self::Transcription,
        Self::Appearance,
        Self::System,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Keys => "Hotkeys",
            Self::Transcription => "Transcription",
            Self::Appearance => "Appearance",
            Self::System => "System",
        }
    }
}

struct SettingsView {
    draft: Settings,
    hotkey: Choice,
    paste: Choice,
    model: Choice,
    device: Choice,
    language: Choice,
    beam: Entity<SliderState>,
    transparency: Entity<SliderState>,
    amplification: Entity<SliderState>,
    live_pause: Entity<SliderState>,
    silence_threshold: Entity<SliderState>,
    prompt: Entity<TextareaState>,
    color: Entity<InputState>,
    picker: Entity<ColorPickerState>,
    page: SettingsPage,
    page_scrolls: [ScrollHandle; 4],
    prompt_height: Pixels,
    status: String,
    status_model: String,
    model_query: Option<String>,
    memory: String,
    statistics_requested: Option<StatisticsFilter>,
    statistics_reset_requested: bool,
    statistics_reset_pending: bool,
    statistics_reset_error: String,
    statistics_result: Option<(StatisticsFilter, Result<Vec<StatisticsSummary>, String>)>,
    error: String,
    log_path: String,
    request: Option<Settings>,
    busy: bool,
    close_after_save: bool,
    closed: Rc<Cell<bool>>,
    _subscriptions: Vec<Subscription>,
}

fn choice(values: Vec<String>, selected: usize, window: &mut Window, cx: &mut App) -> Choice {
    cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(values),
            Some(IndexPath::new(selected)),
            window,
            cx,
        )
        .searchable(false)
    })
}
fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).into()).collect()
}

impl SettingsView {
    fn new(
        draft: Settings,
        models: Vec<String>,
        log_path: String,
        closed: Rc<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut hotkeys: Vec<String> = PLATFORM
            .hotkeys()
            .iter()
            .map(|(label, _)| (*label).into())
            .collect();
        let selected = PLATFORM
            .hotkeys()
            .iter()
            .position(|(_, value)| Hotkey::parse(value).ok() == Hotkey::parse(&draft.hotkey).ok())
            .unwrap_or_else(|| {
                // Preserve previously accepted custom config values until the user
                // explicitly selects one of the six standard choices.
                hotkeys.push(draft.hotkey.clone());
                hotkeys.len() - 1
            });
        let hotkey = choice(hotkeys, selected, window, cx);
        let paste = choice(
            PLATFORM
                .paste_shortcuts()
                .iter()
                .map(|(label, _)| (*label).into())
                .collect(),
            PLATFORM
                .paste_shortcuts()
                .iter()
                .position(|(_, value)| *value == draft.paste_shortcut)
                .unwrap_or(0),
            window,
            cx,
        );
        let model_index = models
            .iter()
            .position(|m| *m == voicepaste_core::models::display_name(&draft.model))
            .unwrap_or(0);
        let model = choice(models, model_index, window, cx);
        let device = choice(
            PLATFORM
                .devices()
                .iter()
                .map(|(label, _)| (*label).into())
                .collect(),
            PLATFORM
                .devices()
                .iter()
                .position(|(_, value)| *value == draft.device)
                .unwrap_or(0),
            window,
            cx,
        );
        let language = choice(
            strings(&["Auto", "English", "Ukrainian", "English + Ukrainian"]),
            match draft.language_mode {
                Language::Auto => 0,
                Language::En => 1,
                Language::Ua => 2,
                Language::Bilingual => 3,
            },
            window,
            cx,
        );
        let beam = cx.new(|_| {
            SliderState::new()
                .min(1.)
                .max(10.)
                .step(1.)
                .default_value(draft.beam_size as f32)
        });
        let transparency = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(draft.overlay_appearance().transparency as f32)
        });
        let amplification = cx.new(|_| {
            SliderState::new()
                .min(1.)
                .max(50.)
                .step(1.)
                .default_value(draft.overlay_appearance().waveform_amplification as f32)
        });
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx).default_value(draft.custom_initial_prompt.clone())
        });
        let live = draft.live_paste.unwrap_or_default();
        let live_pause = cx.new(|_| {
            SliderState::new()
                .max(2000.)
                .min(200.)
                .step(100.)
                .default_value(live.pause_ms as f32)
        });
        let silence_threshold = cx.new(|_| {
            SliderState::new()
                .min(-70.)
                .max(-15.)
                .step(1.)
                .default_value(live.silence_dbfs as f32)
        });
        let color =
            cx.new(|cx| InputState::new(window, cx).default_value(draft.indicator_color.clone()));
        // The incoming settings were validated by storage. The text field remains
        // authoritative, so an invalid unfinished hex edit is never silently saved.
        let initial_color = gpui_kit::Hsla::parse_hex(&draft.indicator_color).unwrap_or_default();
        let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(initial_color));
        let subscription =
            cx.subscribe_in(&picker, window, |this: &mut Self, _, event, window, cx| {
                if let ColorPickerEvent::Change(Some(value)) = event {
                    let mut value = *value;
                    value.a = 1.; // Overlay contract is opaque #RRGGBB, not RGBA.
                    this.color
                        .update(cx, |input, cx| input.set_value(value.to_hex(), window, cx));
                    cx.notify();
                }
            });
        let mut subscriptions = vec![subscription];
        subscriptions.push(cx.subscribe_in(
            &color,
            window,
            |this: &mut Self, input, event, window, cx| {
                if let InputEvent::Change = event {
                    let value = input.read(cx).value();
                    if value.len() == 7
                        && let Ok(value) = gpui_kit::Hsla::parse_hex(&value)
                    {
                        this.picker
                            .update(cx, |picker, cx| picker.set_value(value, window, cx));
                    }
                }
            },
        ));
        for control in [&hotkey, &paste, &device, &language] {
            subscriptions.push(cx.observe(control, |_, _, cx| cx.notify()));
        }
        subscriptions.push(cx.observe(&model, |this, model, cx| {
            if let Some(selected) = model.read(cx).selected_value() {
                let id = voicepaste_core::models::id_from_display_for(selected, PLATFORM);
                if this.status_model != id {
                    this.status_model = id.clone();
                    this.model_query = Some(id);
                    this.status = "Checking model…".into();
                }
            }
            cx.notify();
        }));
        subscriptions.push(cx.observe(&beam, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe(&transparency, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe(&amplification, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe(&live_pause, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe(&silence_threshold, |_, _, cx| cx.notify()));
        let prompt_height = px(draft.initial_prompt_height.unwrap_or(140.) as f32);
        let status_model = draft.model.clone();
        Self {
            draft,
            hotkey,
            paste,
            model,
            device,
            language,
            beam,
            transparency,
            amplification,
            live_pause,
            silence_threshold,
            prompt,
            color,
            picker,
            page: SettingsPage::Keys,
            page_scrolls: std::array::from_fn(|_| ScrollHandle::new()),
            prompt_height,
            status: "Checking model…".into(),
            model_query: Some(status_model.clone()),
            status_model,
            memory: "RAM: measuring host and worker…".into(),
            statistics_requested: None,
            statistics_reset_requested: false,
            statistics_reset_pending: false,
            statistics_reset_error: String::new(),
            statistics_result: None,
            error: String::new(),
            log_path,
            request: None,
            busy: false,
            close_after_save: false,
            closed,
            _subscriptions: subscriptions,
        }
    }
    fn reset_statistics(&mut self, cx: &mut Context<Self>) {
        if self.statistics_reset_pending {
            return;
        }
        self.statistics_reset_requested = true;
        self.statistics_reset_pending = true;
        self.statistics_reset_error.clear();
        cx.notify();
    }

    fn save(&mut self, close_after_save: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let result = self.read(window, cx);
        match result {
            Ok(draft) => {
                self.request = Some(draft);
                self.busy = true;
                self.close_after_save = close_after_save;
                self.error.clear();
            }
            Err(error) => self.error = error,
        }
        cx.notify();
    }
    fn scroll(&self) -> &ScrollHandle {
        &self.page_scrolls[self.page as usize]
    }
    fn read(&self, window: &Window, cx: &App) -> Result<Settings, String> {
        let mut draft = self.draft.clone();
        if draft.initial_prompt_height.is_some() || self.prompt_height != px(140.) {
            draft.initial_prompt_height = Some(self.prompt_height.as_f32() as f64);
        }
        let index = |choice: &Choice| {
            choice
                .read(cx)
                .selected_index(cx)
                .map(|i| i.row)
                .ok_or("Select a value")
        };
        draft.hotkey = PLATFORM
            .hotkeys()
            .get(index(&self.hotkey)?)
            .map(|(_, value)| (*value).to_owned())
            .unwrap_or_else(|| self.draft.hotkey.clone());
        draft.paste_shortcut = PLATFORM
            .paste_shortcuts()
            .get(index(&self.paste)?)
            .ok_or("Select a paste shortcut")?
            .1;
        draft.model = voicepaste_core::models::id_from_display_for(
            self.model
                .read(cx)
                .selected_value()
                .ok_or("Select a model")?,
            PLATFORM,
        );
        draft.device = PLATFORM
            .devices()
            .get(index(&self.device)?)
            .ok_or("Select a device")?
            .1;
        draft.language_mode = match index(&self.language)? {
            0 => Language::Auto,
            1 => Language::En,
            2 => Language::Ua,
            _ => Language::Bilingual,
        };
        draft.beam_size = self.beam.read(cx).value().start() as u8;
        let mut live = draft.live_paste.unwrap_or_default();
        live.pause_ms = self.live_pause.read(cx).value().start() as u16;
        live.silence_dbfs = self.silence_threshold.read(cx).value().start() as i16;
        if draft.live_paste.is_some() || live != Default::default() {
            draft.live_paste = Some(live);
        }
        draft.custom_initial_prompt = self.prompt.read(cx).value().to_string();
        draft.indicator_color = self.color.read(cx).value().to_string();
        let amplification = self.amplification.read(cx).value().start().round() as u8;
        if draft.waveform_amplification.is_some()
            || amplification != draft.overlay_appearance().waveform_amplification
        {
            draft.waveform_amplification = Some(amplification);
        }
        let transparency = self.transparency.read(cx).value().start().round() as u8;
        if draft.overlay_transparency.is_some()
            || transparency != draft.overlay_appearance().transparency
        {
            draft.overlay_transparency = Some(transparency);
        }
        let bounds = window.window_bounds().get_bounds();
        draft.settings_window_width = bounds.size.width.as_f32().clamp(480., 1400.) as f64;
        draft.settings_window_height = bounds.size.height.as_f32().clamp(420., 1200.) as f64;
        draft.settings_window_left = bounds.origin.x.as_f32() as f64;
        draft.settings_window_top = bounds.origin.y.as_f32() as f64;
        draft.validate_for(PLATFORM)?;
        Ok(draft)
    }
    fn cancel(&self, window: &mut Window) {
        self.closed.set(true);
        window.remove_window();
    }
}

fn hint(value: impl Into<gpui_kit::SharedString>, cx: &App) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .text_color(cx.theme().muted_foreground)
        .child(value.into())
}

// Both System reports share typography, spacing and label/value alignment.
fn report_line(line: &str, cx: &App) -> impl IntoElement {
    match line.split_once(':') {
        Some((label, value)) => div()
            .flex()
            .flex_wrap()
            .justify_between()
            .gap(px(8.))
            .child(hint(label.to_owned(), cx))
            .child(value.trim().to_owned()),
        None => div().child(line.to_owned()),
    }
}
fn settings_group(children: Vec<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .py(px(16.))
        .children(children)
}
fn system_section(children: Vec<AnyElement>, cx: &App) -> impl IntoElement {
    div()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(settings_group(children))
}
fn row(label: &'static str, control: impl IntoElement, narrow: bool) -> impl IntoElement {
    div()
        .flex()
        .gap(px(12.))
        .w_full()
        .when(narrow, |d| d.flex_col())
        .when(!narrow, |d| d.items_start())
        .child(
            div()
                .when(!narrow, |d| d.w(px(168.)).flex_shrink_0().pt(px(6.)))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(narrow, |d| d.w_full())
                .child(control),
        )
}

#[derive(Clone)]
struct PromptResize {
    origin: Rc<Cell<Pixels>>,
    height: Pixels,
}
impl Render for PromptResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn model_size_label(selected: &str) -> String {
    if selected == voicepaste_core::models::TINYASR_ID {
        return match voicepaste_core::models::find_for(selected, PLATFORM) {
            Ok(model) => format!(
                "Model size: {:.0} MiB",
                model.files.iter().map(|file| file.bytes).sum::<u64>() as f64 / 1048576.
            ),
            Err(_) => "Model size: unavailable".into(),
        };
    }
    if selected == voicepaste_core::models::PARAKEET_ID {
        return match voicepaste_core::models::find_for(selected, PLATFORM) {
            Ok(model) => format!(
                "Model size: {:.2} GiB",
                model
                    .files
                    .iter()
                    .filter(|file| file.path.starts_with("encoder-")
                        || file.path.starts_with("decoder_joint-"))
                    .map(|file| file.bytes)
                    .sum::<u64>() as f64
                    / 1073741824.
            ),
            Err(_) => "Model size: unavailable".into(),
        };
    }
    match voicepaste_core::models::find_for(selected, PLATFORM)
        .ok()
        .and_then(|model| {
            model
                .files
                .into_iter()
                .find(|file| PROFILE.weight_path.is_none_or(|path| file.path == path))
        }) {
        Some(file) => format!(
            "Model size: {:.2} GiB{}",
            file.bytes as f64 / 1073741824.,
            PROFILE.weight_description
        ),
        None => "Model size: unavailable".into(),
    }
}

impl SettingsView {
    fn statistics_filter(&self, cx: &App) -> Option<StatisticsFilter> {
        let model = voicepaste_core::models::id_from_display_for(
            self.model.read(cx).selected_value()?,
            PLATFORM,
        );
        let device = PLATFORM
            .devices()
            .get(self.device.read(cx).selected_index(cx)?.row)?
            .1;
        let language = match self.language.read(cx).selected_index(cx)?.row {
            0 => Language::Auto,
            1 => Language::En,
            2 => Language::Ua,
            _ => Language::Bilingual,
        };
        Some(StatisticsFilter {
            revision: voicepaste_core::models::find_for(&model, PLATFORM)
                .ok()?
                .revision,
            device: voicepaste_core::models::effective_device(&model, device),
            model,
            language,
            beam_size: self.beam.read(cx).value().start() as u8,
            vad: self.draft.enable_vad,
        })
    }

    fn statistics_report(&self, cx: &App) -> String {
        let Some(filter) = self.statistics_filter(cx) else {
            return "Select a transcription configuration.".into();
        };
        let language = match filter.language {
            Language::Auto => "Auto",
            Language::En => "English",
            Language::Ua => "Ukrainian",
            Language::Bilingual => "English + Ukrainian",
        };
        let device = match filter.device {
            Device::Cpu => "CPU",
            Device::CudaOnly => "CUDA",
            Device::CudaAuto => "Auto (CPU / CUDA)",
            Device::MetalOnly => "Metal",
        };
        let mut report = format!(
            "{} · Beam {} · VAD {} · {} · {}",
            voicepaste_core::models::display_name(&filter.model),
            filter.beam_size,
            if filter.vad { "On" } else { "Off" },
            language,
            device
        );
        if filter.model == voicepaste_core::models::PARAKEET_ID {
            report = format!(
                "Parakeet TDT v3 · Greedy · VAD {} · Auto language · {}",
                if filter.vad { "On" } else { "Off" },
                device
            );
        }
        if filter.model == voicepaste_core::models::TINYASR_ID {
            report = format!(
                "TinyASR · Beam {} · Built-in VAD · {} · CPU",
                filter.beam_size, language
            );
        }
        match &self.statistics_result {
            Some((received, result)) if received == &filter => match result {
                Ok(rows) if rows.is_empty() => {
                    report.push_str("\nNo statistics for this configuration yet.")
                }
                Ok(rows) => {
                    for row in rows {
                        report.push_str(&format!(
                            "\n{} Transcriptions: {}",
                            row.device.to_uppercase(),
                            row.count
                        ));
                        if !self.draft.keep_in_memory {
                            report.push_str(&format!(
                                "\nModel load measurements: {}\nAverage model loading: {}",
                                row.model_load_count,
                                phase_time(row.average_model_loading_ms)
                            ));
                        }
                        report.push_str(&format!(
                            "\nAverage VAD: {}\nAverage audio preparation: {}",
                            if filter.vad {
                                phase_time(row.average_vad_ms)
                            } else {
                                "Off".into()
                            },
                            phase_time(row.average_preparation_ms)
                        ));
                        if row.count > 0 {
                            report.push_str(&format!("\nAverage transcription: {:.0} ms\nAverage phrase: {:.0} words\nAverage input audio: {:.0} s\nProcessing per audio second: {:.1} ms/s",
                                row.average_ms, row.average_words, row.average_audio_seconds, row.ms_per_audio_second));
                        }
                    }
                }
                Err(error) => report.push_str(&format!("\nStatistics unavailable: {error}")),
            },
            _ => report.push_str("\nLoading statistics…"),
        }
        report
    }
}

fn phase_time(average_ms: Option<f64>) -> String {
    average_ms.map_or_else(
        || "No measurements yet".into(),
        |value| format!("{value:.0} ms"),
    )
}

impl SettingsView {
    fn quantization_row(
        &self,
        device: usize,
        fixed_precision: Option<&'static str>,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choice = self.draft.quantization;
        let cpu = PLATFORM
            .devices()
            .get(device)
            .is_some_and(|(_, value)| *value == Device::Cpu);
        let choices = [
            ("quantization-off", "Off", Quantization::Off),
            ("quantization-auto", "Auto", Quantization::Auto),
            ("quantization-always", "Always", Quantization::Always),
        ];
        let description = if let Some(description) = fixed_precision {
            description
        } else if cpu {
            "GPU only. CPU always uses INT8 weights."
        } else {
            match choice {
                Quantization::Off => {
                    "Full FP16 weights: loads faster, but can stall when a game fills GPU memory."
                }
                Quantization::Auto => {
                    "Checks free GPU memory each time the model loads: full weights if they fit, INT8 if not."
                }
                Quantization::Always => {
                    "INT8 weights: about half the GPU memory, slightly slower to load; wording may differ slightly."
                }
            }
        };
        row(
            "Quantization",
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    ButtonGroup::new("quantization")
                        .outline()
                        .children(choices.map(|(id, label, value)| {
                            Button::new(id)
                                .label(label)
                                .selected(choice == value)
                                .flex_1()
                        }))
                        .disabled(self.busy || fixed_precision.is_some() || cpu)
                        .w_full()
                        .on_click(cx.listener(move |this, selected: &Vec<usize>, _, cx| {
                            if let Some((_, _, value)) =
                                selected.first().and_then(|index| choices.get(*index))
                            {
                                this.draft.quantization = *value;
                                cx.notify();
                            }
                        })),
                )
                .child(hint(description, cx)),
            narrow,
        )
        .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model_size = model_size_label(&self.status_model);
        let selected_model = self
            .model
            .read(cx)
            .selected_value()
            .map(|label| voicepaste_core::models::id_from_display_for(label, PLATFORM));
        let parakeet = selected_model.as_deref() == Some(voicepaste_core::models::PARAKEET_ID);
        let tinyasr = selected_model.as_deref() == Some(voicepaste_core::models::TINYASR_ID);
        let fixed_precision = if parakeet {
            Some("Whisper on GPU only. Parakeet uses a fixed precision.")
        } else if tinyasr {
            Some("Whisper on GPU only. TinyASR uses fixed INT4 weights.")
        } else {
            None
        };
        let statistics_report = self.statistics_report(cx);
        let sidebar_width = if window.viewport_size().width < px(700.) {
            px(144.)
        } else {
            px(180.)
        };
        let narrow = window.viewport_size().width - sidebar_width < px(600.);
        let device = self
            .device
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        let language = self
            .language
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        let beam = self.beam.read(cx).value().start() as u8;
        let sections = match self.page {
            SettingsPage::Keys => vec![
                settings_group(
                    vec![
                        row(
                            "Toggle recording",
                            Select::new(&self.hotkey).w_full().disabled(self.busy),
                            narrow,
                        )
                        .into_any_element(),
                        row(
                            "Paste shortcut",
                            Select::new(&self.paste).w_full().disabled(self.busy),
                            narrow,
                        )
                        .into_any_element(),
                    ],
                )
                .into_any_element(),
            ],
            SettingsPage::Transcription => {
                vec![
                    settings_group({
                        let mut rows = vec![
                    row(
                        "Model",
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .id("model-dropdown")
                                    .test_support()
                                    .child(Select::new(&self.model).w_full().disabled(self.busy)),
                            )
                            .when(!self.status.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("model-status")
                                        .test_support()
                                        .child(hint(self.status.clone(), cx)),
                                )
                            }),
                        narrow,
                    )
                    .into_any_element(),
                    row(
                        "Device",
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(Select::new(&self.device).w_full().disabled(self.busy || tinyasr))
                            .child(hint(
                                if tinyasr { "TinyASR runs on CPU only; the saved device setting is retained." } else if parakeet { "Auto prefers GPU; falls back to CPU if unavailable." } else { match PLATFORM.devices().get(device).map(|(_, value)| value) {
                                    Some(Device::CudaAuto) => "Prefer CUDA; report CPU INT8 fallback.",
                                    Some(Device::CudaOnly) => "Requires NVIDIA CUDA; no CPU fallback.",
                                    Some(Device::MetalOnly) => "Requires Apple Metal; CPU fallback is forbidden.",
                                    _ => PROFILE.cpu_hint,
                                } },
                                cx,
                            )),
                        narrow,
                    )
                    .into_any_element(),
                    row(
                        "Language mode",
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(Select::new(&self.language).w_full().disabled(self.busy || parakeet))
                            .child(hint(
                                if tinyasr { match language {
                                    0 => "Detect English, Ukrainian or Russian once per recording or phrase.",
                                    1 => "Force English transcription.",
                                    2 => "Force Ukrainian transcription.",
                                    _ => "Detect English or Ukrainian once per recording or phrase.",
                                } } else if parakeet { "Parakeet detects language automatically; the saved Whisper language setting is retained." } else { match language {
                                    0 => "Detect the spoken language automatically.",
                                    1 => "Force English transcription.",
                                    2 => "Force Ukrainian spelling and token suppression.",
                                    _ => "Detect English/Ukrainian; retry Russian as Ukrainian.",
                                } },
                                cx,
                            )),
                        narrow,
                    )
                    .into_any_element(),
                    row(
                        "Beam size",
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        Slider::new(&self.beam)
                                            .accessibility_label("Beam size")
                                            .disabled(self.busy || parakeet)
                                            .flex_1(),
                                    )
                                    .child(beam.to_string()),
                            )
                            .child(hint("1: fastest; higher: more search", cx)),
                        narrow,
                    )
                    .into_any_element(),
                    Checkbox::new("vad")
                        .label(if tinyasr { "Enable VAD (always built into TinyASR)" } else { "Enable VAD (silence trim)" })
                        .checked(self.draft.enable_vad)
                        .disabled(self.busy || tinyasr)
                        .on_change(cx.listener(|this, value, _, cx| {
                            this.draft.enable_vad = *value;
                            cx.notify();
                        }))
                        .into_any_element(),
                ];
                        if PROFILE.show_quantization {
                            rows.insert(2, self.quantization_row(device, fixed_precision, narrow, cx));
                        }
                        rows
                    })
                    .into_any_element(),
                    div()
                        .border_y_1()
                        .border_color(cx.theme().border)
                        .child(settings_group({
                            let mode = self.draft.live_paste.unwrap_or_default().mode();
                            let mut children = vec![
                                div().child("Transcription mode").into_any_element(),
                                ButtonGroup::new("transcription-mode")
                                    .outline()
                                    .children([
                                        Button::new("mode-after-stop").label("After Stop").selected(mode == TranscriptionMode::AfterStop).flex_1(),
                                        Button::new("mode-chunked").label("Chunked").accessibility_label("Transcribe chunks and paste once after Stop").selected(mode == TranscriptionMode::Chunked).flex_1(),
                                        Button::new("mode-live").label("Live paste").selected(mode == TranscriptionMode::Live).flex_1(),
                                    ])
                                    .disabled(self.busy)
                                    .w_full()
                                    .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                                        let mode = match selected.first() {
                                            Some(0) => TranscriptionMode::AfterStop,
                                            Some(1) => TranscriptionMode::Chunked,
                                            Some(2) => TranscriptionMode::Live,
                                            _ => return,
                                        };
                                        this.draft.live_paste.get_or_insert_default().set_mode(mode);
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                hint(match mode {
                                    TranscriptionMode::AfterStop => "Record first, then transcribe the full recording and paste once after Stop.",
                                    TranscriptionMode::Chunked => "Transcribe chunks while recording, join all finalized text, then paste once after Stop. Clipboard stays unchanged until then.",
                                    TranscriptionMode::Live => "Paste finalized blocks while recording. Return to the original window to insert pending text. Editors can silently reject paste; delivery cannot be guaranteed.",
                                }, cx)
                                    .into_any_element(),
                            ];
                            // Both segmented modes share capture/finalization settings.
                            if mode != TranscriptionMode::AfterStop {
                                children.push(row("Phrase pause", div().flex().flex_col().gap_2()
                                    .child(Slider::new(&self.live_pause).accessibility_label("Phrase pause in milliseconds")
                                        .disabled(self.busy).w_full())
                                    .child(hint(format!("{:.0} ms", self.live_pause.read(cx).value().start()), cx)), narrow).into_any_element());
                                children.push(row("Silence threshold", div().flex().flex_col().gap_2()
                                    .child(Slider::new(&self.silence_threshold).accessibility_label("Silence threshold in dBFS")
                                        .disabled(self.busy).w_full())
                                    .child(hint(format!("{:.0} dBFS · Lower for quiet speech; higher for noise.", self.silence_threshold.read(cx).value().start()), cx)), narrow).into_any_element());
                            }
                            children
                        }))
                        .into_any_element(),
                    settings_group(
                        vec![
                            div().child("Custom initial prompt").into_any_element(),
                            hint(
                                if tinyasr {
                                    "Words and names TinyASR should prefer, separated by commas or lines. Needs a beam size of 2 or more."
                                } else {
                                    "Appended to the initial prompt to guide vocabulary or formatting."
                                },
                                cx,
                            )
                            .into_any_element(),
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .child(
                                    Textarea::new(&self.prompt)
                                        .aria_label("Custom initial prompt")
                                        .disabled(self.busy || parakeet)
                                        .h(self.prompt_height)
                                        .w_full(),
                                )
                                .child(
                                    div()
                                        .id("prompt-resize")
                                        .test_support()
                                        .h(px(12.))
                                        .w_full()
                                        .cursor_row_resize()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(div().h(px(2.)).w(px(32.)).bg(cx.theme().border))
                                        .on_drag(
                                            PromptResize {
                                                origin: Rc::new(Cell::new(px(0.))),
                                                height: self.prompt_height,
                                            },
                                            |drag, _, window, cx| {
                                                // GPUI's drag value is the original payload;
                                                // the constructor's point is element-relative.
                                                // Share the actual window-coordinate anchor,
                                                // not a modified value of the drag preview.
                                                drag.origin.set(window.mouse_position().y);
                                                cx.new(|_| drag.clone())
                                            },
                                        )
                                        .on_drag_move::<PromptResize>(cx.listener(
                                            |this,
                                             event: &gpui_kit::DragMoveEvent<PromptResize>,
                                             _,
                                             cx| {
                                                let drag = event.drag(cx);
                                                this.prompt_height = (drag.height
                                                    + event.event.position.y
                                                    - drag.origin.get())
                                                .clamp(px(80.), px(600.));
                                                cx.notify();
                                            },
                                        )),
                                )
                                .into_any_element(),
                        ],
                    )
                    .into_any_element(),
                ]
            }
            SettingsPage::Appearance => vec![
                settings_group(
                    vec![
                        gpui_kit::div().when(PROFILE.show_material_controls, |container| container.child(div().id("overlay-acrylic").test_support().child(
                            Checkbox::new("acrylic")
                                .label("Acrylic")
                                .checked(self.draft.overlay_appearance().acrylic)
                                .disabled(self.busy)
                                .on_change(cx.listener(|this, value, _, cx| {
                                    this.draft.overlay_acrylic = Some(*value);
                                    cx.notify();
                                })),
                        )).child(hint("Frosted background where supported; otherwise uses translucency.", cx)).child(row(
                            "Background transparency",
                            div().id("overlay-transparency").test_support().flex().flex_col().gap_2()
                                .child(div().flex().items_center().gap_3()
                                    .child(Slider::new(&self.transparency)
                                        .accessibility_label("Background transparency")
                                        .disabled(self.busy).flex_1())
                                    .child(format!("{}%", self.transparency.read(cx).value().start().round() as u8)))
                                .child(hint("0%: opaque tint · 100%: no background. Acrylic keeps blur between the endpoints. Applies to both modes; timer and waveform stay sharp.", cx)),
                            narrow,
                        ))).into_any_element(),
                        row(
                            "Waveform amplification",
                            div().id("waveform-amplification").test_support().flex().flex_col().gap_2()
                                .child(div().flex().items_center().gap_3()
                                    .child(Slider::new(&self.amplification)
                                        .accessibility_label("Waveform amplification")
                                        .disabled(self.busy).flex_1())
                                    .child(format!("×{}", self.amplification.read(cx).value().start().round() as u8)))
                                .child(hint("Visual amplification only; does not change recorded audio. Applies on the next overlay show.", cx)),
                            narrow,
                        ).into_any_element(),
                        row(
                            "Indicator color",
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Input::new(&self.color)
                                        .aria_label("Indicator color hex")
                                        .disabled(self.busy)
                                        .w(px(112.)),
                                )
                                .child(ColorPicker::new(&self.picker).label("Choose…"))
                                .child(
                                    Button::new("reset-color")
                                        .label("Reset")
                                        .disabled(self.busy)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            match Settings::initial() {
                                                Ok(initial) => {
                                                    this.color.update(cx, |input, cx| {
                                                        input.set_value(
                                                            initial.indicator_color.clone(),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                    if let Ok(color) = gpui_kit::Hsla::parse_hex(
                                                        &initial.indicator_color,
                                                    ) {
                                                        this.picker.update(cx, |picker, cx| {
                                                            picker.set_value(color, window, cx)
                                                        });
                                                    }
                                                }
                                                Err(error) => this.error = error,
                                            }
                                            cx.notify();
                                        })),
                                ),
                            narrow,
                        )
                        .into_any_element(),
                    ],
                )
                .into_any_element(),
            ],
            SettingsPage::System => vec![
                system_section(
                    vec![
                        Checkbox::new("start-at-login")
                            .label("Start VoicePaste when I sign in")
                            .checked(self.draft.start_at_login)
                            .disabled(self.busy)
                            .on_change(cx.listener(|this, value, _, cx| {
                                this.draft.start_at_login = *value;
                                cx.notify();
                            }))
                            .into_any_element(),
                        hint(PROFILE.startup_hint, cx)
                            .into_any_element(),
                    ],
                    cx,
                )
                .into_any_element(),
                system_section(
                    vec![
                        Checkbox::new("resident")
                            .label("Keep in memory")
                            .checked(self.draft.keep_in_memory)
                            .disabled(self.busy)
                            .on_change(cx.listener(|this, value, _, cx| {
                                this.draft.keep_in_memory = *value;
                                cx.notify();
                            }))
                            .into_any_element(),
                        div()
                            .id("memory-report")
                            .test_support()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .children(self.memory.lines().chain(std::iter::once(model_size.as_str())).map(|line| report_line(line, cx)))
                            .into_any_element(),
                        hint(PROFILE.memory_hint, cx).into_any_element(),
                    ],
                    cx,
                ).into_any_element(),
                system_section(
                    vec![
                        Checkbox::new("logging")
                            .label("Enable debug logging")
                            .checked(self.draft.debug_logging)
                            .disabled(self.busy)
                            .on_change(cx.listener(|this, value, _, cx| {
                                this.draft.debug_logging = *value;
                                cx.notify();
                            }))
                            .into_any_element(),
                        hint(self.log_path.clone(), cx).into_any_element(),
                    ],
                    cx,
                )
                .into_any_element(),
                settings_group(vec![
                    div().font_weight(FontWeight::SEMIBOLD).child("Transcription statistics").into_any_element(),
                    div().id("transcription-statistics").test_support().flex().flex_col().gap(px(8.))
                        .children(statistics_report.lines().map(|line| report_line(line, cx)))
                        .into_any_element(),
                    div().flex().child(
                        Button::new("reset-statistics")
                            .label("Reset Stats")
                            .disabled(self.statistics_reset_pending)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_statistics(cx);
                            }))
                    ).into_any_element(),
                    div().when(!self.statistics_reset_error.is_empty(), |d| d
                        .text_color(cx.theme().danger)
                        .child(format!("Could not reset statistics: {}", self.statistics_reset_error)))
                        .into_any_element(),
                ]).into_any_element(),
            ],
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_size(px(14.))
            .child(
                TitleBar::new()
                    .bg(cx.theme().title_bar)
                    .child("VoicePaste Settings"),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("settings-navigation")
                            .test_support()
                            .w(sidebar_width)
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .px(px(8.))
                            .py(px(20.))
                            .bg(cx.theme().title_bar)
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .px(px(12.))
                                    .pb(px(12.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Settings"),
                            )
                            .children(SettingsPage::ALL.into_iter().map(|page| {
                                Button::new(("settings-page", page as usize))
                                    .ghost()
                                    .label(page.label())
                                    .accessibility_label(page.label())
                                    .selected(self.page == page)
                                    .w_full()
                                    .justify_start()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.page = page;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .id("settings-detail")
                            .test_support()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("settings-scroll")
                                    .test_support()
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(self.scroll())
                                    .child(
                                        div()
                                            .px(px(24.))
                                            .pt(px(20.))
                                            .pb(px(20.))
                                            .w_full()
                                            .max_w(px(768.))
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(px(20.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .pb(px(8.))
                                                    .child(self.page.label()),
                                            )
                                            .children(sections),
                                    ),
                            )
                            .child(Scrollbar::vertical(self.scroll()).mode(ScrollbarMode::Always)),
                    ),
            )
            .child(
                div()
                    .id("settings-footer")
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_shrink_0()
                    .p(px(12.))
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(!self.error.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(cx.theme().danger)
                                .child(self.error.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(12.))
                            .child(
                                Button::new("ok")
                                    .primary()
                                    .min_w(px(80.))
                                    .label("OK")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save(true, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("cancel")
                                    .min_w(px(80.))
                                    .label("Cancel")
                                    .on_click(
                                        cx.listener(|this, _, window, _| this.cancel(window)),
                                    ),
                            )
                            .child(
                                Button::new("apply")
                                    .min_w(px(80.))
                                    .label(if self.busy { "Saving…" } else { "Apply" })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save(false, window, cx)
                                    })),
                            ),
                    ),
            )
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests;
