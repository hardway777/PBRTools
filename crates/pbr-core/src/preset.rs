use serde::{Deserialize, Serialize};

use crate::role::SemanticRole;

/// Which channel (or luminance) of a source image is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Extraction {
    R,
    G,
    B,
    A,
    /// Rec.709 luminance of R, G, B. Default: right for grayscale masks.
    #[default]
    Luminance,
}

impl Extraction {
    pub const ALL: [Extraction; 5] = [
        Extraction::R,
        Extraction::G,
        Extraction::B,
        Extraction::A,
        Extraction::Luminance,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Extraction::R => "Red",
            Extraction::G => "Green",
            Extraction::B => "Blue",
            Extraction::A => "Alpha",
            Extraction::Luminance => "Luminance",
        }
    }
}

/// Where one output channel gets its data from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChannelSource {
    /// Channel is not filled by any texture (written as 0).
    #[default]
    Unbound,
    /// Fixed value in 0..=1 (e.g. 1.0 for an opaque alpha channel).
    Constant { value: f32 },
    /// Take the texture recognized as this role from the input set.
    Role { role: SemanticRole },
}

/// One output channel: source + how to interpret it + inversion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ChannelMapping {
    #[serde(default)]
    pub source: ChannelSource,
    #[serde(default)]
    pub extract: Extraction,
    #[serde(default)]
    pub invert: bool,
}

impl ChannelMapping {
    pub fn role(role: SemanticRole, extract: Extraction, invert: bool) -> Self {
        Self {
            source: ChannelSource::Role { role },
            extract,
            invert,
        }
    }

    pub fn constant(value: f32) -> Self {
        Self {
            source: ChannelSource::Constant { value },
            extract: Extraction::Luminance,
            invert: false,
        }
    }

    pub fn unbound() -> Self {
        Self::default()
    }
}

/// The four output channels of a preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ChannelLayout {
    #[serde(default)]
    pub r: ChannelMapping,
    #[serde(default)]
    pub g: ChannelMapping,
    #[serde(default)]
    pub b: ChannelMapping,
    #[serde(default)]
    pub a: ChannelMapping,
}

impl ChannelLayout {
    pub const NAMES: [&'static str; 4] = ["R", "G", "B", "A"];

    pub fn get(&self, index: usize) -> &ChannelMapping {
        match index {
            0 => &self.r,
            1 => &self.g,
            2 => &self.b,
            _ => &self.a,
        }
    }

    pub fn get_mut(&mut self, index: usize) -> &mut ChannelMapping {
        match index {
            0 => &mut self.r,
            1 => &mut self.g,
            2 => &mut self.b,
            _ => &mut self.a,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    #[default]
    Png,
    Tga,
    Tiff,
}

impl OutputFormat {
    pub const ALL: [OutputFormat; 3] = [OutputFormat::Png, OutputFormat::Tga, OutputFormat::Tiff];

    pub fn extension(self) -> &'static str {
        match self {
            OutputFormat::Png => "png",
            OutputFormat::Tga => "tga",
            OutputFormat::Tiff => "tiff",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            OutputFormat::Png => "PNG",
            OutputFormat::Tga => "TGA",
            OutputFormat::Tiff => "TIFF",
        }
    }
}

impl std::fmt::Display for OutputFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputSettings {
    #[serde(default)]
    pub format: OutputFormat,
    /// Appended to the source file stem, e.g. `brick` + `_ORM` → `brick_ORM.png`.
    #[serde(default = "default_suffix")]
    pub suffix: String,
}

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            format: OutputFormat::Png,
            suffix: default_suffix(),
        }
    }
}

fn default_suffix() -> String {
    "_packed".to_string()
}

/// A named way to assemble output channels from recognized texture roles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub channels: ChannelLayout,
    #[serde(default)]
    pub output: OutputSettings,
    /// Built-in presets cannot be deleted from the UI.
    #[serde(default)]
    pub builtin: bool,
}

impl Preset {
    pub fn orm() -> Self {
        Preset {
            name: "ORM".to_string(),
            description: "R = Ambient Occlusion, G = Roughness, B = Metallic".to_string(),
            channels: ChannelLayout {
                r: ChannelMapping::role(SemanticRole::AmbientOcclusion, Extraction::Luminance, false),
                g: ChannelMapping::role(SemanticRole::Roughness, Extraction::Luminance, false),
                b: ChannelMapping::role(SemanticRole::Metallic, Extraction::Luminance, false),
                a: ChannelMapping::constant(1.0),
            },
            output: OutputSettings {
                format: OutputFormat::Png,
                suffix: "_ORM".to_string(),
            },
            builtin: true,
        }
    }

    pub fn ormc() -> Self {
        let mut p = Preset::orm();
        p.name = "ORM + Specular (alpha)".to_string();
        p.description =
            "R = AO, G = Roughness, B = Metallic, A = Specular".to_string();
        p.channels.a =
            ChannelMapping::role(SemanticRole::Specular, Extraction::Luminance, false);
        p.output.suffix = "_ORMC".to_string();
        p
    }

    pub fn diffuse_alpha() -> Self {
        Preset {
            name: "Base Color + Alpha".to_string(),
            description: "RGB = Base Color, A = Opacity mask".to_string(),
            channels: ChannelLayout {
                r: ChannelMapping::role(SemanticRole::BaseColor, Extraction::R, false),
                g: ChannelMapping::role(SemanticRole::BaseColor, Extraction::G, false),
                b: ChannelMapping::role(SemanticRole::BaseColor, Extraction::B, false),
                a: ChannelMapping::role(SemanticRole::Opacity, Extraction::Luminance, false),
            },
            output: OutputSettings {
                format: OutputFormat::Png,
                suffix: "_BaseColor".to_string(),
            },
            builtin: true,
        }
    }

    pub fn builtins() -> Vec<Preset> {
        vec![Preset::orm(), Preset::ormc(), Preset::diffuse_alpha()]
    }

    /// Roles this preset needs from the input files (unique, in channel order).
    pub fn required_roles(&self) -> Vec<SemanticRole> {
        let mut roles = Vec::new();
        for ch in [&self.channels.r, &self.channels.g, &self.channels.b, &self.channels.a] {
            if let ChannelSource::Role { role } = ch.source {
                if !roles.contains(&role) {
                    roles.push(role);
                }
            }
        }
        roles
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_presets_are_consistent() {
        let orm = Preset::orm();
        assert_eq!(
            orm.required_roles(),
            vec![
                SemanticRole::AmbientOcclusion,
                SemanticRole::Roughness,
                SemanticRole::Metallic
            ]
        );
        let ormc = Preset::ormc();
        assert_eq!(ormc.required_roles().len(), 4);
        let da = Preset::diffuse_alpha();
        assert_eq!(
            da.required_roles(),
            vec![SemanticRole::BaseColor, SemanticRole::Opacity]
        );
    }

    #[test]
    fn preset_json_roundtrip_is_readable() {
        let preset = Preset::ormc();
        let json = serde_json::to_string_pretty(&preset).unwrap();
        assert!(json.contains("\"kind\": \"role\""));
        assert!(json.contains("\"role\": \"specular\""));
        let back: Preset = serde_json::from_str(&json).unwrap();
        assert_eq!(back, preset);
    }
}
