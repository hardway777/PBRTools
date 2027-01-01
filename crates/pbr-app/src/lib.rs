//! Application layer: what the program *does*, with no knowledge of how it is
//! drawn. A UI adapter (Slint, egui, Tauri, CLI) only:
//! 1. holds an [`AppState`],
//! 2. calls its methods in response to user actions,
//! 3. renders the returned data.
//!
//! Replacing the UI means writing another adapter crate and nothing else.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use pbr_core::{
    ChannelSource, Extraction, PackError, Plane, Preset, RecognitionResult, Recognizer, RuleSet,
    SemanticRole, combine_planes, load_rgba, save_rgba,
};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Pack(#[from] PackError),
    #[error("no textures selected")]
    NoTextures,
    #[error("preset #{0} does not exist")]
    BadPreset(usize),
    #[error("missing texture for role(s): {0}")]
    MissingRoles(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid rules: {0}")]
    Rules(String),
}

/// A texture file with its (guessed or user-chosen) role.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedTexture {
    pub path: PathBuf,
    pub role: SemanticRole,
    /// Confidence of the automatic guess; `1.0` when set manually.
    pub confidence: f64,
    /// True when the role was chosen by the user rather than guessed.
    pub manual: bool,
}

impl LoadedTexture {
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string()
    }
}

/// Where a resolved output channel takes its data from.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedSource {
    Unbound,
    Constant(f32),
    Texture {
        /// Index into [`AppState::textures`].
        texture: usize,
        /// Role of that texture (may differ from the preset role when e.g.
        /// Glossiness is auto-inverted into Roughness).
        role: SemanticRole,
    },
}

/// One output channel after matching preset roles to actual files.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedChannel {
    pub source: ResolvedSource,
    pub extract: Extraction,
    /// Final inversion flag (user's `invert` XOR auto-inversion).
    pub invert: bool,
}

/// How a preset maps onto the currently loaded textures.
#[derive(Debug, Clone, PartialEq)]
pub struct PackPlan {
    pub preset_index: usize,
    pub channels: [ResolvedChannel; 4],
    /// Roles required by the preset but not found among loaded textures.
    pub missing_roles: Vec<SemanticRole>,
    pub output_path: Option<PathBuf>,
}

impl PackPlan {
    pub fn is_ready(&self) -> bool {
        self.missing_roles.is_empty() && self.output_path.is_some()
    }
}

/// UI-agnostic application state.
pub struct AppState {
    pub rules: RuleSet,
    pub recognizer: Recognizer,
    pub presets: Vec<Preset>,
    pub active_preset: usize,
    pub textures: Vec<LoadedTexture>,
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
            textures: Vec::new(),
        }
    }

    /// Replace recognition rules (from settings). Existing manual roles are kept,
    /// automatic guesses are refreshed.
    pub fn set_rules(&mut self, rules: RuleSet) -> Result<(), AppError> {
        let recognizer = rules
            .compile()
            .map_err(|e| AppError::Rules(e.to_string()))?;
        self.rules = rules;
        self.recognizer = recognizer;
        for i in 0..self.textures.len() {
            if !self.textures[i].manual {
                let name = self.textures[i].file_name();
                let r = self.recognizer.classify(&name);
                let tex = &mut self.textures[i];
                tex.role = r.role;
                tex.confidence = r.confidence;
            }
        }
        Ok(())
    }

    pub fn classify_name(&self, file_name: &str) -> RecognitionResult {
        self.recognizer.classify(file_name)
    }

    /// Add files, guessing each role from its name. Returns indices of new items.
    pub fn add_files<I, P>(&mut self, paths: I) -> Vec<usize>
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        let mut added = Vec::new();
        for path in paths {
            let path = path.into();
            if self.textures.iter().any(|t| t.path == path) {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            let result = self.recognizer.classify(&name);
            added.push(self.textures.len());
            self.textures.push(LoadedTexture {
                path,
                role: result.role,
                confidence: result.confidence,
                manual: false,
            });
        }
        added
    }

    pub fn remove_texture(&mut self, index: usize) {
        if index < self.textures.len() {
            self.textures.remove(index);
        }
    }

    pub fn clear_textures(&mut self) {
        self.textures.clear();
    }

    /// Manually override a texture's role.
    pub fn set_texture_role(&mut self, index: usize, role: SemanticRole) {
        if let Some(tex) = self.textures.get_mut(index) {
            tex.role = role;
            tex.confidence = 1.0;
            tex.manual = role != SemanticRole::Unknown;
        }
    }

    pub fn select_preset(&mut self, index: usize) -> Result<(), AppError> {
        if index >= self.presets.len() {
            return Err(AppError::BadPreset(index));
        }
        self.active_preset = index;
        Ok(())
    }

    pub fn add_preset(&mut self, preset: Preset) {
        self.presets.push(preset);
        self.active_preset = self.presets.len() - 1;
    }

    pub fn remove_preset(&mut self, index: usize) -> Result<(), AppError> {
        if index >= self.presets.len() {
            return Err(AppError::BadPreset(index));
        }
        if self.presets[index].builtin {
            // Built-ins stay; they can be edited into a copy instead.
            return Ok(());
        }
        self.presets.remove(index);
        if self.active_preset >= self.presets.len() {
            self.active_preset = self.presets.len().saturating_sub(1);
        }
        Ok(())
    }

    /// Find the best loaded texture for a required role.
    /// Falls back to the inverse role (Glossiness ↔ Roughness) with auto-inversion.
    fn find_texture(&self, role: SemanticRole) -> Option<(usize, bool)> {
        if let Some((i, _)) = self
            .textures
            .iter()
            .enumerate()
            .find(|(_, t)| t.role == role && t.role != SemanticRole::Unknown)
        {
            return Some((i, false));
        }
        let inverse = match role {
            SemanticRole::Roughness => Some(SemanticRole::Glossiness),
            SemanticRole::Glossiness => Some(SemanticRole::Roughness),
            _ => None,
        };
        inverse.and_then(|inv| {
            self.textures
                .iter()
                .enumerate()
                .find(|(_, t)| t.role == inv)
                .map(|(i, _)| (i, true))
        })
    }

    /// Default output path: next to the first loaded texture, `<stem><suffix>.<ext>`.
    pub fn default_output_path(&self, preset: &Preset) -> Option<PathBuf> {
        let first = self.textures.first()?;
        let dir = first.path.parent().unwrap_or_else(|| Path::new("."));
        let stem = first.path.file_stem().and_then(|s| s.to_str())?;
        Some(
            dir.join(format!(
                "{}{}.{}",
                stem,
                preset.output.suffix,
                preset.output.format.extension()
            )),
        )
    }

    /// Resolve a preset against the loaded textures.
    pub fn build_plan(&self) -> Result<PackPlan, AppError> {
        if self.active_preset >= self.presets.len() {
            return Err(AppError::BadPreset(self.active_preset));
        }
        let preset = &self.presets[self.active_preset];
        let mut channels: Vec<ResolvedChannel> = Vec::with_capacity(4);
        let mut missing = Vec::new();

        for idx in 0..4 {
            let mapping = preset.channels.get(idx);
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
                ChannelSource::Role { role } => match self.find_texture(*role) {
                    Some((texture, auto_invert)) => ResolvedChannel {
                        source: ResolvedSource::Texture {
                            texture,
                            role: self.textures[texture].role,
                        },
                        extract: mapping.extract,
                        invert: mapping.invert ^ auto_invert,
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
        if self.textures.is_empty() {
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
            return Err(AppError::MissingRoles(list));
        }

        let mut cache: HashMap<usize, image::RgbaImage> = HashMap::new();
        let mut size: Option<(u32, u32)> = None;
        for ch in &plan.channels {
            if let ResolvedSource::Texture { texture, .. } = ch.source {
                if !cache.contains_key(&texture) {
                    let img = load_rgba(&self.textures[texture].path)?;
                    size = Some(img.dimensions());
                    cache.insert(texture, img);
                }
            }
        }
        let (w, h) = size.ok_or(AppError::NoTextures)?;

        let mut planes: Vec<Plane> = Vec::with_capacity(4);
        for ch in &plan.channels {
            let plane = match &ch.source {
                ResolvedSource::Unbound => Plane::constant(w, h, 0),
                ResolvedSource::Constant(v) => {
                    Plane::constant(w, h, (v.clamp(0.0, 1.0) * 255.0).round() as u8)
                }
                ResolvedSource::Texture { texture, .. } => {
                    let img = &cache[texture];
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

    /// Save custom presets and the rule set into a folder (JSON files).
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
        Ok(())
    }

    /// Load custom presets and rules if the files exist; missing files are fine.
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

    #[test]
    fn add_files_guesses_roles_and_skips_duplicates() {
        let dir = temp_dir("guess");
        let ao = dir.join("brick_AO.png");
        let rough = dir.join("brick_Roughness.png");
        let metal = dir.join("brick_Metallic.png");
        write_png(&ao, [50, 50, 50, 255]);
        write_png(&rough, [100, 100, 100, 255]);
        write_png(&metal, [200, 200, 200, 255]);

        let mut state = AppState::new();
        let added = state.add_files([&ao, &rough, &metal, &ao]);
        assert_eq!(added.len(), 3);
        assert_eq!(state.textures.len(), 3);
        assert_eq!(state.textures[0].role, SemanticRole::AmbientOcclusion);
        assert_eq!(state.textures[1].role, SemanticRole::Roughness);
        assert_eq!(state.textures[2].role, SemanticRole::Metallic);

        let plan = state.build_plan().unwrap();
        assert!(plan.is_ready(), "ORM preset should be fully satisfied");
        assert_eq!(plan.output_path.unwrap().file_name().unwrap(), "brick_AO_ORM.png");
    }

    #[test]
    fn execute_orm_packs_expected_channels() {
        let dir = temp_dir("orm");
        let ao = dir.join("tile_AO.png");
        let rough = dir.join("tile_Roughness.png");
        let metal = dir.join("tile_Metallic.png");
        write_png(&ao, [10, 10, 10, 255]);
        write_png(&rough, [120, 120, 120, 255]);
        write_png(&metal, [240, 240, 240, 255]);

        let mut state = AppState::new();
        state.add_files([&ao, &rough, &metal]);
        state.select_preset(0).unwrap(); // ORM
        let out = dir.join("tile_ORM.png");
        state.execute_to(&out).unwrap();

        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (4, 4));
        assert_eq!(img.get_pixel(0, 0).0, [10, 120, 240, 255]);
    }

    #[test]
    fn ormc_puts_specular_into_alpha() {
        let dir = temp_dir("ormc");
        let ao = dir.join("m_AO.png");
        let rough = dir.join("m_Roughness.png");
        let metal = dir.join("m_Metallic.png");
        let spec = dir.join("m_Specular.png");
        write_png(&ao, [1, 1, 1, 255]);
        write_png(&rough, [2, 2, 2, 255]);
        write_png(&metal, [3, 3, 3, 255]);
        write_png(&spec, [4, 4, 4, 255]);

        let mut state = AppState::new();
        state.add_files([&ao, &rough, &metal, &spec]);
        let idx = state.presets.iter().position(|p| p.name.starts_with("ORM +")).unwrap();
        state.select_preset(idx).unwrap();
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
        let base_img = RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 255]));
        base_img.save(&base).unwrap();
        write_png(&mask, [77, 77, 77, 255]);

        let mut state = AppState::new();
        state.add_files([&base, &mask]);
        let idx = state
            .presets
            .iter()
            .position(|p| p.name.starts_with("Base Color"))
            .unwrap();
        state.select_preset(idx).unwrap();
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
        state.add_files([&ao, &gloss, &metal]);
        let plan = state.build_plan().unwrap();
        assert!(plan.is_ready(), "glossiness should satisfy roughness");
        assert!(plan.channels[1].invert, "glossiness must be inverted");
        let out = dir.join("p_ORM.png");
        state.execute_to(&out).unwrap();
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [20, 5, 30, 255]);
    }

    #[test]
    fn manual_role_override_fixes_recognition() {
        let dir = temp_dir("manual");
        let weird = dir.join("qwerty.png");
        let rough = dir.join("p_Roughness.png");
        let metal = dir.join("p_Metallic.png");
        write_png(&weird, [5, 5, 5, 255]);
        write_png(&rough, [6, 6, 6, 255]);
        write_png(&metal, [7, 7, 7, 255]);

        let mut state = AppState::new();
        state.add_files([&weird, &rough, &metal]);
        assert_eq!(state.textures[0].role, SemanticRole::Unknown);
        assert!(!state.build_plan().unwrap().is_ready());
        state.set_texture_role(0, SemanticRole::AmbientOcclusion);
        assert!(state.build_plan().unwrap().is_ready());
    }

    #[test]
    fn settings_roundtrip() {
        let dir = temp_dir("settings");
        let mut state = AppState::new();
        let mut custom = Preset::orm();
        custom.builtin = false;
        custom.name = "My ORM".to_string();
        state.add_preset(custom);
        state.save_settings(&dir).unwrap();

        let mut other = AppState::new();
        other.load_settings(&dir).unwrap();
        assert!(other.presets.iter().any(|p| p.name == "My ORM"));
        assert!(!other.presets.iter().find(|p| p.name == "My ORM").unwrap().builtin);
    }
}
