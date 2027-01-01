//! Slint adapter. Everything UI-specific lives here; the app itself is in
//! `pbr-app` and `pbr-core`, so swapping Slint for another toolkit means
//! replacing this crate only.

slint::include_modules!();

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use pbr_app::{AppState, ResolvedChannel, ResolvedSource};
use pbr_core::{ChannelMapping, ChannelSource, Extraction, SemanticRole};
use slint::{ModelRc, SharedString};

const ROLE_LABELS: [&str; 11] = [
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
    "Не распознано",
];

const EXTRACTS: [Extraction; 5] = [
    Extraction::R,
    Extraction::G,
    Extraction::B,
    Extraction::A,
    Extraction::Luminance,
];
const EXTRACT_LABELS: [&str; 5] = ["Красный", "Зелёный", "Синий", "Альфа", "Яркость"];

const KIND_LABELS: [&str; 4] = ["Пусто", "Константа 0.0", "Константа 1.0", "Роль текстуры"];

fn role_label(role: SemanticRole) -> &'static str {
    match role {
        SemanticRole::BaseColor => ROLE_LABELS[0],
        SemanticRole::AmbientOcclusion => ROLE_LABELS[1],
        SemanticRole::Roughness => ROLE_LABELS[2],
        SemanticRole::Metallic => ROLE_LABELS[3],
        SemanticRole::Specular => ROLE_LABELS[4],
        SemanticRole::Glossiness => ROLE_LABELS[5],
        SemanticRole::Height => ROLE_LABELS[6],
        SemanticRole::Normal => ROLE_LABELS[7],
        SemanticRole::Opacity => ROLE_LABELS[8],
        SemanticRole::Emissive => ROLE_LABELS[9],
        SemanticRole::Unknown => ROLE_LABELS[10],
    }
}

fn role_from_combo(index: i32) -> SemanticRole {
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

fn extract_label(e: Extraction) -> &'static str {
    EXTRACT_LABELS[EXTRACTS.iter().position(|x| *x == e).unwrap_or(4)]
}

fn extract_index(e: Extraction) -> i32 {
    EXTRACTS.iter().position(|x| *x == e).unwrap_or(4) as i32
}

fn settings_dir() -> PathBuf {
    match std::env::var("APPDATA") {
        Ok(dir) => PathBuf::from(dir).join("PBR Tools"),
        Err(_) => PathBuf::from(".pbr-tools-settings"),
    }
}

#[derive(Default)]
struct ViewState {
    selected_texture: i32,
    edit_channel: usize,
    status: String,
}

fn describe_channel(
    ch: &ResolvedChannel,
    state: &AppState,
) -> (String, String) {
    match &ch.source {
        ResolvedSource::Unbound => (
            "не задан".to_string(),
            "канал заполняется нулями".to_string(),
        ),
        ResolvedSource::Constant(v) => (
            format!("константа {:.1}", v),
            "постоянное значение".to_string(),
        ),
        ResolvedSource::Texture { texture, role } => {
            let file = state
                .textures
                .get(*texture)
                .map(|t| t.file_name())
                .unwrap_or_default();
            let mut detail = format!("{} · {}", file, extract_label(ch.extract));
            if ch.invert {
                detail.push_str(" · инверсия");
            }
            (role_label(*role).to_string(), detail)
        }
    }
}

fn kind_index(mapping: &ChannelMapping) -> i32 {
    match &mapping.source {
        ChannelSource::Unbound => 0,
        ChannelSource::Constant { value } => {
            if *value >= 0.5 {
                2
            } else {
                1
            }
        }
        ChannelSource::Role { .. } => 3,
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = MainWindow::new()?;
    let state = Rc::new(RefCell::new(AppState::new()));
    let view = Rc::new(RefCell::new(ViewState::default()));
    let settings = settings_dir();
    let _ = state.borrow_mut().load_settings(&settings);

    let refresh: Rc<dyn Fn()> = Rc::new({
        let ui_weak = ui.as_weak();
        let state = state.clone();
        let view = view.clone();
        move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let state = state.borrow();
            let view = view.borrow();

            // Textures
            let textures: Vec<TextureRow> = state
                .textures
                .iter()
                .map(|t| {
                    let confidence = if t.role == SemanticRole::Unknown {
                        "роль не распознана — выберите вручную".to_string()
                    } else if t.manual {
                        "роль задана вручную".to_string()
                    } else {
                        format!("уверенность {:.0}%", t.confidence * 100.0)
                    };
                    TextureRow {
                        name: t.file_name().into(),
                        role_text: role_label(t.role).into(),
                        confidence_text: confidence.into(),
                    }
                })
                .collect();
            ui.set_textures(ModelRc::from(textures.as_slice()));

            // Presets
            let presets: Vec<SharedString> = state
                .presets
                .iter()
                .map(|p| SharedString::from(p.name.as_str()))
                .collect();
            ui.set_presets(ModelRc::from(presets.as_slice()));
            ui.set_current_preset(state.active_preset as i32);
            if let Some(preset) = state.presets.get(state.active_preset) {
                ui.set_preset_description(preset.description.as_str().into());
            }

            // Static combo models
            ui.set_roles(ModelRc::from(
                ROLE_LABELS
                    .iter()
                    .map(|s| SharedString::from(*s))
                    .collect::<Vec<_>>()
                    .as_slice(),
            ));
            ui.set_extracts(ModelRc::from(
                EXTRACT_LABELS
                    .iter()
                    .map(|s| SharedString::from(*s))
                    .collect::<Vec<_>>()
                    .as_slice(),
            ));
            ui.set_kinds(ModelRc::from(
                KIND_LABELS
                    .iter()
                    .map(|s| SharedString::from(*s))
                    .collect::<Vec<_>>()
                    .as_slice(),
            ));

            // Selected texture
            let selected_ok = view.selected_texture >= 0
                && (view.selected_texture as usize) < state.textures.len();
            let selected_texture = if selected_ok {
                view.selected_texture
            } else {
                -1
            };
            ui.set_selected_texture(selected_texture);
            ui.set_has_selection(selected_ok);
            if selected_ok {
                let tex = &state.textures[selected_texture as usize];
                ui.set_selected_role_text(role_label(tex.role).into());
                let combo = if tex.role == SemanticRole::Unknown {
                    ROLE_LABELS.len() as i32 - 1
                } else {
                    role_to_combo(tex.role)
                };
                ui.set_selected_role_index(combo);
            }

            // Channels from the current plan
            let plan = state.build_plan().ok();
            let edit_channel = view.edit_channel.min(3);
            const CHANNEL_LETTERS: [&str; 4] = ["R", "G", "B", "A"];
            let channels: Vec<ChannelRow> = (0..4)
                .map(|idx| {
                    let (title, detail) = match &plan {
                        Some(p) => describe_channel(&p.channels[idx], &state),
                        None => ("—".to_string(), String::new()),
                    };
                    ChannelRow {
                        letter: CHANNEL_LETTERS[idx].into(),
                        title: title.into(),
                        detail: detail.into(),
                    }
                })
                .collect();
            ui.set_channels(ModelRc::from(channels.as_slice()));
            ui.set_edit_channel(edit_channel as i32);

            // Preset editor for the selected channel
            if let Some(preset) = state.presets.get(state.active_preset) {
                let mapping = preset.channels.get(edit_channel);
                ui.set_edit_kind(kind_index(mapping));
                let role = match &mapping.source {
                    ChannelSource::Role { role } => *role,
                    _ => SemanticRole::Roughness,
                };
                ui.set_edit_role(role_to_combo(role));
                ui.set_edit_extract(extract_index(mapping.extract));
                ui.set_edit_invert(mapping.invert);
            }

            // Output
            ui.set_output_path(
                plan.as_ref()
                    .and_then(|p| p.output_path.as_ref())
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
                    .into(),
            );
            let ready = plan
                .as_ref()
                .map(|p| p.is_ready())
                .unwrap_or(false);
            ui.set_can_combine(ready && !state.textures.is_empty());
            ui.set_status(view.status.as_str().into());
        }
    });

    // ---- callbacks ----

    ui.on_add_files({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move || {
            if let Some(paths) = rfd::FileDialog::new()
                .add_filter(
                    "Текстуры",
                    &["png", "jpg", "jpeg", "tga", "tif", "tiff", "bmp"],
                )
                .pick_files()
            {
                let added = state.borrow_mut().add_files(paths);
                {
                    let mut v = view.borrow_mut();
                    v.selected_texture = added.first().map(|i| *i as i32).unwrap_or(-1);
                    v.status = format!("Добавлено файлов: {}", added.len());
                }
                refresh();
            }
        }
    });

    ui.on_clear_textures({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move || {
            state.borrow_mut().clear_textures();
            view.borrow_mut().selected_texture = -1;
            view.borrow_mut().status = "Список текстур очищен".to_string();
            refresh();
        }
    });

    ui.on_remove_selected({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move || {
            let idx = view.borrow().selected_texture;
            if idx >= 0 {
                state.borrow_mut().remove_texture(idx as usize);
                view.borrow_mut().selected_texture = -1;
            }
            refresh();
        }
    });

    ui.on_select_texture({
        let view = view.clone();
        let refresh = refresh.clone();
        move |index| {
            view.borrow_mut().selected_texture = index;
            refresh();
        }
    });

    ui.on_set_role({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let combo = ROLE_LABELS
                .iter()
                .position(|l| *l == value.as_str())
                .map(|i| i as i32)
                .unwrap_or(ROLE_LABELS.len() as i32 - 1);
            let idx = view.borrow().selected_texture;
            if idx >= 0 {
                state
                    .borrow_mut()
                    .set_texture_role(idx as usize, role_from_combo(combo));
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
                .position(|p| p.name == value.as_str());
            if let Some(index) = index {
                let _ = state.borrow_mut().select_preset(index);
            }
            refresh();
        }
    });

    ui.on_select_channel({
        let view = view.clone();
        let refresh = refresh.clone();
        move |index| {
            view.borrow_mut().edit_channel = (index.max(0) as usize).min(3);
            refresh();
        }
    });

    ui.on_set_channel_kind({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let kind = KIND_LABELS
                .iter()
                .position(|l| *l == value.as_str())
                .map(|i| i as i32)
                .unwrap_or(0);
            let edit = view.borrow().edit_channel;
            {
                let mut st = state.borrow_mut();
                let active = st.active_preset;
                if let Some(preset) = st.presets.get_mut(active) {
                    let mapping = preset.channels.get_mut(edit);
                    match kind {
                        0 => mapping.source = ChannelSource::Unbound,
                        1 => mapping.source = ChannelSource::Constant { value: 0.0 },
                        2 => mapping.source = ChannelSource::Constant { value: 1.0 },
                        _ => {
                            if !matches!(mapping.source, ChannelSource::Role { .. }) {
                                mapping.source =
                                    ChannelSource::Role { role: SemanticRole::Roughness };
                            }
                        }
                    }
                }
            }
            refresh();
        }
    });

    ui.on_set_channel_role({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let combo = ROLE_LABELS
                .iter()
                .position(|l| *l == value.as_str())
                .map(|i| i as i32)
                .unwrap_or(0);
            let edit = view.borrow().edit_channel;
            {
                let mut st = state.borrow_mut();
                let active = st.active_preset;
                if let Some(preset) = st.presets.get_mut(active) {
                    preset.channels.get_mut(edit).source = ChannelSource::Role {
                        role: role_from_combo(combo),
                    };
                }
            }
            refresh();
        }
    });

    ui.on_set_channel_extract({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move |value: SharedString| {
            let combo = EXTRACT_LABELS
                .iter()
                .position(|l| *l == value.as_str())
                .map(|i| i as i32)
                .unwrap_or(4);
            let edit = view.borrow().edit_channel;
            {
                let mut st = state.borrow_mut();
                let active = st.active_preset;
                if let Some(preset) = st.presets.get_mut(active) {
                    preset.channels.get_mut(edit).extract =
                        EXTRACTS.get(combo.max(0) as usize).copied().unwrap_or(Extraction::Luminance);
                }
            }
            refresh();
        }
    });

    ui.on_set_channel_invert({
        let view = view.clone();
        let state = state.clone();
        let refresh = refresh.clone();
        move |invert| {
            let edit = view.borrow().edit_channel;
            {
                let mut st = state.borrow_mut();
                let active = st.active_preset;
                if let Some(preset) = st.presets.get_mut(active) {
                    preset.channels.get_mut(edit).invert = invert;
                }
            }
            refresh();
        }
    });

    ui.on_save_preset({
        let view = view.clone();
        let ui_weak = ui.as_weak();
        let state = state.clone();
        let refresh = refresh.clone();
        move |name| {
            let name = name.trim().to_string();
            if name.is_empty() {
                return;
            }
            {
                let mut st = state.borrow_mut();
                if let Some(active) = st.presets.get(st.active_preset).cloned() {
                    let mut copy = active;
                    copy.name = name.clone();
                    copy.builtin = false;
                    st.add_preset(copy);
                    if let Err(e) = st.save_settings(&settings) {
                        view.borrow_mut().status = format!("Не удалось сохранить настройки: {e}");
                    } else {
                        view.borrow_mut().status = format!("Пресет «{name}» сохранён");
                    }
                }
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_preset_name("".into());
            }
            refresh();
        }
    });

    ui.on_combine({
        let view = view.clone();
        let state = state.clone();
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
                Ok(path) => format!("Готово: {path}"),
                Err(e) => format!("Ошибка: {e}"),
            };
            refresh();
        }
    });

    refresh();
    ui.run()
}
