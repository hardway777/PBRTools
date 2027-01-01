use serde::{Deserialize, Serialize};

/// What a texture means in a PBR set, regardless of how its file is named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticRole {
    BaseColor,
    AmbientOcclusion,
    Roughness,
    Metallic,
    Specular,
    Glossiness,
    Height,
    Normal,
    Opacity,
    Emissive,
    Unknown,
}

impl SemanticRole {
    /// All roles except [`SemanticRole::Unknown`], in the order shown to users.
    pub const ALL: [SemanticRole; 10] = [
        SemanticRole::BaseColor,
        SemanticRole::AmbientOcclusion,
        SemanticRole::Roughness,
        SemanticRole::Metallic,
        SemanticRole::Specular,
        SemanticRole::Glossiness,
        SemanticRole::Height,
        SemanticRole::Normal,
        SemanticRole::Opacity,
        SemanticRole::Emissive,
    ];

    /// Stable identifier used in presets, rules and settings files.
    pub fn id(self) -> &'static str {
        match self {
            SemanticRole::BaseColor => "base_color",
            SemanticRole::AmbientOcclusion => "ambient_occlusion",
            SemanticRole::Roughness => "roughness",
            SemanticRole::Metallic => "metallic",
            SemanticRole::Specular => "specular",
            SemanticRole::Glossiness => "glossiness",
            SemanticRole::Height => "height",
            SemanticRole::Normal => "normal",
            SemanticRole::Opacity => "opacity",
            SemanticRole::Emissive => "emissive",
            SemanticRole::Unknown => "unknown",
        }
    }

    pub fn from_id(id: &str) -> Option<SemanticRole> {
        SemanticRole::ALL
            .iter()
            .copied()
            .find(|r| r.id() == id)
            .or_else(|| (id == "unknown").then_some(SemanticRole::Unknown))
    }

    /// Human-readable English name (UI shows localized names on top of `id`).
    pub fn name(self) -> &'static str {
        match self {
            SemanticRole::BaseColor => "Base Color",
            SemanticRole::AmbientOcclusion => "Ambient Occlusion",
            SemanticRole::Roughness => "Roughness",
            SemanticRole::Metallic => "Metallic",
            SemanticRole::Specular => "Specular",
            SemanticRole::Glossiness => "Glossiness",
            SemanticRole::Height => "Height",
            SemanticRole::Normal => "Normal",
            SemanticRole::Opacity => "Opacity / Alpha",
            SemanticRole::Emissive => "Emissive",
            SemanticRole::Unknown => "Unknown",
        }
    }
}

impl std::fmt::Display for SemanticRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}
