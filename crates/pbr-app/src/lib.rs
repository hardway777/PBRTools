//! Application layer: what the program *does*, with no knowledge of how it is
//! drawn. A UI adapter (Slint, egui, Tauri, CLI) only:
//! 1. holds an [`AppState`],
//! 2. calls its methods in response to user actions,
//! 3. renders the returned data.
//!
//! Replacing the UI means writing another adapter crate and nothing else.
//!
//! Model: the output has four channel slots (R, G, B, A). Each slot may hold
//! an assigned texture file; the active preset describes how every output
//! channel is built (texture role / constant / empty, extraction, inversion).
//! Presets stay generic (roles, not file names); files live in the slots for
//! the current session.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use pbr_core::{
    ChannelSource, Extraction, NormalMapParams, NormalPreset, OutputFormat, PackError,
    Plane, Preset, RecognitionResult, Recognizer, RuleSet, SemanticRole, center_crop,
    combine_planes, height_to_rgba, load_height, load_rgba, normal_map, preprocess, save_plane,
    save_rgba,
};

pub const CHANNEL_COUNT: usize = 4;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Pack(#[from] PackError),
    #[error("no textures assigned")]
    NoTextures,
    #[error("preset #{0} does not exist")]
    BadPreset(usize),
    #[error("missing texture for channel(s): {0}")]
    MissingChannels(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid rules: {0}")]
    Rules(String),
    #[error("invalid channel #{0}")]
    BadChannel(usize),
    #[error("no height map selected")]
    NoHeightMap,
}

/// A texture assigned to one output channel.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelSlot {
    pub path: Option<PathBuf>,
    /// Role guessed from the file name (or [`SemanticRole::Unknown`]).
    pub role: SemanticRole,
    /// Confidence of the automatic guess.
    pub confidence: f64,
    /// True when the file's role is the inverse of the channel's required
    /// role (Glossiness ↔ Roughness) and must be flipped to match.
    pub auto_invert: bool,
}

impl Default for ChannelSlot {
    fn default() -> Self {
        Self {
            path: None,
            role: SemanticRole::Unknown,
            confidence: 0.0,
            auto_invert: false,
        }
    }
}

impl ChannelSlot {
    pub fn is_empty(&self) -> bool {
        self.path.is_none()
    }

    pub fn file_name(&self) -> Option<String> {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
    }
}

/// Where a resolved output channel takes its data from.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedSource {
    Unbound,
    Constant(f32),
    Texture {
        /// Channel slot holding the file.
        channel: usize,
        /// Recognized role of that file.
        role: SemanticRole,
    },
}

/// One output channel after binding the preset to the assigned files.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedChannel {
    pub source: ResolvedSource,
    pub extract: Extraction,
    /// Final inversion flag (preset's `invert` XOR auto-inversion).
    pub invert: bool,
}

/// How the active preset maps onto the currently assigned textures.
#[derive(Debug, Clone, PartialEq)]
pub struct PackPlan {
    pub preset_index: usize,
    pub channels: [ResolvedChannel; 4],
    /// Roles required by the preset whose channel has no texture assigned.
    pub missing_roles: Vec<SemanticRole>,
    pub output_path: Option<PathBuf>,
}

impl PackPlan {
    pub fn is_ready(&self) -> bool {
        self.missing_roles.is_empty() && self.output_path.is_some()
    }
}

/// Result of dropping several files onto the window.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AutoAssignResult {
    /// (channel index, file) pairs that were placed.
    pub assigned: Vec<(usize, PathBuf)>,
    /// Files that could not be matched to any channel of the active preset.
    pub unplaced: Vec<PathBuf>,
}

/// Result of a quick crop preview: source height, processed height and the
/// resulting normal map, all as RGBA8 buffers of the same size with the same
/// crop dimensions.
#[derive(Debug, Clone)]
pub struct NormalPreview {
    pub width: u32,
    pub height: u32,
    pub source: Vec<u8>,
    pub processed: Vec<u8>,
    pub normal: Vec<u8>,
}

/// Generate a quick preview from the center crop (`side` × `side` at most) of
/// a height map: the raw crop, the crop after pre-processing and its normal map.
pub fn render_crop_preview(
    height_path: &Path,
    params: &NormalMapParams,
    side: u32,
) -> Result<NormalPreview, AppError> {
    let field = load_height(height_path)?;
    let crop = center_crop(&field, side.max(1));
    let processed = preprocess(&crop, params);
    let normal = normal_map(&crop, params);
    Ok(NormalPreview {
        width: crop.width,
        height: crop.height,
        source: height_to_rgba(&crop).into_raw(),
        processed: height_to_rgba(&processed).into_raw(),
        normal: normal.into_raw(),
    })
}

/// Interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Ru,
    En,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Language::Ru => "ru",
            Language::En => "en",
        }
    }

    pub fn from_code(code: &str) -> Language {
        match code.trim().to_ascii_lowercase().as_str() {
            "en" | "english" | "англ" | "английский" => Language::En,
            _ => Language::Ru,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct PersistedState {
    #[serde(default)]
    output_dir: Option<PathBuf>,
    /// Legacy single height map (older state files); migrated into
    /// `height_maps` on load.
    #[serde(default)]
    height_map: Option<PathBuf>,
    #[serde(default)]
    height_maps: Vec<PathBuf>,
    #[serde(default)]
    normal_params: NormalMapParams,
    #[serde(default)]
    active_normal_preset: usize,
    #[serde(default)]
    language: Language,
}

/// Render a normal map from a height-map file and save it as PNG.
/// Free function so it can run on a worker thread without `AppState`.
pub fn render_normal_map(
    height_path: &Path,
    params: &NormalMapParams,
    output_path: &Path,
) -> Result<PathBuf, AppError> {
    let field = load_height(height_path)?;
    let img = normal_map(&field, params);
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    // PNG keeps the result lossless (and the alpha channel intact).
    save_rgba(&img, output_path, OutputFormat::Png)?;
    Ok(output_path.to_path_buf())
}

fn inverse_role(role: SemanticRole) -> Option<SemanticRole> {
    match role {
        SemanticRole::Roughness => Some(SemanticRole::Glossiness),
        SemanticRole::Glossiness => Some(SemanticRole::Roughness),
        _ => None,
    }
}

/// File-name suffix used when unpacking a channel of this role
/// (e.g. Roughness channel → `<name>_Roughness.png`).
pub fn role_suffix(role: SemanticRole) -> &'static str {
    match role {
        SemanticRole::BaseColor => "BaseColor",
        SemanticRole::AmbientOcclusion => "AO",
        SemanticRole::Roughness => "Roughness",
        SemanticRole::Metallic => "Metallic",
        SemanticRole::Specular => "Specular",
        SemanticRole::Glossiness => "Glossiness",
        SemanticRole::Height => "Height",
        SemanticRole::Normal => "Normal",
        SemanticRole::Opacity => "Opacity",
        SemanticRole::Emissive => "Emissive",
        SemanticRole::Unknown => "Unknown",
    }
}

const CHANNEL_LETTERS: [&str; CHANNEL_COUNT] = ["R", "G", "B", "A"];

fn file_stem(path: &Path) -> Option<String> {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

/// UI-agnostic application state.
pub struct AppState {
    pub rules: RuleSet,
    pub recognizer: Recognizer,
    pub presets: Vec<Preset>,
    pub active_preset: usize,
    /// Four channel slots: R, G, B, A.
    pub slots: [ChannelSlot; CHANNEL_COUNT],
    /// Custom output folder; `None` = folder of the first assigned texture.
    pub output_dir: Option<PathBuf>,
    /// Height maps queued for normal-map generation (separate from channel
    /// slots), in the order they were added. Duplicates are ignored.
    pub height_maps: Vec<PathBuf>,
    /// Parameters of the normal-map operation.
    pub normal_params: NormalMapParams,
    /// Normal-map presets: builtins first, then custom ones.
    pub normal_presets: Vec<NormalPreset>,
    /// Index of the selected normal-map preset.
    pub active_normal_preset: usize,
    /// Interface language (persisted in state.json).
    pub language: Language,
}

impl AppState {
    pub fn new() -> Self {
        let rules = RuleSet::builtin();
        let recognizer = rules.compile().expect("built-in rules must compile");
        Self {
            rules,
            recognizer,
            presets: Preset::builtins(),
            active_preset: 0,
            slots: std::array::from_fn(|_| ChannelSlot::default()),
            output_dir: None,
            height_maps: Vec::new(),
            normal_params: NormalMapParams::default(),
            normal_presets: NormalPreset::builtins(),
            active_normal_preset: 0,
            language: Language::Ru,
        }
    }

    /// Select a normal-map preset and load its parameters.
    pub fn select_normal_preset(&mut self, index: usize) -> Result<(), AppError> {
        let Some(preset) = self.normal_presets.get(index) else {
            return Err(AppError::BadPreset(index));
        };
        self.active_normal_preset = index;
        self.normal_params = preset.params.sanitized();
        Ok(())
    }

    /// Save the current normal-map parameters as a custom preset. An existing
    /// custom preset with the same name is updated. Returns the preset index.
    pub fn save_normal_preset(&mut self, name: &str) -> Result<usize, AppError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::Rules("имя пресета пустое".into()));
        }
        let params = self.normal_params.sanitized();
        self.normal_params = params.clone();
        if let Some(index) = self
            .normal_presets
            .iter()
            .position(|p| !p.builtin && p.name.eq_ignore_ascii_case(name))
        {
            self.normal_presets[index].name = name.to_string();
            self.normal_presets[index].params = params;
            self.active_normal_preset = index;
            return Ok(index);
        }
        self.normal_presets.push(NormalPreset {
            name: name.to_string(),
            builtin: false,
            params,
        });
        self.active_normal_preset = self.normal_presets.len() - 1;
        Ok(self.active_normal_preset)
    }

    /// Rename the selected custom preset (with the current parameters) to
    /// `name`. Builtin presets cannot be renamed.
    pub fn rename_normal_preset(&mut self, name: &str) -> Result<(), AppError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::Rules("имя пресета пустое".into()));
        }
        let index = self.active_normal_preset;
        let Some(preset) = self.normal_presets.get(index) else {
            return Err(AppError::BadPreset(index));
        };
        if preset.builtin {
            return Err(AppError::Rules("встроенный пресет переименовать нельзя".into()));
        }
        self.normal_params = self.normal_params.sanitized();
        self.normal_presets[index].name = name.to_string();
        self.normal_presets[index].params = self.normal_params.clone();
        Ok(())
    }

    /// Delete the selected custom preset. Returns `Ok(false)` for builtins.
    pub fn remove_normal_preset(&mut self, index: usize) -> Result<bool, AppError> {
        let Some(preset) = self.normal_presets.get(index) else {
            return Err(AppError::BadPreset(index));
        };
        if preset.builtin {
            return Ok(false);
        }
        self.normal_presets.remove(index);
        // Fall back to the first builtin preset.
        self.active_normal_preset = index.min(self.normal_presets.len() - 1);
        let active = self.active_normal_preset;
        self.select_normal_preset(active)?;
        Ok(true)
    }

    /// Switch the interface language.
    pub fn set_language(&mut self, language: Language) {
        self.language = language;
    }

    /// Set the upper limit of the strength slider; the current strength is
    /// clamped to it.
    pub fn set_normal_strength_max(&mut self, value: f32) {
        self.normal_params.strength_max = value;
        self.normal_params = self.normal_params.sanitized();
    }

    /// Add height maps to the normal-map queue. Paths already present in the
    /// queue (or repeated within `paths`) are skipped. Returns the files that
    /// were actually added.
    pub fn add_height_maps<I, P>(&mut self, paths: I) -> Vec<PathBuf>
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        let mut added = Vec::new();
        for path in paths {
            let path: PathBuf = path.into();
            let key = path_key(&path);
            if self.height_maps.iter().any(|p| path_key(p) == key) {
                continue;
            }
            self.height_maps.push(path.clone());
            added.push(path);
        }
        added
    }

    /// Remove one height map from the queue by index.
    pub fn remove_height_map(&mut self, index: usize) {
        if index < self.height_maps.len() {
            self.height_maps.remove(index);
        }
    }

    pub fn clear_height_maps(&mut self) {
        self.height_maps.clear();
    }

    /// Where the normal map for `height` is written: the custom output folder
    /// if set, otherwise next to the height map.
    pub fn normal_output_path_for(&self, height: &Path) -> Option<PathBuf> {
        let stem = file_stem(height)?;
        let dir = match &self.output_dir {
            Some(dir) => dir.clone(),
            None => height.parent()?.to_path_buf(),
        };
        Some(dir.join(format!("{stem}_Normal.png")))
    }

    pub fn has_normal_input(&self) -> bool {
        !self.height_maps.is_empty()
    }

    pub fn active_preset(&self) -> Option<&Preset> {
        self.presets.get(self.active_preset)
    }

    /// Role a channel expects according to the active preset's text-to-file
    /// auto-matching (only for channels whose source is a texture role).
    pub fn expected_role(&self, channel: usize) -> Option<SemanticRole> {
        match &self.active_preset()?.channels.get(channel).source {
            ChannelSource::Role { role } => Some(*role),
            _ => None,
        }
    }

    fn fallback_role(channel: usize) -> SemanticRole {
        if channel == 3 {
            SemanticRole::Opacity
        } else {
            SemanticRole::Roughness
        }
    }

    /// Replace recognition rules (from settings). Assigned files keep their
    /// paths, their guessed roles are refreshed.
    pub fn set_rules(&mut self, rules: RuleSet) -> Result<(), AppError> {
        let recognizer = rules
            .compile()
            .map_err(|e| AppError::Rules(e.to_string()))?;
        self.rules = rules;
        self.recognizer = recognizer;
        for channel in 0..CHANNEL_COUNT {
            if let Some(path) = self.slots[channel].path.clone() {
                let result = self.recognizer.classify(&file_name_of(&path));
                self.slots[channel].role = result.role;
                self.slots[channel].confidence = result.confidence;
            }
            self.recompute_auto_invert(channel);
        }
        Ok(())
    }

    pub fn classify_name(&self, file_name: &str) -> RecognitionResult {
        self.recognizer.classify(file_name)
    }

    fn recompute_auto_invert(&mut self, channel: usize) {
        let Some(expected) = self.expected_role(channel) else {
            self.slots[channel].auto_invert = false;
            return;
        };
        let detected = self.slots[channel].role;
        self.slots[channel].auto_invert = inverse_role(expected).is_some_and(|inv| inv == detected);
    }

    /// Assign a file directly to a channel (dialog "+", cross-drop on a card).
    /// Switches the channel source to a texture role if it was a constant or
    /// empty. For presets where several channels want the same role (e.g.
    /// Base Color across R, G and B), the same file fills the other empty
    /// channels with that role as well.
    pub fn assign_file(&mut self, channel: usize, path: impl Into<PathBuf>) -> Result<RecognitionResult, AppError> {
        if channel >= CHANNEL_COUNT {
            return Err(AppError::BadChannel(channel));
        }
        let path = path.into();
        let result = self.recognizer.classify(&file_name_of(&path));
        self.slots[channel] = ChannelSlot {
            path: Some(path.clone()),
            role: result.role,
            confidence: result.confidence,
            auto_invert: false,
        };

        // Make sure the channel actually reads a texture.
        let active = self.active_preset;
        let mut spread_role = None;
        if let Some(preset) = self.presets.get_mut(active) {
            let mapping = preset.channels.get_mut(channel);
            let role = match mapping.source {
                ChannelSource::Role { role } => role,
                _ => {
                    let role = if result.role != SemanticRole::Unknown {
                        result.role
                    } else {
                        Self::fallback_role(channel)
                    };
                    mapping.source = ChannelSource::Role { role };
                    role
                }
            };
            spread_role = Some(role);
        }

        // Fill sibling channels that expect the same role and are still empty.
        if let Some(role) = spread_role {
            for other in 0..CHANNEL_COUNT {
                if other == channel || !self.slots[other].is_empty() {
                    continue;
                }
                let wants_same = matches!(
                    self.presets
                        .get(self.active_preset)
                        .map(|p| &p.channels.get(other).source),
                    Some(ChannelSource::Role { role: r }) if *r == role
                );
                if wants_same {
                    self.slots[other] = ChannelSlot {
                        path: Some(path.clone()),
                        role: result.role,
                        confidence: result.confidence,
                        auto_invert: false,
                    };
                }
            }
        } else {
            // Preset was somehow missing; keep a sane default.
        }

        for idx in 0..CHANNEL_COUNT {
            self.recompute_auto_invert(idx);
        }
        Ok(result)
    }

    /// Remove the texture from a channel.
    pub fn clear_channel(&mut self, channel: usize) {
        if channel < CHANNEL_COUNT {
            self.slots[channel] = ChannelSlot::default();
        }
    }

    pub fn clear_all_channels(&mut self) {
        for channel in 0..CHANNEL_COUNT {
            self.slots[channel] = ChannelSlot::default();
        }
    }

    /// Distribute a dropped batch of files across channels by recognized roles
    /// (window-level drag & drop). Uses the active preset's expected roles;
    /// also understands Glossiness ↔ Roughness. For duplicate required roles
    /// (Base Color in R, G, B) the first slot gets the file and assign_file's
    /// spreading fills the rest.
    pub fn assign_files_auto<I, P>(&mut self, paths: I) -> AutoAssignResult
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        let mut result = AutoAssignResult::default();
        for path in paths {
            let path = path.into();
            let detected = self.recognizer.classify(&file_name_of(&path)).role;

            // 1. Exact role match, preferring empty slots.
            let mut target = (0..CHANNEL_COUNT)
                .filter(|&c| self.slots[c].is_empty())
                .find(|&c| self.expected_role(c) == Some(detected));
            let exact = target.is_some();
            if target.is_none() {
                target = (0..CHANNEL_COUNT).find(|&c| self.expected_role(c) == Some(detected));
            }
            // 2. Inverse role match (Glossiness for Roughness and vice versa).
            if target.is_none() {
                if let Some(inv) = inverse_role(detected) {
                    target = (0..CHANNEL_COUNT)
                        .filter(|&c| self.slots[c].is_empty())
                        .find(|&c| self.expected_role(c) == Some(inv));
                    if target.is_none() {
                        target = (0..CHANNEL_COUNT).find(|&c| self.expected_role(c) == Some(inv));
                    }
                }
            }
            // 3. Unknown role and exactly one empty texture channel: use it.
            if target.is_none() && detected == SemanticRole::Unknown {
                let empty: Vec<usize> = (0..CHANNEL_COUNT)
                    .filter(|&c| self.slots[c].is_empty() && self.expected_role(c).is_some())
                    .collect();
                if empty.len() == 1 {
                    target = Some(empty[0]);
                }
            }

            let _ = exact;
            match target {
                Some(channel) => {
                    let _ = self.assign_file(channel, path.clone());
                    result.assigned.push((channel, path));
                }
                None => result.unplaced.push(path),
            }
        }
        result
    }

    /// Manually override the role of the texture assigned to a channel.
    pub fn set_slot_role(&mut self, channel: usize, role: SemanticRole) {
        if channel < CHANNEL_COUNT && role != SemanticRole::Unknown {
            self.slots[channel].role = role;
            self.recompute_auto_invert(channel);
        }
    }

    pub fn select_preset(&mut self, index: usize) -> Result<(), AppError> {
        if index >= self.presets.len() {
            return Err(AppError::BadPreset(index));
        }
        self.active_preset = index;
        for channel in 0..CHANNEL_COUNT {
            self.recompute_auto_invert(channel);
        }
        Ok(())
    }

    pub fn add_preset(&mut self, preset: Preset) {
        self.presets.push(preset);
        self.active_preset = self.presets.len() - 1;
        for channel in 0..CHANNEL_COUNT {
            self.recompute_auto_invert(channel);
        }
    }

    /// Delete a custom preset. Built-in presets are protected and left as is.
    pub fn remove_preset(&mut self, index: usize) -> Result<bool, AppError> {
        if index >= self.presets.len() {
            return Err(AppError::BadPreset(index));
        }
        if self.presets[index].builtin {
            return Ok(false);
        }
        self.presets.remove(index);
        if self.active_preset >= self.presets.len() {
            self.active_preset = self.presets.len().saturating_sub(1);
        } else if self.active_preset > index {
            self.active_preset -= 1;
        }
        for channel in 0..CHANNEL_COUNT {
            self.recompute_auto_invert(channel);
        }
        Ok(true)
    }

    /// Change a channel's source kind by index: 0 = empty, 1 = constant 0.0,
    /// 2 = constant 1.0, 3 = texture role (keeps the previous role if any).
    pub fn set_channel_kind(&mut self, channel: usize, kind: usize) -> Result<(), AppError> {
        if channel >= CHANNEL_COUNT {
            return Err(AppError::BadChannel(channel));
        }
        let active = self.active_preset;
        let detected = self.slots[channel].role;
        let Some(preset) = self.presets.get_mut(active) else {
            return Err(AppError::BadPreset(active));
        };
        let mapping = preset.channels.get_mut(channel);
        match kind {
            0 => mapping.source = ChannelSource::Unbound,
            1 => mapping.source = ChannelSource::Constant { value: 0.0 },
            2 => mapping.source = ChannelSource::Constant { value: 1.0 },
            _ => {
                if !matches!(mapping.source, ChannelSource::Role { .. }) {
                    let role = if detected != SemanticRole::Unknown {
                        detected
                    } else {
                        Self::fallback_role(channel)
                    };
                    mapping.source = ChannelSource::Role { role };
                }
            }
        }
        self.recompute_auto_invert(channel);
        Ok(())
    }

    pub fn set_channel_role(&mut self, channel: usize, role: SemanticRole) -> Result<(), AppError> {
        if channel >= CHANNEL_COUNT {
            return Err(AppError::BadChannel(channel));
        }
        let active = self.active_preset;
        let Some(preset) = self.presets.get_mut(active) else {
            return Err(AppError::BadPreset(active));
        };
        preset.channels.get_mut(channel).source = ChannelSource::Role { role };
        self.recompute_auto_invert(channel);
        Ok(())
    }

    pub fn set_channel_extract(&mut self, channel: usize, extract: Extraction) -> Result<(), AppError> {
        if channel >= CHANNEL_COUNT {
            return Err(AppError::BadChannel(channel));
        }
        let active = self.active_preset;
        let Some(preset) = self.presets.get_mut(active) else {
            return Err(AppError::BadPreset(active));
        };
        preset.channels.get_mut(channel).extract = extract;
        Ok(())
    }

    pub fn set_channel_invert(&mut self, channel: usize, invert: bool) -> Result<(), AppError> {
        if channel >= CHANNEL_COUNT {
            return Err(AppError::BadChannel(channel));
        }
        let active = self.active_preset;
        let Some(preset) = self.presets.get_mut(active) else {
            return Err(AppError::BadPreset(active));
        };
        preset.channels.get_mut(channel).invert = invert;
        Ok(())
    }

    /// Folder where the result is written; `None` = folder of the first
    /// assigned texture.
    pub fn set_output_dir(&mut self, dir: Option<PathBuf>) {
        self.output_dir = dir;
    }

    /// Folder actually used for output right now.
    pub fn output_folder(&self) -> Option<PathBuf> {
        if let Some(dir) = &self.output_dir {
            return Some(dir.clone());
        }
        self.slots
            .iter()
            .find_map(|s| s.path.as_ref())
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
    }

    /// Default output path: `<folder>/<first texture stem><suffix>.<ext>`.
    pub fn default_output_path(&self, preset: &Preset) -> Option<PathBuf> {
        let stem = self
            .slots
            .iter()
            .find_map(|s| s.path.as_ref())
            .and_then(|p| file_stem(p))?;
        let dir = self.output_folder()?;
        Some(dir.join(format!(
            "{}{}.{}",
            stem,
            preset.output.suffix,
            preset.output.format.extension()
        )))
    }

    /// Resolve the active preset against the assigned textures.
    pub fn build_plan(&self) -> Result<PackPlan, AppError> {
        let Some(preset) = self.active_preset() else {
            return Err(AppError::BadPreset(self.active_preset));
        };
        let mut channels: Vec<ResolvedChannel> = Vec::with_capacity(CHANNEL_COUNT);
        let mut missing = Vec::new();

        for idx in 0..CHANNEL_COUNT {
            let mapping = preset.channels.get(idx);
            let slot = &self.slots[idx];
            let resolved = match &mapping.source {
                ChannelSource::Unbound => ResolvedChannel {
                    source: ResolvedSource::Unbound,
                    extract: mapping.extract,
                    invert: mapping.invert,
                },
                ChannelSource::Constant { value } => ResolvedChannel {
                    source: ResolvedSource::Constant(*value),
                    extract: mapping.extract,
                    invert: mapping.invert,
                },
                ChannelSource::Role { role } => match &slot.path {
                    Some(_) => ResolvedChannel {
                        source: ResolvedSource::Texture {
                            channel: idx,
                            role: slot.role,
                        },
                        extract: mapping.extract,
                        invert: mapping.invert ^ slot.auto_invert,
                    },
                    None => {
                        if !missing.contains(role) {
                            missing.push(*role);
                        }
                        ResolvedChannel {
                            source: ResolvedSource::Unbound,
                            extract: mapping.extract,
                            invert: mapping.invert,
                        }
                    }
                },
            };
            channels.push(resolved);
        }

        let channels: [ResolvedChannel; 4] = channels.try_into().expect("exactly 4 channels");
        Ok(PackPlan {
            preset_index: self.active_preset,
            channels,
            missing_roles: missing,
            output_path: self.default_output_path(preset),
        })
    }

    /// Execute the active preset and write the result to `output_path`.
    /// Returns the path written.
    pub fn execute_to(&self, output_path: &Path) -> Result<PathBuf, AppError> {
        if self.slots.iter().all(|s| s.is_empty()) {
            return Err(AppError::NoTextures);
        }
        let plan = self.build_plan()?;
        if !plan.missing_roles.is_empty() {
            let list = plan
                .missing_roles
                .iter()
                .map(|r| r.name().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(AppError::MissingChannels(list));
        }

        let mut cache: HashMap<usize, image::RgbaImage> = HashMap::new();
        let mut size: Option<(u32, u32)> = None;
        for ch in &plan.channels {
            if let ResolvedSource::Texture { channel, .. } = ch.source {
                if !cache.contains_key(&channel) {
                    let path = self.slots[channel]
                        .path
                        .as_ref()
                        .ok_or(AppError::NoTextures)?;
                    let img = load_rgba(path)?;
                    size = Some(img.dimensions());
                    cache.insert(channel, img);
                }
            }
        }
        let (w, h) = size.ok_or(AppError::NoTextures)?;

        let mut planes: Vec<Plane> = Vec::with_capacity(CHANNEL_COUNT);
        for ch in &plan.channels {
            let plane = match &ch.source {
                ResolvedSource::Unbound => Plane::constant(w, h, 0),
                ResolvedSource::Constant(v) => {
                    Plane::constant(w, h, (v.clamp(0.0, 1.0) * 255.0).round() as u8)
                }
                ResolvedSource::Texture { channel, .. } => {
                    let img = &cache[channel];
                    if img.dimensions() != (w, h) {
                        return Err(PackError::SizeMismatch {
                            expected_width: w,
                            expected_height: h,
                            got_width: img.width(),
                            got_height: img.height(),
                        }
                        .into());
                    }
                    Plane::from_rgba(img, ch.extract, ch.invert)
                }
            };
            planes.push(plane);
        }

        let combined = combine_planes(&planes[0], &planes[1], &planes[2], &planes[3])?;
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let format = self.presets[self.active_preset].output.format;
        save_rgba(&combined, output_path, format)?;
        Ok(output_path.to_path_buf())
    }

    /// True when at least one channel has both a role and an assigned texture,
    /// i.e. [`AppState::unpack`] has something to write.
    pub fn has_unpackable(&self) -> bool {
        (0..CHANNEL_COUNT).any(|channel| {
            self.expected_role(channel).is_some() && self.slots[channel].path.is_some()
        })
    }

    /// Unpack: for every channel that has a role and an assigned texture,
    /// extract the chosen channel (with inversion, including Glossiness auto-
    /// inversion) and write it as a separate 8-bit grayscale file named
    /// `<source stem>_<RoleSuffix>.<ext>` into the output folder.
    ///
    /// The same source texture may be placed in several channels: each channel
    /// then produces its own file according to its role and extraction.
    pub fn unpack(&self) -> Result<Vec<PathBuf>, AppError> {
        let folder = self.output_folder().ok_or(AppError::NoTextures)?;
        let Some(preset) = self.active_preset() else {
            return Err(AppError::BadPreset(self.active_preset));
        };
        let format = preset.output.format;

        let mut cache: HashMap<usize, image::RgbaImage> = HashMap::new();
        let mut written: HashSet<PathBuf> = HashSet::new();
        let mut outputs = Vec::new();
        std::fs::create_dir_all(&folder)?;

        for channel in 0..CHANNEL_COUNT {
            let mapping = preset.channels.get(channel).clone();
            let ChannelSource::Role { role } = mapping.source else {
                continue;
            };
            let Some(path) = self.slots[channel].path.clone() else {
                continue;
            };
            if !cache.contains_key(&channel) {
                let img = load_rgba(&path)?;
                cache.insert(channel, img);
            }
            let img = &cache[&channel];
            let invert = mapping.invert ^ self.slots[channel].auto_invert;
            let plane = Plane::from_rgba(img, mapping.extract, invert);

            let stem = file_stem(&path).unwrap_or_else(|| "texture".to_string());
            let suffix = role_suffix(role);
            let mut out = folder.join(format!(
                "{}_{}.{}",
                stem,
                suffix,
                format.extension()
            ));
            if written.contains(&out) {
                out = folder.join(format!(
                    "{}_{}_{}.{}",
                    stem,
                    suffix,
                    CHANNEL_LETTERS[channel],
                    format.extension()
                ));
            }
            let mut counter = 2;
            while written.contains(&out) {
                out = folder.join(format!(
                    "{}_{}_{}.{}",
                    stem,
                    suffix,
                    counter,
                    format.extension()
                ));
                counter += 1;
            }
            save_plane(&plane, &out, format)?;
            written.insert(out.clone());
            outputs.push(out);
        }

        if outputs.is_empty() {
            return Err(AppError::NoTextures);
        }
        Ok(outputs)
    }

    /// Save custom presets, the rule set and app state into a folder (JSON).
    pub fn save_settings(&self, dir: &Path) -> Result<(), AppError> {
        std::fs::create_dir_all(dir)?;
        let custom: Vec<&Preset> = self.presets.iter().filter(|p| !p.builtin).collect();
        std::fs::write(
            dir.join("presets.json"),
            serde_json::to_string_pretty(&custom).map_err(|e| AppError::Rules(e.to_string()))?,
        )?;
        std::fs::write(
            dir.join("rules.json"),
            serde_json::to_string_pretty(&self.rules)
                .map_err(|e| AppError::Rules(e.to_string()))?,
        )?;
        let custom_normal: Vec<&NormalPreset> =
            self.normal_presets.iter().filter(|p| !p.builtin).collect();
        std::fs::write(
            dir.join("normal_presets.json"),
            serde_json::to_string_pretty(&custom_normal)
                .map_err(|e| AppError::Rules(e.to_string()))?,
        )?;
        let state = PersistedState {
            output_dir: self.output_dir.clone(),
            height_map: None,
            height_maps: self.height_maps.clone(),
            normal_params: self.normal_params.clone(),
            active_normal_preset: self.active_normal_preset,
            language: self.language,
        };
        std::fs::write(
            dir.join("state.json"),
            serde_json::to_string_pretty(&state).map_err(|e| AppError::Rules(e.to_string()))?,
        )?;
        Ok(())
    }

    /// Load custom presets, rules and app state if the files exist; missing
    /// files are fine.
    pub fn load_settings(&mut self, dir: &Path) -> Result<(), AppError> {
        let presets_path = dir.join("presets.json");
        if presets_path.exists() {
            let data = std::fs::read_to_string(&presets_path)?;
            let custom: Vec<Preset> = serde_json::from_str(&data)
                .map_err(|e| AppError::Rules(format!("presets.json: {e}")))?;
            self.presets.retain(|p| p.builtin);
            for mut p in custom {
                p.builtin = false;
                self.presets.push(p);
            }
        }
        let rules_path = dir.join("rules.json");
        if rules_path.exists() {
            let data = std::fs::read_to_string(&rules_path)?;
            let rules: RuleSet = serde_json::from_str(&data)
                .map_err(|e| AppError::Rules(format!("rules.json: {e}")))?;
            self.set_rules(rules)?;
        }
        let normal_presets_path = dir.join("normal_presets.json");
        if normal_presets_path.exists() {
            if let Ok(data) = std::fs::read_to_string(&normal_presets_path) {
                if let Ok(custom) = serde_json::from_str::<Vec<NormalPreset>>(&data) {
                    self.normal_presets.retain(|p| p.builtin);
                    for mut p in custom {
                        p.builtin = false;
                        p.params = p.params.sanitized();
                        self.normal_presets.push(p);
                    }
                }
            }
        }
        let state_path = dir.join("state.json");
        if state_path.exists() {
            if let Ok(data) = std::fs::read_to_string(&state_path) {
                if let Ok(state) = serde_json::from_str::<PersistedState>(&data) {
                    self.output_dir = state.output_dir;
                    self.language = state.language;
                    self.height_maps = state.height_maps;
                    if let Some(single) = state.height_map {
                        if !self
                            .height_maps
                            .iter()
                            .any(|p| path_key(p) == path_key(&single))
                        {
                            self.height_maps.insert(0, single);
                        }
                    }
                    self.normal_params = state.normal_params.sanitized();
                    self.active_normal_preset = state
                        .active_normal_preset
                        .min(self.normal_presets.len().saturating_sub(1));
                }
            }
        }
        Ok(())
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    fn write_png(path: &Path, color: [u8; 4]) {
        let img = RgbaImage::from_pixel(4, 4, image::Rgba(color));
        img.save(path).unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pbr-tools-test-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn preset_index(state: &AppState, prefix: &str) -> usize {
        state
            .presets
            .iter()
            .position(|p| p.name.starts_with(prefix))
            .unwrap()
    }

    #[test]
    fn assign_file_detects_role_and_switches_channel_to_texture() {
        let dir = temp_dir("assign");
        let ao = dir.join("brick_AO.png");
        write_png(&ao, [50, 50, 50, 255]);

        let mut state = AppState::new();
        // Channel A is constant 1.0 in the ORM preset; assign a texture to it.
        state.assign_file(3, &ao).unwrap();
        let result = state.classify_name("brick_AO.png");
        assert_eq!(result.role, SemanticRole::AmbientOcclusion);
        assert_eq!(state.slots[3].role, SemanticRole::AmbientOcclusion);
        assert_eq!(state.expected_role(3), Some(SemanticRole::AmbientOcclusion));
        assert_eq!(state.expected_role(0), Some(SemanticRole::AmbientOcclusion));
    }

    #[test]
    fn orm_preset_packs_channels_from_assigned_files() {
        let dir = temp_dir("orm");
        let ao = dir.join("tile_AO.png");
        let rough = dir.join("tile_Roughness.png");
        let metal = dir.join("tile_Metallic.png");
        write_png(&ao, [10, 10, 10, 255]);
        write_png(&rough, [120, 120, 120, 255]);
        write_png(&metal, [240, 240, 240, 255]);

        let mut state = AppState::new();
        state.select_preset(0).unwrap(); // ORM
        state.assign_file(0, &ao).unwrap();
        state.assign_file(1, &rough).unwrap();
        state.assign_file(2, &metal).unwrap();

        let plan = state.build_plan().unwrap();
        assert!(plan.is_ready(), "ORM preset should be fully satisfied");
        assert_eq!(plan.output_path.unwrap().file_name().unwrap(), "tile_AO_ORM.png");

        let out = dir.join("tile_ORM.png");
        state.execute_to(&out).unwrap();
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (4, 4));
        assert_eq!(img.get_pixel(0, 0).0, [10, 120, 240, 255]);
    }

    #[test]
    fn ormc_puts_specular_into_alpha() {
        let dir = temp_dir("ormc");
        let files = [
            ("m_AO.png", [1, 1, 1, 255]),
            ("m_Roughness.png", [2, 2, 2, 255]),
            ("m_Metallic.png", [3, 3, 3, 255]),
            ("m_Specular.png", [4, 4, 4, 255]),
        ];
        let mut state = AppState::new();
        let idx = preset_index(&state, "ORM +");
        state.select_preset(idx).unwrap();
        for (channel, (name, color)) in files.iter().enumerate() {
            let p = dir.join(name);
            write_png(&p, *color);
            state.assign_file(channel, &p).unwrap();
        }
        let out = dir.join("m_ORMC.png");
        state.execute_to(&out).unwrap();
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [1, 2, 3, 4]);
    }

    #[test]
    fn diffuse_alpha_takes_rgb_and_luminance_mask() {
        let dir = temp_dir("diffuse");
        let base = dir.join("leaf_BaseColor.png");
        let mask = dir.join("leaf_Opacity.png");
        RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 255]))
            .save(&base)
            .unwrap();
        write_png(&mask, [77, 77, 77, 255]);

        let mut state = AppState::new();
        let idx = preset_index(&state, "Base Color");
        state.select_preset(idx).unwrap();
        state.assign_file(0, &base).unwrap();
        // Base Color fills R, G and B automatically.
        assert!(state.slots[1].path.is_some());
        assert!(state.slots[2].path.is_some());
        state.assign_file(3, &mask).unwrap();

        let out = dir.join("leaf_out.png");
        state.execute_to(&out).unwrap();
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [200, 100, 50, 77]);
    }

    #[test]
    fn glossiness_is_auto_inverted_for_roughness() {
        let dir = temp_dir("gloss");
        let ao = dir.join("p_AO.png");
        let gloss = dir.join("p_Glossiness.png");
        let metal = dir.join("p_Metallic.png");
        write_png(&ao, [20, 20, 20, 255]);
        write_png(&gloss, [250, 250, 250, 255]);
        write_png(&metal, [30, 30, 30, 255]);

        let mut state = AppState::new();
        state.select_preset(0).unwrap();
        state.assign_file(0, &ao).unwrap();
        state.assign_file(1, &gloss).unwrap();
        state.assign_file(2, &metal).unwrap();

        let plan = state.build_plan().unwrap();
        assert!(plan.is_ready(), "glossiness should satisfy roughness");
        assert!(plan.channels[1].invert, "glossiness must be inverted");
        let out = dir.join("p_ORM.png");
        state.execute_to(&out).unwrap();
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [20, 5, 30, 255]);
    }

    #[test]
    fn auto_assign_distributes_by_roles() {
        let dir = temp_dir("auto");
        let ao = dir.join("brick_AO.png");
        let rough = dir.join("brick_Roughness.png");
        let metal = dir.join("brick_Metallic.png");
        let extra = dir.join("brick_Specular.png");
        write_png(&ao, [1, 1, 1, 255]);
        write_png(&rough, [2, 2, 2, 255]);
        write_png(&metal, [3, 3, 3, 255]);
        write_png(&extra, [4, 4, 4, 255]);

        let mut state = AppState::new();
        state.select_preset(0).unwrap(); // ORM: no specular channel
        let res = state.assign_files_auto([&metal, &ao, &extra, &rough]);
        assert_eq!(res.assigned.len(), 3);
        assert_eq!(res.unplaced, vec![extra]);
        assert!(state.slots[0].path.is_some());
        assert_eq!(state.slots[0].role, SemanticRole::AmbientOcclusion);
        assert_eq!(state.slots[1].role, SemanticRole::Roughness);
        assert_eq!(state.slots[2].role, SemanticRole::Metallic);
        assert!(state.build_plan().unwrap().is_ready());
    }

    #[test]
    fn unknown_file_can_be_assigned_directly() {
        let dir = temp_dir("manual");
        let weird = dir.join("qwerty.png");
        let rough = dir.join("p_Roughness.png");
        let metal = dir.join("p_Metallic.png");
        write_png(&weird, [5, 5, 5, 255]);
        write_png(&rough, [6, 6, 6, 255]);
        write_png(&metal, [7, 7, 7, 255]);

        let mut state = AppState::new();
        state.select_preset(0).unwrap();
        state.assign_file(0, &weird).unwrap();
        assert_eq!(state.slots[0].role, SemanticRole::Unknown);
        // Direct assignment is enough: no role recognition required.
        assert_eq!(state.expected_role(0), Some(SemanticRole::AmbientOcclusion));
        state.assign_file(1, &rough).unwrap();
        state.assign_file(2, &metal).unwrap();
        assert!(state.build_plan().unwrap().is_ready());
        let out = dir.join("out.png");
        state.execute_to(&out).unwrap();
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [5, 6, 7, 255]);
    }

    #[test]
    fn output_folder_can_be_custom_or_follow_first_texture() {
        let dir = temp_dir("outdir");
        let ao = dir.join("tile_AO.png");
        let out_dir = dir.join("export");
        write_png(&ao, [1, 1, 1, 255]);

        let mut state = AppState::new();
        state.assign_file(0, &ao).unwrap();
        let preset = state.active_preset().unwrap().clone();
        assert_eq!(state.default_output_path(&preset).unwrap().parent().unwrap(), dir.as_path());

        state.set_output_dir(Some(out_dir.clone()));
        assert_eq!(state.default_output_path(&preset).unwrap().parent().unwrap(), out_dir.as_path());

        state.set_output_dir(None);
        assert_eq!(state.default_output_path(&preset).unwrap().parent().unwrap(), dir.as_path());
    }

    #[test]
    fn custom_preset_can_be_removed_builtin_cannot() {
        let mut state = AppState::new();
        let builtins = state.presets.len();
        assert!(!state.remove_preset(0).unwrap());
        assert_eq!(state.presets.len(), builtins);

        let mut custom = Preset::orm();
        custom.builtin = false;
        custom.name = "My ORM".to_string();
        state.add_preset(custom);
        assert_eq!(state.presets.len(), builtins + 1);
        let idx = state.presets.len() - 1;
        assert!(state.remove_preset(idx).unwrap());
        assert_eq!(state.presets.len(), builtins);
    }

    #[test]
    fn unpack_writes_one_gray_file_per_channel_with_role_suffixes() {
        let dir = temp_dir("unpack");
        let packed = dir.join("brick_ORMC.png");
        RgbaImage::from_pixel(4, 4, image::Rgba([10, 120, 240, 200]))
            .save(&packed)
            .unwrap();
        let out_dir = dir.join("unpacked");

        let mut state = AppState::new();
        let idx = preset_index(&state, "ORM +");
        state.select_preset(idx).unwrap();
        // The same packed texture goes into all four cells.
        for channel in 0..4 {
            state.assign_file(channel, &packed).unwrap();
        }
        // Each cell extracts its own channel; the alpha cell is also inverted.
        state.set_channel_extract(0, Extraction::R).unwrap();
        state.set_channel_extract(1, Extraction::G).unwrap();
        state.set_channel_extract(2, Extraction::B).unwrap();
        state.set_channel_extract(3, Extraction::A).unwrap();
        state.set_channel_invert(3, true).unwrap();
        state.set_output_dir(Some(out_dir.clone()));

        assert!(state.has_unpackable());
        let files = state.unpack().unwrap();
        assert_eq!(files.len(), 4);
        let names: Vec<String> = files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(names.contains(&"brick_ORMC_AO.png".to_string()));
        assert!(names.contains(&"brick_ORMC_Roughness.png".to_string()));
        assert!(names.contains(&"brick_ORMC_Metallic.png".to_string()));
        assert!(names.contains(&"brick_ORMC_Specular.png".to_string()));
        let gray = |name: &str| -> u8 {
            let img = image::open(out_dir.join(name)).unwrap().to_luma8();
            img.get_pixel(0, 0).0[0]
        };
        assert_eq!(gray("brick_ORMC_AO.png"), 10);
        assert_eq!(gray("brick_ORMC_Roughness.png"), 120);
        assert_eq!(gray("brick_ORMC_Metallic.png"), 240);
        assert_eq!(gray("brick_ORMC_Specular.png"), 255 - 200); // inverted
    }

    #[test]
    fn unpack_of_empty_channels_is_an_error() {
        let mut state = AppState::new();
        assert!(!state.has_unpackable());
        assert!(matches!(state.unpack(), Err(AppError::NoTextures)));
    }

    #[test]
    fn settings_roundtrip() {
        let dir = temp_dir("settings");
        let mut state = AppState::new();
        assert_eq!(state.language, Language::Ru);
        let mut custom = Preset::orm();
        custom.builtin = false;
        custom.name = "My ORM".to_string();
        state.add_preset(custom);
        state.set_output_dir(Some(dir.join("out")));
        state.set_language(Language::En);
        state.save_settings(&dir).unwrap();

        let mut other = AppState::new();
        other.load_settings(&dir).unwrap();
        assert!(other.presets.iter().any(|p| p.name == "My ORM"));
        assert!(!other.presets.iter().find(|p| p.name == "My ORM").unwrap().builtin);
        assert_eq!(other.output_dir, Some(dir.join("out")));
        assert_eq!(other.language, Language::En);
        assert!(other.height_maps.is_empty());
        assert_eq!(other.normal_params, NormalMapParams::default());
    }

    #[test]
    fn normal_presets_crud_and_crop_preview() {
        use pbr_core::NormalFormat;
        let dir = temp_dir("npresets");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let builtins = AppState::new().normal_presets.len();
        assert!(builtins >= 2);

        let mut state = AppState::new();
        let dx = state
            .normal_presets
            .iter()
            .position(|p| p.name.contains("DirectX"))
            .unwrap();
        state.select_normal_preset(dx).unwrap();
        assert_eq!(state.normal_params.format, NormalFormat::DirectX);

        // Tweak and save as a custom preset (strength limit is part of it).
        state.normal_params.radius = 3;
        state.normal_params.deband = true;
        state.set_normal_strength_max(8.0);
        state.normal_params.strength = 6.0;
        let idx = state.save_normal_preset("Мой рок").unwrap();
        assert_eq!(idx, builtins);
        assert_eq!(state.normal_presets[idx].params.strength_max, 8.0);
        assert_eq!(state.normal_presets[idx].params.strength, 6.0);
        assert!(state.normal_presets[idx].params.deband);

        // Strength is clamped when the limit is lowered.
        state.set_normal_strength_max(2.0);
        assert_eq!(state.normal_params.strength, 2.0);

        // Builtins are protected; custom ones can be renamed and deleted.
        assert!(!state.remove_normal_preset(0).unwrap());
        state.rename_normal_preset("Мой рок 2").unwrap();
        assert_eq!(state.normal_presets[idx].name, "Мой рок 2");
        assert!(state.rename_normal_preset("").is_err());

        state.save_settings(&dir).unwrap();
        let mut other = AppState::new();
        other.load_settings(&dir).unwrap();
        assert_eq!(other.normal_presets.len(), builtins + 1);
        assert_eq!(other.normal_presets[idx].name, "Мой рок 2");
        assert_eq!(other.normal_presets[idx].params.strength_max, 2.0);
        assert_eq!(other.active_normal_preset, idx);

        assert!(state.remove_normal_preset(idx).unwrap());
        assert_eq!(state.normal_presets.len(), builtins);

        // Crop preview: source / processed / normal buffers of the crop size.
        let height = dir.join("h.png");
        save_plane(
            &Plane {
                width: 700,
                height: 300,
                data: (0..700 * 300).map(|i| (i % 251) as u8).collect(),
            },
            &height,
            OutputFormat::Png,
        )
        .unwrap();
        let params = NormalMapParams {
            deband: true,
            ..NormalMapParams::default()
        };
        let preview = render_crop_preview(&height, &params, 128).unwrap();
        assert_eq!((preview.width, preview.height), (128, 128));
        assert_eq!(preview.source.len(), 128 * 128 * 4);
        assert_eq!(preview.processed.len(), 128 * 128 * 4);
        assert_eq!(preview.normal.len(), 128 * 128 * 4);
        // Normal map blue channel is dominant.
        assert!(preview.normal[2] > 128);
    }

    #[test]
    fn normal_map_batch_dedupes_removes_and_persists() {
        let dir = temp_dir("normal");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("rock_Height.png");
        let b = dir.join("brick_Height.png");
        save_plane(
            &Plane {
                width: 5,
                height: 1,
                data: vec![0, 64, 128, 191, 255],
            },
            &a,
            OutputFormat::Png,
        )
        .unwrap();
        save_plane(
            &Plane {
                width: 2,
                height: 2,
                data: vec![0, 0, 0, 0],
            },
            &b,
            OutputFormat::Png,
        )
        .unwrap();

        let mut state = AppState::new();
        assert!(!state.has_normal_input());
        assert!(matches!(
            render_normal_map(&a, &state.normal_params, &dir.join("x.png")),
            Ok(_)
        ));

        // Duplicates inside one batch and against the existing queue are ignored.
        let added = state.add_height_maps([a.clone(), a.clone(), b.clone()]);
        assert_eq!(added, vec![a.clone(), b.clone()]);
        assert_eq!(state.add_height_maps([a.clone()]).len(), 0);
        assert_eq!(state.height_maps.len(), 2);

        assert_eq!(
            state.normal_output_path_for(&a),
            Some(dir.join("rock_Height_Normal.png"))
        );
        let out = state.normal_output_path_for(&a).unwrap();
        state.normal_params.height_in_alpha = true;
        render_normal_map(&a, &state.normal_params, &out).unwrap();
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (5, 1));
        let p = img.get_pixel(2, 0).0;
        assert!(p[0] < 128, "red should tilt, got {}", p[0]);
        assert!(
            (p[3] as i32 - 128).abs() <= 1,
            "height 0.5 written into alpha, got {}",
            p[3]
        );

        // Custom output folder redirects every file.
        state.set_output_dir(Some(dir.join("out")));
        assert_eq!(
            state.normal_output_path_for(&a),
            Some(dir.join("out").join("rock_Height_Normal.png"))
        );

        state.remove_height_map(0);
        assert_eq!(state.height_maps, vec![b.clone()]);

        let mut other = AppState::new();
        state.save_settings(&dir).unwrap();
        other.load_settings(&dir).unwrap();
        assert_eq!(other.height_maps, vec![b.clone()]);
        assert!(other.normal_params.height_in_alpha);

        // Legacy single-map state files still load.
        let legacy = PersistedState {
            output_dir: None,
            height_map: Some(a.clone()),
            height_maps: Vec::new(),
            normal_params: NormalMapParams::default(),
            active_normal_preset: 0,
            language: Language::Ru,
        };
        std::fs::write(
            dir.join("state.json"),
            serde_json::to_string(&legacy).unwrap(),
        )
        .unwrap();
        let mut old = AppState::new();
        old.load_settings(&dir).unwrap();
        assert_eq!(old.height_maps, vec![a]);
    }
}
