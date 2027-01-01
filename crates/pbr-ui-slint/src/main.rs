#![windows_subsystem = "windows"]

//! Slint adapter. Everything UI-specific lives here; the app itself is in
//! `pbr-app` and `pbr-core`, so swapping Slint for another toolkit means
//! replacing this crate only.

slint::include_modules!();

mod i18n;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use pbr_app::{AppState, NormalPreview, render_crop_preview, render_normal_map};
use pbr_core::{
    ChannelSource, Extraction, MAX_RADIUS, MAX_SMOOTHING, NormalFormat, NormalMethod,
    SemanticRole,
};
use slint::{Color, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString};

const ROLE_LABELS: [&str; 10] = [
    "Базовый цвет",
    "Затенение (AO)",
    "Шероховатость",
    "Металлик",
    "Спекуляр",
    "Глянец",
    "Высота",
    "Нормали",
    "Прозрачность",
    "Эмиссия",
];

const EXTRACTS: [Extraction; 5] = [
    Extraction::R,
    Extraction::G,
    Extraction::B,
    Extraction::A,
    Extraction::Luminance,
];
const EXTRACT_LABELS: [&str; 5] = ["Красный", "Зелёный", "Синий", "Альфа", "Яркость"];

const KIND_LABELS: [&str; 4] = ["Пусто", "Константа 0.0", "Константа 1.0", "Текстура"];

const CHANNEL_LETTERS: [&str; 4] = ["R", "G", "B", "A"];
const CHANNEL_COLORS: [(u8, u8, u8); 4] = [
    (0xF2, 0xA6, 0x5A), // R — amber
    (0x6F, 0xCF, 0x97), // G — green
    (0x6A, 0xA7, 0xFF), // B — blue
    (0xC3, 0xCA, 0xD6), // A — light grey
];

const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "tga", "tif", "tiff", "bmp", "webp"];

fn role_label(role: SemanticRole) -> &'static str {
    SemanticRole::ALL
        .iter()
        .position(|r| *r == role)
        .map(|i| ROLE_LABELS[i])
        .unwrap_or("Не распознано")
}

fn role_from_index(index: i32) -> SemanticRole {
    SemanticRole::ALL
        .get(index.max(0) as usize)
        .copied()
        .unwrap_or(SemanticRole::Unknown)
}

fn role_to_combo(role: SemanticRole) -> i32 {
    SemanticRole::ALL
        .iter()
        .position(|r| *r == role)
        .map(|i| i as i32)
        .unwrap_or(0)
}

fn extraction_from_index(index: i32) -> Extraction {
    EXTRACTS
        .get(index.max(0) as usize)
        .copied()
        .unwrap_or(Extraction::Luminance)
}

fn extract_index(e: Extraction) -> i32 {
    EXTRACTS.iter().position(|x| *x == e).unwrap_or(4) as i32
}

fn combo_index(labels: &[&str], value: &str) -> Option<i32> {
    labels
        .iter()
        .position(|l| i18n::t(l) == value)
        .map(|i| i as i32)
}

fn settings_dir() -> PathBuf {
    match std::env::var("APPDATA") {
        Ok(dir) => PathBuf::from(dir).join("PBR Tools"),
        Err(_) => PathBuf::from(".pbr-tools-settings"),
    }
}

fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.as_str()))
}

fn paths_from_transfer(data: &slint::DataTransfer) -> Vec<PathBuf> {
    match data.file_paths() {
        Ok(iter) => iter
            .filter(|p| is_image_path(p))
            .map(|p| p.to_path_buf())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Build a 256px thumbnail from an image file (cached by path).
fn thumbnail(cache: &mut HashMap<PathBuf, Image>, path: &Path) -> Image {
    if let Some(img) = cache.get(path) {
        return img.clone();
    }
    let bytes = match pbr_core::load_rgba(path) {
        Ok(img) => {
            let thumb = image::DynamicImage::ImageRgba8(img)
                .thumbnail(256, 256)
                .to_rgba8();
            let (w, h) = thumb.dimensions();
            let buffer =
                SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(thumb.as_raw(), w, h);
            Image::from_rgba8(buffer)
        }
        Err(_) => Image::default(),
    };
    cache.insert(path.to_path_buf(), bytes.clone());
    bytes
}

/// Downscale an RGBA8 buffer to a fit-in `max`×`max` image for the viewer.
fn viewer_image(pixels: Vec<u8>, width: u32, height: u32) -> Image {
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, width, height);
    Image::from_rgba8(buf)
}

/// Diagonal split thumbnail: the upper-left triangle is the height map, the
/// lower-right one is the generated normal map, separated by a thin line.
fn split_thumbnail(
    a: &(u32, u32, Vec<u8>),
    b: &(u32, u32, Vec<u8>),
) -> Option<(u32, u32, Vec<u8>)> {
    let (aw, ah, ap) = a;
    let (bw, bh, bp) = b;
    let w = (*aw).min(*bw);
    let h = (*ah).min(*bh);
    if w == 0 || h == 0 {
        return None;
    }
    if ap.len() < (aw * ah * 4) as usize || bp.len() < (bw * bh * 4) as usize {
        return None;
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    let wf = (w - 1).max(1) as f32;
    let hf = (h - 1).max(1) as f32;
    for y in 0..h {
        for x in 0..w {
            let d = x as f32 / wf + y as f32 / hf;
            let o = ((y * w + x) * 4) as usize;
            if (d - 1.0).abs() < 0.035 {
                out[o..o + 4].copy_from_slice(&[255, 184, 115, 255]);
            } else if d < 1.0 {
                let ia = ((y * *aw + x) * 4) as usize;
                out[o..o + 4].copy_from_slice(&ap[ia..ia + 4]);
            } else {
                let ib = ((y * *bw + x) * 4) as usize;
                out[o..o + 4].copy_from_slice(&bp[ib..ib + 4]);
            }
        }
    }
    Some((w, h, out))
}

/// State of the image viewer overlay.
#[derive(Default)]
struct ViewerState {
    open: bool,
    title: String,
    modes: Vec<String>,
    active: usize,
    /// Files whose 1024px previews are requested for the viewer tabs.
    keys: Vec<PathBuf>,
    images: Vec<Option<Image>>,
    /// Text shown while the active tab has no image yet.
    empty_text: String,
    /// Bumped on every open; stale preview results are ignored.
    generation: u64,
}

enum NmEvent {
    /// A worker started processing the file at this index.
    Start(usize),
    /// A worker finished (or failed) the file at this index.
    Done(usize, Result<PathBuf, String>),
    AllDone,
}

#[derive(Default)]
struct ViewState {
    status: String,
    nm_status: String,
    nm_running: bool,
    nm_events: Option<std::sync::mpsc::Receiver<NmEvent>>,
    /// Visible index range (inclusive) of the thumbnail grid.
    nm_visible: VisibleRange,
    /// Per-file state: 0 queued, 1 processing, 2 done, 3 error.
    nm_states: Vec<u8>,
    nm_errors: Vec<String>,
    /// File shown in the preview box (processing one, else the last processed).
    nm_current: Option<usize>,
    nm_done: usize,
    nm_failed: usize,
    nm_last_result: Option<PathBuf>,
    /// Which preset index the preset-name field currently mirrors.
    nm_preset_name_shown: Cell<Option<usize>>,
    viewer: ViewerState,
}

#[derive(Clone, Copy, PartialEq)]
struct VisibleRange {
    first: usize,
    last: usize,
}

impl Default for VisibleRange {
    fn default() -> Self {
        // First two rows are prefetched before the grid reports its viewport.
        Self { first: 0, last: 23 }
    }
}

fn string_model(items: &[String]) -> ModelRc<SharedString> {
    ModelRc::from(
        items
            .iter()
            .map(|s| SharedString::from(s.as_str()))
            .collect::<Vec<_>>()
            .as_slice(),
    )
}

fn method_labels() -> Vec<String> {
    NormalMethod::ALL
        .iter()
        .map(|m| i18n::t(m.name()))
        .collect()
}

fn format_labels() -> Vec<String> {
    NormalFormat::ALL
        .iter()
        .map(|f| i18n::t(f.name()))
        .collect()
}

fn radius_labels() -> Vec<String> {
    (1..=MAX_RADIUS)
        .map(|r| format!("{r} ({}×{})", 2 * r + 1, 2 * r + 1))
        .collect()
}

fn smooth_labels() -> Vec<String> {
    let mut v = vec![i18n::t("Выкл")];
    v.extend((1..=MAX_SMOOTHING).map(|r| r.to_string()));
    v
}

fn request_thumb(
    path: &Path,
    requested: &RefCell<std::collections::HashSet<PathBuf>>,
    tx: &std::sync::mpsc::Sender<PathBuf>,
) {
    let mut req = requested.borrow_mut();
    if !req.contains(path) {
        req.insert(path.to_path_buf());
        let _ = tx.send(path.to_path_buf());
    }
}

/// Open a file with its associated editor/viewer (Windows shell).
fn open_in_editor(path: &str) {
    let path = path.trim();
    if path.is_empty() || !Path::new(path).exists() {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", path])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

/// Show a file in Explorer (selected) or open its folder if it is gone.
fn reveal_in_folder(path: &str) {
    let path = path.trim();
    if path.is_empty() {
        return;
    }
    let p = Path::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("explorer.exe");
        if p.exists() {
            cmd.arg(format!("/select,{}", p.display()));
        } else if let Some(dir) = p.parent() {
            if !dir.as_os_str().is_empty() && dir.exists() {
                cmd.arg(dir);
            } else {
                return;
            }
        } else {
            return;
        }
        let _ = cmd.creation_flags(0x0800_0000).spawn();
    }
    #[cfg(not(windows))]
    {
        let dir = p.parent().unwrap_or(p);
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = MainWindow::new()?;
    let state = Rc::new(RefCell::new(AppState::new()));
    let view = Rc::new(RefCell::new(ViewState::default()));
    let thumbs: Rc<RefCell<HashMap<PathBuf, Image>>> = Rc::new(RefCell::new(HashMap::new()));
    let settings = settings_dir();
    let settings_for_ui = settings.clone();
    let _ = state.borrow_mut().load_settings(&settings);
    i18n::set_lang(state.borrow().language.into());
    i18n::apply_window_texts(&ui, i18n::lang());

    // Decoding large height maps for grid thumbnails must not run on the UI
    // thread, otherwise the window freezes while scrolling a batch.
    let (thumb_req_tx, thumb_req_rx) = std::sync::mpsc::channel::<PathBuf>();
    let (thumb_res_tx, thumb_res_rx) =
        std::sync::mpsc::channel::<(PathBuf, Option<(u32, u32, Vec<u8>)>)>();
    std::thread::spawn(move || {
        while let Ok(path) = thumb_req_rx.recv() {
            let decoded = pbr_core::load_rgba(&path).ok().map(|img| {
                let thumb = image::DynamicImage::ImageRgba8(img)
                    .thumbnail(160, 160)
                    .to_rgba8();
                let (w, h) = thumb.dimensions();
                (w, h, thumb.into_raw())
            });
            if thumb_res_tx.send((path, decoded)).is_err() {
                break;
            }
        }
    });
    let nm_thumbs: Rc<RefCell<HashMap<PathBuf, Image>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let nm_requested: Rc<RefCell<std::collections::HashSet<PathBuf>>> =
        Rc::new(RefCell::new(Default::default()));
    // Decoded 160px thumbnails (raw pixels), used to compose diagonal splits.
    let nm_raw: Rc<RefCell<HashMap<PathBuf, (u32, u32, Vec<u8>)>>> =
        Rc::new(RefCell::new(HashMap::new()));
    // Composed split thumbnails keyed by the height-map path.
    let nm_split: Rc<RefCell<HashMap<PathBuf, Image>>> = Rc::new(RefCell::new(HashMap::new()));
    // Last list models pushed to the UI. Replacing a combo's model makes the
    // widget reset its `current-index`, so only push when the names change.
    let shown_presets: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let shown_nm_presets: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

    // Full-size (≤1024px) previews for the viewer overlay.
    let (pv_req_tx, pv_req_rx) = std::sync::mpsc::channel::<PathBuf>();
    let (pv_res_tx, pv_res_rx) =
        std::sync::mpsc::channel::<(PathBuf, Option<(u32, u32, Vec<u8>)>)>();
    std::thread::spawn(move || {
        while let Ok(path) = pv_req_rx.recv() {
            let decoded = pbr_core::load_rgba(&path).ok().and_then(|img| {
                let small = image::DynamicImage::ImageRgba8(img)
                    .thumbnail(1024, 1024)
                    .to_rgba8();
                let (w, h) = small.dimensions();
                (w * h > 0).then(|| (w, h, small.into_raw()))
            });
            if pv_res_tx.send((path, decoded)).is_err() {
                break;
            }
        }
    });

    // Crop previews (source / processed / normal) for the preview button.
    let (crop_res_tx, crop_res_rx) =
        std::sync::mpsc::channel::<(u64, Result<NormalPreview, String>)>();

    let refresh: Rc<dyn Fn()> = Rc::new({
        let ui_weak = ui.as_weak();
        let state = state.clone();
        let view = view.clone();
        let thumbs = thumbs.clone();
        let nm_thumbs = nm_thumbs.clone();
        let nm_requested = nm_requested.clone();
        let nm_raw = nm_raw.clone();
        let nm_split = nm_split.clone();
        let shown_presets = shown_presets.clone();
        let shown_nm_presets = shown_nm_presets.clone();
        let thumb_req_tx = thumb_req_tx.clone();
        let settings_for_ui = settings_for_ui.clone();
        move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let state = state.borrow();
            let view = view.borrow();

            // ---- static combo models ----
            ui.set_roles(ModelRc::from(
                ROLE_LABELS
                    .iter()
                    .map(|s| SharedString::from(i18n::t(s)))
                    .collect::<Vec<_>>()
                    .as_slice(),
            ));
            ui.set_extracts(ModelRc::from(
                EXTRACT_LABELS
                    .iter()
                    .map(|s| SharedString::from(i18n::t(s)))
                    .collect::<Vec<_>>()
                    .as_slice(),
            ));
            ui.set_kinds(ModelRc::from(
                KIND_LABELS
                    .iter()
                    .map(|s| SharedString::from(i18n::t(s)))
                    .collect::<Vec<_>>()
                    .as_slice(),
            ));

            // ---- presets ----
            let preset_names: Vec<String> =
                state.presets.iter().map(|p| p.name.clone()).collect();
            {
                let mut shown = shown_presets.borrow_mut();
                if *shown != preset_names {
                    *shown = preset_names.clone();
                    let presets: Vec<SharedString> = shown
                        .iter()
                        .map(|n| SharedString::from(i18n::t(n)))
                        .collect();
                    ui.set_presets(ModelRc::from(presets.as_slice()));
                }
            }
            ui.set_current_preset(state.active_preset as i32);
            if let Some(preset) = state.active_preset() {
                ui.set_preset_description(i18n::t(preset.description.as_str()).into());
                ui.set_current_preset_builtin(preset.builtin);
            }

            // ---- channel cards ----
            let plan = state.build_plan().ok();
            let mut cache = thumbs.borrow_mut();
            let cards: Vec<ChannelCard> = (0..4)
                .map(|i| {
                    let slot = &state.slots[i];
                    let mapping = state
                        .presets
                        .get(state.active_preset)
                        .map(|p| p.channels.get(i))
                        .cloned()
                        .unwrap_or_default();
                    let kind = match &mapping.source {
                        ChannelSource::Unbound => 0,
                        ChannelSource::Constant { value } => {
                            if *value >= 0.5 {
                                2
                            } else {
                                1
                            }
                        }
                        ChannelSource::Role { .. } => 3,
                    };
                    let expected_role = match &mapping.source {
                        ChannelSource::Role { role } => *role,
                        _ => {
                            if slot.role != SemanticRole::Unknown {
                                slot.role
                            } else {
                                SemanticRole::Roughness
                            }
                        }
                    };
                    let has_texture = slot.path.is_some();
                    let thumb = slot
                        .path
                        .as_deref()
                        .map(|p| thumbnail(&mut cache, p))
                        .unwrap_or_default();
                    let texture_name = slot
                        .file_name()
                        .unwrap_or_else(|| i18n::t("Текстура не выбрана"));
                    let texture_role = match (&slot.path, slot.role) {
                        (None, _) => String::new(),
                        (Some(_), SemanticRole::Unknown) => i18n::t("роль не распознана"),
                        (Some(_), role) => {
                            let mut text = i18n::tf(
                                "распознано: {} · {:.0}%",
                                &[
                                    i18n::t(role_label(role)),
                                    format!("{:.0}", slot.confidence * 100.0),
                                ],
                            );
                            if slot.auto_invert {
                                text.push_str(&i18n::t(" · авто-инверсия"));
                            }
                            text
                        }
                    };
                    let role_title = match &mapping.source {
                        ChannelSource::Role { role } => i18n::t(role_label(*role)),
                        ChannelSource::Constant { value } => {
                            i18n::tf("Константа {:.1}", &[format!("{value:.1}")])
                        }
                        ChannelSource::Unbound => i18n::t("Канал не задан"),
                    };
                    let placeholder = match kind {
                        0 => "—",
                        1 => "0.0",
                        2 => "1.0",
                        _ => "",
                    };
                    let (r, g, b) = CHANNEL_COLORS[i];
                    ChannelCard {
                        letter: CHANNEL_LETTERS[i].into(),
                        accent: Color::from_rgb_u8(r, g, b),
                        role_title: role_title.into(),
                        kind,
                        has_texture,
                        thumb,
                        texture_name: texture_name.into(),
                        texture_role: texture_role.into(),
                        role_index: role_to_combo(expected_role),
                        extract_index: extract_index(mapping.extract),
                        invert: mapping.invert ^ slot.auto_invert,
                        placeholder: placeholder.into(),
                        missing: kind == 3 && !has_texture,
                    }
                })
                .collect();
            ui.set_cards(ModelRc::from(cards.as_slice()));

            // ---- output ----
            let output_path = plan
                .as_ref()
                .and_then(|p| p.output_path.as_ref())
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            ui.set_output_path(output_path.into());
            let custom = state.output_dir.is_some();
            ui.set_custom_output(custom);
            let folder_text = match (&state.output_dir, state.output_folder()) {
                (Some(dir), _) => dir.display().to_string(),
                (None, Some(folder)) => i18n::tf(
                    "Рядом с первой текстурой ({})",
                    &[folder.display().to_string()],
                ),
                (None, None) => i18n::t("Рядом с первой текстурой"),
            };
            ui.set_output_folder_text(folder_text.into());

            let any_texture = state.slots.iter().any(|s| !s.is_empty());
            let ready = plan.as_ref().map(|p| p.is_ready()).unwrap_or(false);
            ui.set_can_combine(ready && any_texture);
            ui.set_can_unpack(state.has_unpackable());
            ui.set_status(view.status.as_str().into());

            // ---- normal-map operation ----
            ui.set_nm_methods(string_model(&method_labels()));
            ui.set_nm_formats(string_model(&format_labels()));
            ui.set_nm_radii(string_model(&radius_labels()));
            ui.set_nm_smooths(string_model(&smooth_labels()));
            let params = &state.normal_params;
            ui.set_nm_method_index(
                NormalMethod::ALL
                    .iter()
                    .position(|m| *m == params.method)
                    .unwrap_or(0) as i32,
            );
            ui.set_nm_format_index(
                NormalFormat::ALL
                    .iter()
                    .position(|f| *f == params.format)
                    .unwrap_or(0) as i32,
            );
            ui.set_nm_radius_index((params.radius.clamp(1, MAX_RADIUS) - 1) as i32);
            ui.set_nm_smooth_index(params.smoothing.min(MAX_SMOOTHING) as i32);
            ui.set_nm_strength(params.strength);
            ui.set_nm_strength_label(format!("{:.2}", params.strength).into());
            ui.set_nm_strength_max(params.strength_max);
            // The limit field is edited by the user, so only overwrite its text
            // when the field is not focused and the text no longer represents
            // the stored value (e.g. after loading another preset).
            {
                let canonical = format!("{:.1}", params.strength_max);
                let current = ui.get_nm_strength_max_label();
                let trimmed = current.trim().replace(',', ".");
                let same = trimmed
                    .parse::<f32>()
                    .map(|v| (v - params.strength_max).abs() < 1e-4)
                    .unwrap_or(false);
                // While the field is focused the user may be in the middle of
                // typing; the value is committed on Enter or focus loss.
                if !ui.get_nm_max_edit_focused() && !same {
                    ui.set_nm_strength_max_label(canonical.into());
                }
            }
            ui.set_nm_invert_height(params.invert_height);
            ui.set_nm_normalize(params.normalize);
            ui.set_nm_height_in_alpha(params.height_in_alpha);
            ui.set_nm_deband(params.deband);
            ui.set_settings_dir(settings_for_ui.display().to_string().into());
            ui.set_language_index(match state.language {
                pbr_app::Language::Ru => 0,
                pbr_app::Language::En => 1,
            });
            ui.set_nm_deband_strength(params.deband_strength);
            ui.set_nm_deband_strength_label(format!("{:.0}", params.deband_strength).into());
            ui.set_nm_deband_threshold(params.deband_threshold);
            ui.set_nm_deband_threshold_label(format!("{:.2}", params.deband_threshold).into());

            // Normal-map presets.
            let nm_names: Vec<String> = state
                .normal_presets
                .iter()
                .map(|p| p.name.clone())
                .collect();
            {
                let mut shown = shown_nm_presets.borrow_mut();
                if *shown != nm_names {
                    *shown = nm_names.clone();
                    let items: Vec<SharedString> = shown
                        .iter()
                        .map(|n| SharedString::from(i18n::t(n)))
                        .collect();
                    ui.set_nm_presets(ModelRc::from(items.as_slice()));
                }
            }
            let pidx = state
                .active_normal_preset
                .min(state.normal_presets.len().saturating_sub(1));
            ui.set_nm_preset_index(pidx as i32);
            if let Some(p) = state.normal_presets.get(pidx) {
                ui.set_nm_preset_builtin(p.builtin);
                if view.nm_preset_name_shown.get() != Some(pidx) {
                    ui.set_nm_preset_name(i18n::t(p.name.as_str()).into());
                    view.nm_preset_name_shown.set(Some(pidx));
                }
            }

            let count = state.height_maps.len();
            ui.set_nm_count(count as i32);
            ui.set_nm_has_files(count > 0);

            // Preview box: the file being processed, otherwise the last
            // processed one, otherwise the first queued file.
            let preview_idx = view
                .nm_current
                .filter(|i| *i < count)
                .or_else(|| (count > 0).then_some(0));
            let mut preview_has = false;
            let mut preview_name = String::new();
            let mut preview_img: Option<Image> = None;
            if let Some(i) = preview_idx {
                let path = &state.height_maps[i];
                preview_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("height")
                    .to_string();
                if let Some(img) = nm_thumbs.borrow().get(path) {
                    preview_img = Some(img.clone());
                } else {
                    request_thumb(path, &nm_requested, &thumb_req_tx);
                }
            }
            if let Some(img) = preview_img {
                ui.set_nm_preview_thumb(img);
                preview_has = true;
            } else if !preview_has {
                ui.set_nm_preview_thumb(Image::default());
            }
            ui.set_nm_preview_has_thumb(preview_has);
            ui.set_nm_preview_name(preview_name.into());

            // Grid cards with lazy thumbnails for the visible range.
            let logical_w =
                ui.window().size().width as f32 / ui.window().scale_factor().max(0.01);
            let cols = (((logical_w - 44.0 + 8.0) / 116.0).floor() as i32).max(1);
            if ui.get_nm_cols() != cols {
                ui.set_nm_cols(cols);
            }
            let vis_first = view.nm_visible.first;
            let vis_last = view.nm_visible.last;
            let mut cards: Vec<HeightCard> = Vec::with_capacity(count);
            for (i, path) in state.height_maps.iter().enumerate() {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("height")
                    .to_string();
                let state_code = view.nm_states.get(i).copied().unwrap_or(0);
                let visible = i >= vis_first && i <= vis_last;
                let mut thumb: Option<Image> = None;
                if state_code == 2 {
                    // Done: diagonal split of height map and normal map.
                    if let Some(split) = nm_split.borrow().get(path).cloned() {
                        thumb = Some(split);
                    } else if let Some(normal_path) = state.normal_output_path_for(path) {
                        let made = {
                            let raw = nm_raw.borrow();
                            match (raw.get(path), raw.get(&normal_path)) {
                                (Some(a), Some(b)) => split_thumbnail(a, b),
                                _ => None,
                            }
                        };
                        if let Some((w, h, pixels)) = made {
                            let img = Image::from_rgba8(
                                SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, w, h),
                            );
                            nm_split.borrow_mut().insert(path.clone(), img.clone());
                            thumb = Some(img);
                        } else if visible {
                            request_thumb(path, &nm_requested, &thumb_req_tx);
                            request_thumb(&normal_path, &nm_requested, &thumb_req_tx);
                        }
                    }
                }
                if thumb.is_none() {
                    let cached = nm_thumbs.borrow().get(path).cloned();
                    if cached.is_none() && visible {
                        request_thumb(path, &nm_requested, &thumb_req_tx);
                    }
                    thumb = cached;
                }
                let has_thumb = thumb.is_some();
                cards.push(HeightCard {
                    name: name.into(),
                    thumb: thumb.unwrap_or_default(),
                    has_thumb,
                    state: state_code as i32,
                    status: view.nm_errors.get(i).cloned().unwrap_or_default().into(),
                });
            }
            ui.set_nm_cards(ModelRc::from(cards.as_slice()));

            let header = if count == 0 {
                i18n::t("Карта высоты ещё не выбрана")
            } else if view.nm_running {
                let cur = view.nm_current.map(|c| c + 1).unwrap_or(0);
                i18n::tf("Идёт обработка: {} из {}", &[cur.to_string(), count.to_string()])
            } else {
                let mut text = i18n::tf("Файлов в списке: {}", &[count.to_string()]);
                if view.nm_done > 0 || view.nm_failed > 0 {
                    text.push_str(&i18n::tf(" · готово: {}", &[view.nm_done.to_string()]));
                    if view.nm_failed > 0 {
                        text.push_str(&i18n::tf(", с ошибкой: {}", &[view.nm_failed.to_string()]));
                    }
                }
                text
            };
            ui.set_nm_header_info(header.into());

            ui.set_nm_output_path(
                preview_idx
                    .and_then(|i| state.normal_output_path_for(&state.height_maps[i]))
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_nm_running(view.nm_running);
            ui.set_nm_can_run(state.has_normal_input() && !view.nm_running);
            ui.set_nm_status(view.nm_status.as_str().into());

            // ---- viewer overlay ----
            let vw = &view.viewer;
            ui.set_viewer_open(vw.open);
            ui.set_viewer_title(vw.title.as_str().into());
            ui.set_viewer_modes(string_model(&vw.modes));
            ui.set_viewer_mode(vw.active as i32);
            let active_img = vw.images.get(vw.active).cloned().flatten();
            ui.set_viewer_has_image(active_img.is_some());
            ui.set_viewer_image(active_img.unwrap_or_default());
            ui.set_viewer_empty_text(vw.empty_text.as_str().into());
            ui.set_viewer_path(
                vw.keys
                    .get(vw.active)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
                    .into(),
            );
        }
    });

    let save_settings_quiet = {
        let state = state.clone();
        let settings = settings.clone();
        move || {
            let _ = state.borrow().save_settings(&settings);
        }
    };

    // ---- callbacks ----

    ui.on_add_files({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move || {
            if let Some(paths) = rfd::FileDialog::new()
                .add_filter(&i18n::t("Текстуры"), &IMAGE_EXTENSIONS)
                .pick_files()
            {
                let res = state.borrow_mut().assign_files_auto(paths);
                let mut status =
                    i18n::tf("Размещено файлов: {}", &[res.assigned.len().to_string()]);
                if !res.unplaced.is_empty() {
                    status.push_str(&i18n::tf(
                        ", не размещено: {} (нет подходящего канала в пресете)",
                        &[res.unplaced.len().to_string()],
                    ));
                }
                view.borrow_mut().status = status;
                refresh();
            }
        }
    });

    ui.on_open_texture({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move |channel| {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(&i18n::t("Текстуры"), &IMAGE_EXTENSIONS)
                .pick_file()
            {
                let result = state
                    .borrow_mut()
                    .assign_file(channel.max(0) as usize, path);
                if let Err(e) = result {
                    view.borrow_mut().status = i18n::tf("Ошибка: {e}", &[e.to_string()]);
                } else {
                    view.borrow_mut().status.clear();
                }
                refresh();
            }
        }
    });

    ui.on_clear_texture({
        let state = state.clone();
        let refresh = refresh.clone();
        move |channel| {
            state
                .borrow_mut()
                .clear_channel(channel.max(0) as usize);
            refresh();
        }
    });

    ui.on_accept_drop(|data: slint::DataTransfer| -> bool { data.has_file_paths() });

    ui.on_drop_on_channel({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move |channel, data: slint::DataTransfer| -> bool {
            let paths = paths_from_transfer(&data);
            let channel = channel.max(0) as usize;
            let mut status = String::new();
            {
                let mut st = state.borrow_mut();
                if paths.len() == 1 {
                    match st.assign_file(channel, &paths[0]) {
                        Ok(result) => {
                            if result.role == SemanticRole::Unknown {
                                status = i18n::t(
                                    "Файл назначен, роль не распознана — используется как есть",
                                );
                            }
                        }
                        Err(e) => status = i18n::tf("Ошибка: {e}", &[e.to_string()]),
                    }
                } else if !paths.is_empty() {
                    let res = st.assign_files_auto(paths);
                    status = i18n::tf("Размещено файлов: {}", &[res.assigned.len().to_string()]);
                    if !res.unplaced.is_empty() {
                        status.push_str(&i18n::tf(
                            ", не размещено: {}",
                            &[res.unplaced.len().to_string()],
                        ));
                    }
                }
            }
            view.borrow_mut().status = status;
            refresh();
            true
        }
    });

    ui.on_drop_on_window({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move |data: slint::DataTransfer| -> bool {
            let paths = paths_from_transfer(&data);
            if paths.is_empty() {
                view.borrow_mut().status =
                    "Подходящих изображений в перетаскивании нет".to_string();
            } else {
                let res = state.borrow_mut().assign_files_auto(paths);
                let mut status =
                    i18n::tf("Размещено файлов: {}", &[res.assigned.len().to_string()]);
                if !res.unplaced.is_empty() {
                    status.push_str(&i18n::tf(
                        ", не размещено: {} (нет подходящего канала в пресете)",
                        &[res.unplaced.len().to_string()],
                    ));
                }
                view.borrow_mut().status = status;
            }
            refresh();
            true
        }
    });

    ui.on_set_kind({
        let state = state.clone();
        let refresh = refresh.clone();
        move |channel, value: SharedString| {
            if let Some(kind) = combo_index(&KIND_LABELS, value.as_str()) {
                let _ = state
                    .borrow_mut()
                    .set_channel_kind(channel.max(0) as usize, kind as usize);
            }
            refresh();
        }
    });

    ui.on_set_role({
        let state = state.clone();
        let refresh = refresh.clone();
        move |channel, value: SharedString| {
            if let Some(index) = combo_index(&ROLE_LABELS, value.as_str()) {
                let _ = state
                    .borrow_mut()
                    .set_channel_role(channel.max(0) as usize, role_from_index(index));
            }
            refresh();
        }
    });

    ui.on_set_extract({
        let state = state.clone();
        let refresh = refresh.clone();
        move |channel, value: SharedString| {
            if let Some(index) = combo_index(&EXTRACT_LABELS, value.as_str()) {
                let _ = state.borrow_mut().set_channel_extract(
                    channel.max(0) as usize,
                    extraction_from_index(index),
                );
            }
            refresh();
        }
    });

    ui.on_set_invert({
        let state = state.clone();
        let refresh = refresh.clone();
        move |channel, checked| {
            let channel = channel.max(0) as usize;
            if channel < pbr_app::CHANNEL_COUNT {
                // The checkbox shows effective inversion (including auto-invert
                // of Glossiness/Roughness), so convert back to the preset flag.
                let auto = state.borrow().slots[channel].auto_invert;
                let _ = state.borrow_mut().set_channel_invert(channel, checked ^ auto);
            }
            refresh();
        }
    });

    ui.on_select_preset({
        let state = state.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let index = state
                .borrow()
                .presets
                .iter()
                .position(|p| i18n::t(&p.name) == value.as_str());
            if let Some(index) = index {
                let _ = state.borrow_mut().select_preset(index);
            }
            refresh();
        }
    });

    ui.on_delete_preset({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move || {
            let active = state.borrow().active_preset;
            let removed = state.borrow_mut().remove_preset(active);
            let status;
            match removed {
                Ok(true) => {
                    save();
                    status = i18n::t("Пресет удалён");
                }
                Ok(false) => status = i18n::t("Встроенный пресет удалить нельзя"),
                Err(e) => status = i18n::tf("Ошибка: {e}", &[e.to_string()]),
            }
            view.borrow_mut().status = status;
            refresh();
        }
    });

    ui.on_save_preset({
        let view = view.clone();
        let ui_weak = ui.as_weak();
        let state = state.clone();
        let refresh = refresh.clone();
        move |name: SharedString| {
            let name = name.trim().to_string();
            if name.is_empty() {
                return;
            }
            let mut status = String::new();
            {
                let mut st = state.borrow_mut();
                if let Some(active) = st.presets.get(st.active_preset).cloned() {
                    let mut copy = active;
                    copy.name = name.clone();
                    copy.builtin = false;
                    st.add_preset(copy);
                    if let Err(e) = st.save_settings(&settings) {
                        status = i18n::tf("Не удалось сохранить настройки: {e}", &[e.to_string()]);
                    } else {
                        status = i18n::tf("Пресет «{name}» сохранён", &[name.clone()]);
                    }
                }
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_preset_name("".into());
            }
            view.borrow_mut().status = status;
            refresh();
        }
    });

    ui.on_choose_output_folder({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move || {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                state.borrow_mut().set_output_dir(Some(dir));
                save();
                view.borrow_mut().status = i18n::t("Папка вывода изменена");
                refresh();
            }
        }
    });

    ui.on_reset_output_folder({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move || {
            state.borrow_mut().set_output_dir(None);
            save();
            view.borrow_mut().status =
                i18n::t("Результат сохраняется рядом с первой текстурой");
            refresh();
        }
    });

    ui.on_combine({
        let state = state.clone();
        let view = view.clone();
        let refresh = refresh.clone();
        move || {
            let result = {
                let st = state.borrow();
                match st.build_plan() {
                    Ok(plan) => match plan.output_path {
                        Some(path) => st.execute_to(&path).map(|p| p.display().to_string()),
                        None => Err(pbr_app::AppError::NoTextures),
                    },
                    Err(e) => Err(e),
                }
            };
            view.borrow_mut().status = match result {
                Ok(path) => i18n::tf("Готово: {path}", &[path]),
                Err(e) => i18n::tf("Ошибка: {e}", &[e.to_string()]),
            };
            refresh();
        }
    });

    ui.on_unpack_texture({
        let state = state.clone();
        let view = view.clone();
        let refresh = refresh.clone();
        move || {
            let result = state.borrow().unpack();
            view.borrow_mut().status = match result {
                Ok(files) => {
                    let folder = files
                        .first()
                        .and_then(|p| p.parent())
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    i18n::tf(
                        "Распаковано файлов: {} → {}",
                        &[files.len().to_string(), folder],
                    )
                }
                Err(e) => i18n::tf("Ошибка: {e}", &[e.to_string()]),
            };
            refresh();
        }
    });

    // ---- normal-map operation callbacks ----

    let label_index = |items: &[String], value: &str| -> Option<usize> {
        items.iter().position(|s| s == value)
    };

    let add_height_paths: Rc<dyn Fn(Vec<PathBuf>)> = Rc::new({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |paths: Vec<PathBuf>| {
            let total = paths.len();
            let added = state.borrow_mut().add_height_maps(paths);
            let n = state.borrow().height_maps.len();
            {
                let mut v = view.borrow_mut();
                v.nm_states.resize(n, 0);
                v.nm_errors.resize(n, String::new());
                if !added.is_empty() {
                    v.nm_done = 0;
                    v.nm_failed = 0;
                }
                let dup = total - added.len();
                v.nm_status = if total == 0 {
                    String::new()
                } else if added.is_empty() {
                    i18n::t("Все файлы уже в списке")
                } else if dup > 0 {
                    i18n::tf(
                        "Добавлено файлов: {}, дубликатов пропущено: {}",
                        &[added.len().to_string(), dup.to_string()],
                    )
                } else {
                    i18n::tf("Добавлено файлов: {}", &[added.len().to_string()])
                };
            }
            if !added.is_empty() {
                save();
            }
            refresh();
        }
    });

    ui.on_choose_height_maps({
        let add = add_height_paths.clone();
        move || {
            if let Some(paths) = rfd::FileDialog::new()
                .add_filter(&i18n::t("Карта высоты"), &IMAGE_EXTENSIONS)
                .pick_files()
            {
                add(paths);
            }
        }
    });

    ui.on_drop_height({
        let add = add_height_paths.clone();
        move |data: slint::DataTransfer| -> bool {
            let paths = paths_from_transfer(&data);
            if !paths.is_empty() {
                add(paths);
            }
            true
        }
    });

    ui.on_remove_height({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        let nm_split = nm_split.clone();
        move |index: i32| {
            if view.borrow().nm_running {
                return;
            }
            let index = index.max(0) as usize;
            let removed = state.borrow().height_maps.get(index).cloned();
            state.borrow_mut().remove_height_map(index);
            if let Some(path) = removed {
                nm_split.borrow_mut().remove(&path);
            }
            let n = state.borrow().height_maps.len();
            {
                let mut v = view.borrow_mut();
                v.nm_states.clear();
                v.nm_states.resize(n, 0);
                v.nm_errors.clear();
                v.nm_errors.resize(n, String::new());
                v.nm_done = 0;
                v.nm_failed = 0;
                v.nm_current = None;
                v.nm_status.clear();
            }
            save();
            refresh();
        }
    });

    ui.on_clear_height_maps({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move || {
            if view.borrow().nm_running {
                return;
            }
            state.borrow_mut().clear_height_maps();
            {
                let mut v = view.borrow_mut();
                v.nm_states.clear();
                v.nm_errors.clear();
                v.nm_done = 0;
                v.nm_failed = 0;
                v.nm_current = None;
                v.nm_last_result = None;
                v.nm_status.clear();
            }
            save();
            refresh();
        }
    });

    ui.on_update_cols({
        let ui_weak = ui.as_weak();
        move |w: f32| {
            if let Some(ui) = ui_weak.upgrade() {
                let cols = (((w - 44.0 + 8.0) / 116.0).floor() as i32).max(1);
                if ui.get_nm_cols() != cols {
                    ui.set_nm_cols(cols);
                }
            }
        }
    });

    ui.on_ensure_thumbs({
        let view = view.clone();
        let refresh = refresh.clone();
        move |first: f32, last: f32| {
            let first = first.max(0.0) as usize;
            let last = last.max(0.0) as usize;
            let changed = {
                let mut v = view.borrow_mut();
                let merged = VisibleRange {
                    first: v.nm_visible.first.min(first),
                    last: v.nm_visible.last.max(last),
                };
                if merged != v.nm_visible {
                    v.nm_visible = merged;
                    true
                } else {
                    false
                }
            };
            if changed {
                refresh();
            }
        }
    });

    ui.on_set_nm_method({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let labels = method_labels();
            if let Some(i) = label_index(&labels, value.as_str()) {
                state.borrow_mut().normal_params.method = NormalMethod::ALL[i];
            }
            save();
            refresh();
        }
    });

    ui.on_set_nm_format({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let labels = format_labels();
            if let Some(i) = label_index(&labels, value.as_str()) {
                state.borrow_mut().normal_params.format = NormalFormat::ALL[i];
            }
            save();
            refresh();
        }
    });

    ui.on_set_nm_radius({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let labels = radius_labels();
            if let Some(i) = label_index(&labels, value.as_str()) {
                state.borrow_mut().normal_params.radius = i as u32 + 1;
            }
            save();
            refresh();
        }
    });

    ui.on_set_nm_smooth({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let labels = smooth_labels();
            if let Some(i) = label_index(&labels, value.as_str()) {
                state.borrow_mut().normal_params.smoothing = i as u32;
            }
            save();
            refresh();
        }
    });

    ui.on_set_nm_strength({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |value: f32| {
            let max = state.borrow().normal_params.strength_max;
            state.borrow_mut().normal_params.strength = value.clamp(pbr_core::MIN_STRENGTH, max);
            save();
            refresh();
        }
    });

    ui.on_set_nm_strength_max({
        let ui_weak = ui.as_weak();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |text: SharedString| {
            // The value is committed on Enter or when the field loses focus.
            let parsed = text.trim().replace(',', ".").parse::<f32>();
            if let Ok(value) = parsed {
                if value.is_finite() {
                    state.borrow_mut().set_normal_strength_max(value);
                    let after = state.borrow().normal_params.strength_max;
                    // Out-of-range input was clamped: show the real limit.
                    if (after - value).abs() > 1e-4 {
                        if let Some(ui) = ui_weak.upgrade() {
                            ui.set_nm_strength_max_label(format!("{after:.1}").into());
                        }
                    }
                    save();
                    refresh();
                }
            }
        }
    });

    ui.on_set_nm_deband({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |checked: bool| {
            state.borrow_mut().normal_params.deband = checked;
            save();
            refresh();
        }
    });

    ui.on_set_nm_deband_strength({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |value: f32| {
            let mut st = state.borrow_mut();
            let p = &mut st.normal_params;
            p.deband_strength = value.clamp(
                pbr_core::MIN_DEBAND_STRENGTH,
                pbr_core::MAX_DEBAND_STRENGTH,
            );
            drop(st);
            save();
            refresh();
        }
    });

    ui.on_set_nm_deband_threshold({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |value: f32| {
            let mut st = state.borrow_mut();
            let p = &mut st.normal_params;
            p.deband_threshold = value.clamp(
                pbr_core::MIN_DEBAND_THRESHOLD,
                pbr_core::MAX_DEBAND_THRESHOLD,
            );
            drop(st);
            save();
            refresh();
        }
    });

    ui.on_select_nm_preset({
        let state = state.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let index = state
                .borrow()
                .normal_presets
                .iter()
                .position(|p| i18n::t(&p.name) == value.as_str());
            if let Some(index) = index {
                let _ = state.borrow_mut().select_normal_preset(index);
            }
            refresh();
        }
    });

    ui.on_save_nm_preset({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |name: SharedString| {
            let name = name.trim().to_string();
            if name.is_empty() {
                return;
            }
            let res = state.borrow_mut().save_normal_preset(&name);
            view.borrow_mut().nm_status = match res {
                Ok(_) => {
                    save();
                    i18n::tf("Пресет «{name}» сохранён", &[name.clone()])
                }
                Err(e) => i18n::tf("Ошибка: {e}", &[e.to_string()]),
            };
            refresh();
        }
    });

    ui.on_rename_nm_preset({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |name: SharedString| {
            let name = name.trim().to_string();
            if name.is_empty() {
                return;
            }
            let res = state.borrow_mut().rename_normal_preset(&name);
            view.borrow_mut().nm_status = match res {
                Ok(()) => {
                    save();
                    i18n::tf("Пресет переименован в «{name}»", &[name.clone()])
                }
                Err(e) => i18n::tf("Ошибка: {e}", &[e.to_string()]),
            };
            refresh();
        }
    });

    ui.on_delete_nm_preset({
        let view = view.clone();
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move || {
            let active = state.borrow().active_normal_preset;
            let res = state.borrow_mut().remove_normal_preset(active);
            view.borrow_mut().nm_status = match res {
                Ok(true) => {
                    save();
                    i18n::t("Пресет удалён")
                }
                Ok(false) => i18n::t("Встроенный пресет удалить нельзя"),
                Err(e) => i18n::tf("Ошибка: {e}", &[e.to_string()]),
            };
            refresh();
        }
    });

    ui.on_open_height({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        let pv_req_tx = pv_req_tx.clone();
        move |idx: i32| {
            let idx = idx.max(0) as usize;
            if view.borrow().nm_states.get(idx).copied().unwrap_or(0) != 2 {
                return;
            }
            let pair = {
                let st = state.borrow();
                st.height_maps.get(idx).and_then(|h| {
                    st.normal_output_path_for(h)
                        .map(|n| (h.clone(), n))
                })
            };
            let Some((height, normal)) = pair else {
                return;
            };
            let name = height
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("height")
                .to_string();
            {
                let mut v = view.borrow_mut();
                let generation = v.viewer.generation + 1;
                v.viewer = ViewerState {
                    open: true,
                    title: i18n::tf("{name} — карта нормалей", &[name]),
                    modes: vec![i18n::t("Исходник"), i18n::t("Результат")],
                    active: 1,
                    keys: vec![height.clone(), normal.clone()],
                    images: vec![None, None],
                    empty_text: i18n::t("Загрузка…"),
                    generation,
                };
            }
            let _ = pv_req_tx.send(height);
            let _ = pv_req_tx.send(normal);
            refresh();
        }
    });

    ui.on_open_preview({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        let crop_res_tx = crop_res_tx.clone();
        move || {
            let first = {
                let st = state.borrow();
                st.height_maps
                    .first()
                    .map(|p| (p.clone(), st.normal_params.clone()))
            };
            let Some((path, params)) = first else {
                view.borrow_mut().nm_status = i18n::t("Сначала добавьте карты высоты");
                refresh();
                return;
            };
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("height")
                .to_string();
            let generation = {
                let mut v = view.borrow_mut();
                let generation = v.viewer.generation + 1;
                v.viewer = ViewerState {
                    open: true,
                    title: i18n::tf("{name} — предпросмотр", &[name]),
                    modes: vec![
                        i18n::t("Исходник"),
                        i18n::t("После обработки"),
                        i18n::t("Карта нормалей"),
                    ],
                    active: 2,
                    keys: Vec::new(),
                    images: vec![None, None, None],
                    empty_text: i18n::t("Готовится предпросмотр…"),
                    generation,
                };
                generation
            };
            refresh();
            let tx = crop_res_tx.clone();
            std::thread::spawn(move || {
                let res = render_crop_preview(&path, &params, 512).map_err(|e| e.to_string());
                let _ = tx.send((generation, res));
            });
        }
    });

    ui.on_set_viewer_mode({
        let view = view.clone();
        let refresh = refresh.clone();
        move |mode: i32| {
            {
                let mut v = view.borrow_mut();
                let n = v.viewer.modes.len();
                if n > 0 {
                    v.viewer.active = (mode.max(0) as usize).min(n - 1);
                }
            }
            refresh();
        }
    });

    ui.on_close_viewer({
        let view = view.clone();
        let refresh = refresh.clone();
        move || {
            view.borrow_mut().viewer.open = false;
            refresh();
        }
    });

    ui.on_open_settings({
        let ui_weak = ui.as_weak();
        move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_settings_open(true);
            }
        }
    });

    ui.on_close_settings({
        let ui_weak = ui.as_weak();
        move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_settings_open(false);
            }
        }
    });

    ui.on_set_language({
        let ui_weak = ui.as_weak();
        let state = state.clone();
        let view = view.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        let shown_presets = shown_presets.clone();
        let shown_nm_presets = shown_nm_presets.clone();
        move |index: i32| {
            let language = if index == 1 {
                pbr_app::Language::En
            } else {
                pbr_app::Language::Ru
            };
            state.borrow_mut().set_language(language);
            i18n::set_lang(language.into());
            save();
            // Re-push every translated list and label on the next refresh.
            shown_presets.borrow_mut().clear();
            shown_nm_presets.borrow_mut().clear();
            {
                let mut v = view.borrow_mut();
                v.nm_preset_name_shown.set(None);
                v.status.clear();
                v.nm_status.clear();
                v.viewer.open = false;
            }
            if let Some(ui) = ui_weak.upgrade() {
                i18n::apply_window_texts(&ui, i18n::lang());
            }
            refresh();
        }
    });

    ui.on_set_nm_invert_height({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |checked: bool| {
            state.borrow_mut().normal_params.invert_height = checked;
            save();
            refresh();
        }
    });

    ui.on_set_nm_normalize({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |checked: bool| {
            state.borrow_mut().normal_params.normalize = checked;
            save();
            refresh();
        }
    });

    ui.on_open_file(|path: SharedString| {
        open_in_editor(path.as_str());
    });

    ui.on_open_folder(|path: SharedString| {
        reveal_in_folder(path.as_str());
    });

    ui.on_set_nm_height_in_alpha({
        let state = state.clone();
        let save = save_settings_quiet.clone();
        let refresh = refresh.clone();
        move |checked: bool| {
            state.borrow_mut().normal_params.height_in_alpha = checked;
            save();
            refresh();
        }
    });

    ui.on_generate_normal_map({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        let nm_thumbs = nm_thumbs.clone();
        let nm_raw = nm_raw.clone();
        let nm_requested = nm_requested.clone();
        let nm_split = nm_split.clone();
        move || {
            if view.borrow().nm_running {
                return;
            }
            let jobs: Vec<(usize, PathBuf, PathBuf, pbr_core::NormalMapParams)> = {
                let st = state.borrow();
                st.height_maps
                    .iter()
                    .enumerate()
                    .filter_map(|(i, h)| {
                        st.normal_output_path_for(h)
                            .map(|o| (i, h.clone(), o, st.normal_params.clone()))
                    })
                    .collect()
            };
            if jobs.is_empty() {
                view.borrow_mut().nm_status = i18n::t("Сначала добавьте карты высоты").into();
                refresh();
                return;
            }
            {
                // Fresh results invalidate the cached result thumbs and splits.
                let mut thumbs = nm_thumbs.borrow_mut();
                let mut raw = nm_raw.borrow_mut();
                let mut req = nm_requested.borrow_mut();
                let mut split = nm_split.borrow_mut();
                for (_, height, out, _) in &jobs {
                    thumbs.remove(out);
                    raw.remove(out);
                    req.remove(out);
                    req.remove(height);
                    split.remove(height);
                }
            }
            let total = jobs.len();
            let (tx, rx) = std::sync::mpsc::channel::<NmEvent>();
            std::thread::spawn(move || {
                for (i, height, out, params) in jobs {
                    let _ = tx.send(NmEvent::Start(i));
                    let res = render_normal_map(&height, &params, &out)
                        .map_err(|e| e.to_string());
                    let _ = tx.send(NmEvent::Done(i, res));
                }
                let _ = tx.send(NmEvent::AllDone);
            });
            {
                let mut v = view.borrow_mut();
                v.nm_running = true;
                v.nm_done = 0;
                v.nm_failed = 0;
                v.nm_states.clear();
                v.nm_states.resize(total, 0);
                v.nm_errors.clear();
                v.nm_errors.resize(total, String::new());
                v.nm_events = Some(rx);
                v.nm_status = i18n::tf("Обработка: 0 из {total}", &[total.to_string()]);
            }
            refresh();
        }
    });

    // Poll workers without blocking the UI thread: normal-map batch events and
    // lazily decoded grid thumbnails.
    let poll_timer = slint::Timer::default();
    {
        let ui_weak = ui.as_weak();
        let view = view.clone();
        let refresh = refresh.clone();
        let nm_thumbs = nm_thumbs.clone();
        let nm_requested = nm_requested.clone();
        let nm_raw = nm_raw.clone();
        let state_poll = state.clone();
        poll_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(60),
            move || {
                let mut dirty = false;

                // Thumbnails decoded by the background thread. A failed
                // decode stays in `nm_requested` so it is not retried forever.
                while let Ok((path, decoded)) = thumb_res_rx.try_recv() {
                    if let Some((w, h, pixels)) = decoded {
                        nm_requested.borrow_mut().remove(&path);
                        let buf =
                            SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, w, h);
                        nm_thumbs.borrow_mut().insert(path.clone(), Image::from_rgba8(buf));
                        nm_raw
                            .borrow_mut()
                            .insert(path.clone(), (w, h, pixels.clone()));
                        dirty = true;
                    }
                }

                // Viewer previews (source / result images at up to 1024px).
                while let Ok((path, decoded)) = pv_res_rx.try_recv() {
                    let Some((w, h, pixels)) = decoded else {
                        continue;
                    };
                    let img = viewer_image(pixels, w, h);
                    let mut v = view.borrow_mut();
                    if v.viewer.open {
                        if let Some(pos) = v.viewer.keys.iter().position(|k| *k == path) {
                            if v.viewer.images.get(pos).map(|o| o.is_none()).unwrap_or(false) {
                                v.viewer.images[pos] = Some(img);
                                dirty = true;
                            }
                        }
                    }
                }

                // Crop preview result for the preview button.
                while let Ok((generation, res)) = crop_res_rx.try_recv() {
                    let mut v = view.borrow_mut();
                    if !v.viewer.open || v.viewer.generation != generation {
                        continue;
                    }
                    match res {
                        Ok(p) => {
                            let w = p.width;
                            let h = p.height;
                            if w > 0 && h > 0 {
                                v.viewer.images = vec![
                                    Some(viewer_image(p.source, w, h)),
                                    Some(viewer_image(p.processed, w, h)),
                                    Some(viewer_image(p.normal, w, h)),
                                ];
                            }
                            dirty = true;
                        }
                        Err(e) => {
                            v.viewer.empty_text = i18n::tf("Ошибка: {e}", &[e.to_string()]);
                            dirty = true;
                        }
                    }
                }

                // Batch processing progress.
                {
                    let mut v = view.borrow_mut();
                    if let Some(rx) = v.nm_events.take() {
                        let mut keep = true;
                        let total = v.nm_states.len();
                        loop {
                            match rx.try_recv() {
                                Ok(NmEvent::Start(i)) => {
                                    if let Some(s) = v.nm_states.get_mut(i) {
                                        *s = 1;
                                    }
                                    v.nm_current = Some(i);
                                    v.nm_status = i18n::tf(
                                        "Обработка: {} из {total}",
                                        &[(i + 1).to_string(), total.to_string()],
                                    );
                                    dirty = true;
                                }
                                Ok(NmEvent::Done(i, res)) => {
                                    match res {
                                        Ok(path) => {
                                            // Fresh result: drop the cached split so
                                            // the card recomposes with the new file.
                                            if let Some(height) = state_poll.borrow().height_maps.get(i) {
                                                nm_split.borrow_mut().remove(height);
                                            }
                                            if let Some(s) = v.nm_states.get_mut(i) {
                                                *s = 2;
                                            }
                                            v.nm_done += 1;
                                            v.nm_last_result = Some(path);
                                        }
                                        Err(e) => {
                                            if let Some(s) = v.nm_states.get_mut(i) {
                                                *s = 3;
                                            }
                                            if let Some(er) = v.nm_errors.get_mut(i) {
                                                *er = e;
                                            }
                                            v.nm_failed += 1;
                                        }
                                    }
                                    v.nm_current = Some(i);
                                    dirty = true;
                                }
                                Ok(NmEvent::AllDone) => {
                                    keep = false;
                                    v.nm_running = false;
                                    let folder = v
                                        .nm_last_result
                                        .as_ref()
                                        .and_then(|p| p.parent())
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default();
                                    v.nm_status = if v.nm_failed == 0 {
                                        i18n::tf(
                                            "Готово: файлов {} → {}",
                                            &[v.nm_done.to_string(), folder.clone()],
                                        )
                                    } else {
                                        i18n::tf(
                                            "Готово: {}, с ошибкой: {} → {}",
                                            &[
                                                v.nm_done.to_string(),
                                                v.nm_failed.to_string(),
                                                folder.clone(),
                                            ],
                                        )
                                    };
                                    dirty = true;
                                    break;
                                }
                                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                    keep = false;
                                    v.nm_running = false;
                                    v.nm_status = i18n::t("Ошибка: поток генерации завершился").into();
                                    dirty = true;
                                    break;
                                }
                            }
                        }
                        if keep {
                            v.nm_events = Some(rx);
                        }
                    }
                }

                if dirty && ui_weak.upgrade().is_some() {
                    refresh();
                }
            },
        );
    }

    refresh();
    ui.run()
}
