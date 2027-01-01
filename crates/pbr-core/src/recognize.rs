use std::collections::HashMap;

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::role::SemanticRole;

/// One user-editable recognition rule.
///
/// `pattern` is a regular expression tested (case-insensitively) against the
/// tokenized file stem and against the whole stem. With `fuzzy = true` the
/// pattern is additionally treated as a plain word and compared to tokens by
/// edit distance, so typos and slightly different spellings still match.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecognitionRule {
    pub role: SemanticRole,
    pub pattern: String,
    #[serde(default = "default_weight")]
    pub weight: f64,
    /// If true, a match subtracts weight from the role instead of adding it.
    #[serde(default)]
    pub negative: bool,
    /// Also match tokens within a small edit distance of `pattern`.
    #[serde(default)]
    pub fuzzy: bool,
    #[serde(default)]
    pub note: String,
}

fn default_weight() -> f64 {
    1.0
}

/// A list of rules plus the confidence thresholds used to accept a guess.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuleSet {
    pub rules: Vec<RecognitionRule>,
    /// A role must score at least this much to be considered at all.
    #[serde(default = "default_min_score")]
    pub min_score: f64,
    /// Share of the total score the winner must have against the runner-up.
    #[serde(default = "default_min_confidence")]
    pub min_confidence: f64,
}

fn default_min_score() -> f64 {
    0.5
}
fn default_min_confidence() -> f64 {
    0.6
}

impl Default for RuleSet {
    fn default() -> Self {
        Self::builtin()
    }
}

impl RuleSet {
    /// Built-in rules covering common English and Russian naming conventions.
    pub fn builtin() -> Self {
        use SemanticRole::*;
        let mut r = Vec::new();
        let mut add = |role: SemanticRole, pattern: &str, weight: f64, fuzzy: bool| {
            r.push(RecognitionRule {
                role,
                pattern: pattern.to_string(),
                weight,
                negative: false,
                fuzzy,
                note: String::new(),
            });
        };

        // Base color
        for (p, w, f) in [
            ("albedo", 1.0, true),
            ("base.?colou?r", 1.0, false),
            ("diffuse", 1.0, true),
            ("^diff$", 0.95, false),
            ("^colou?r$", 0.9, false),
            ("^bc$", 0.9, false),
            ("^col$", 0.8, false),
            ("диффуз", 1.0, false),
            ("альбедо", 1.0, false),
            ("цвет", 0.85, false),
            ("^d$", 0.4, false),
        ] {
            add(BaseColor, p, w, f);
        }

        // Ambient occlusion
        for (p, w, f) in [
            ("ambient.?occlusion", 1.0, false),
            ("^ao$", 1.0, false),
            ("^occlusion$", 0.95, true),
            ("^occ$", 0.9, false),
            ("^amb.?occ$", 1.0, false),
            ("затенени", 1.0, false),
            ("окклюз", 1.0, false),
        ] {
            add(AmbientOcclusion, p, w, f);
        }

        // Roughness
        for (p, w, f) in [
            ("roughness", 1.0, true),
            ("^rough$", 0.95, false),
            ("^rghn?$", 0.9, false),
            ("^rug$", 0.8, false),
            ("шероховат", 1.0, true),
            ("шерох", 0.9, false),
        ] {
            add(Roughness, p, w, f);
        }

        // Metallic
        for (p, w, f) in [
            ("metallic", 1.0, true),
            ("metalness", 1.0, false),
            ("^metal$", 0.5, false),
            ("^mtl$", 0.9, false),
            ("^met$", 0.8, false),
            ("металл", 0.9, true),
        ] {
            add(Metallic, p, w, f);
        }

        // Specular
        for (p, w, f) in [
            ("specular", 1.0, true),
            ("^spec$", 0.75, false),
            ("^spc$", 0.85, false),
            ("^spec.?level$", 1.0, false),
            ("спекул", 1.0, false),
        ] {
            add(Specular, p, w, f);
        }

        // Glossiness (inverse of roughness; presets may auto-invert it)
        for (p, w, f) in [
            ("glossiness", 1.0, false),
            ("^gloss$", 0.9, false),
            ("^gls$", 0.9, false),
            ("smoothness", 1.0, true),
            ("^smooth$", 0.9, false),
            ("гладк", 0.9, false),
            ("глянец", 0.9, false),
        ] {
            add(Glossiness, p, w, f);
        }

        // Height
        for (p, w, f) in [
            ("height", 1.0, false),
            ("displacement", 1.0, false),
            ("^disp$", 0.9, false),
            ("^hgt$", 0.9, false),
            ("^bump$", 0.9, false),
            ("высот", 1.0, false),
            ("рельеф", 0.9, false),
        ] {
            add(Height, p, w, f);
        }

        // Normal
        for (p, w, f) in [
            ("normal", 1.0, false),
            ("^nrm$", 0.9, false),
            ("^nor$", 0.85, false),
            ("нормал", 1.0, false),
        ] {
            add(Normal, p, w, f);
        }

        // Opacity / alpha
        for (p, w, f) in [
            ("opacity", 1.0, true),
            ("^alpha$", 1.0, false),
            ("^opac$", 0.95, false),
            ("transparency", 1.0, false),
            ("^mask$", 0.8, false),
            ("непрозрач", 1.0, false),
            ("прозрач", 1.0, false),
            ("маск", 0.8, false),
            ("альф", 0.9, false),
        ] {
            add(Opacity, p, w, f);
        }

        // Emissive
        for (p, w, f) in [
            ("emissive", 1.0, true),
            ("^emission$", 1.0, false),
            ("^emit$", 0.9, false),
            ("^glow$", 0.9, false),
            ("^em$", 0.8, false),
            ("эмисс", 1.0, false),
            ("свечен", 1.0, false),
        ] {
            add(Emissive, p, w, f);
        }

        RuleSet {
            rules: r,
            min_score: default_min_score(),
            min_confidence: default_min_confidence(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RuleSetError {
    #[error("rule #{index} for {role} has an invalid pattern {pattern:?}: {source}")]
    InvalidPattern {
        index: usize,
        role: SemanticRole,
        pattern: String,
        #[source]
        source: regex::Error,
    },
}

/// Result of guessing a file's role.
#[derive(Debug, Clone, PartialEq)]
pub struct RecognitionResult {
    pub role: SemanticRole,
    /// Confidence of the winning role: `best / (best + runner_up)`, in 0..=1.
    /// `0.0` when nothing matched or the result is ambiguous.
    pub confidence: f64,
    /// Scores for every role that got a non-zero score, sorted descending.
    pub scores: Vec<(SemanticRole, f64)>,
}

#[derive(Debug, Clone)]
struct CompiledRule {
    role: SemanticRole,
    regex: Regex,
    weight: f64,
    negative: bool,
    /// Literal word used for fuzzy matching (only when the pattern is plain
    /// alphanumeric lowercase text).
    fuzzy_word: Option<String>,
}

/// Compiled rule set. Cheap to clone and thread-safe; build once with
/// [`RuleSet::compile`], then call [`Recognizer::classify`] per file.
#[derive(Debug, Clone)]
pub struct Recognizer {
    rules: Vec<CompiledRule>,
    min_score: f64,
    min_confidence: f64,
}

impl RuleSet {
    pub fn compile(&self) -> Result<Recognizer, RuleSetError> {
        let mut rules = Vec::with_capacity(self.rules.len());
        for (index, rule) in self.rules.iter().enumerate() {
            let regex = RegexBuilder::new(&rule.pattern)
                .case_insensitive(true)
                .build()
                .map_err(|source| RuleSetError::InvalidPattern {
                    index,
                    role: rule.role,
                    pattern: rule.pattern.clone(),
                    source,
                })?;
            let is_plain_word = !rule.pattern.is_empty()
                && rule
                    .pattern
                    .chars()
                    .all(|c| c.is_alphanumeric())
                && rule.pattern == rule.pattern.to_lowercase();
            let fuzzy_word = (rule.fuzzy && is_plain_word).then(|| rule.pattern.to_lowercase());
            rules.push(CompiledRule {
                role: rule.role,
                regex,
                weight: rule.weight,
                negative: rule.negative,
                fuzzy_word,
            });
        }
        Ok(Recognizer {
            rules,
            min_score: self.min_score,
            min_confidence: self.min_confidence,
        })
    }
}

impl Recognizer {
    /// Classify a file by its name (extension is ignored).
    pub fn classify(&self, file_name: &str) -> RecognitionResult {
        let stem = std::path::Path::new(file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(file_name);
        let tokens = tokenize(stem);
        let full = tokens.join(" ");

        let mut scores: HashMap<SemanticRole, f64> = HashMap::new();

        for rule in &self.rules {
            let mut gain = 0.0;

            let regex_hit = rule.regex.is_match(&full)
                || tokens.iter().any(|t| rule.regex.is_match(t));
            if regex_hit {
                gain += rule.weight;
            }

            if let Some(word) = &rule.fuzzy_word {
                let best_fuzzy = tokens
                    .iter()
                    .filter(|t| t.len() >= 4)
                    .filter_map(|t| {
                        if *t == *word {
                            return None; // exact hit already counted by regex
                        }
                        let dist = levenshtein(t, word);
                        let allowed = if word.len() <= 5 { 1 } else { 2 };
                        (dist > 0 && dist <= allowed).then(|| {
                            1.0 - dist as f64 / word.chars().count().max(t.chars().count()) as f64
                        })
                    })
                    .fold(0.0_f64, f64::max);
                if best_fuzzy > 0.0 {
                    gain += rule.weight * 0.7 * best_fuzzy;
                }
            }

            if gain != 0.0 {
                let signed = if rule.negative { -gain } else { gain };
                *scores.entry(rule.role).or_insert(0.0) += signed;
            }
        }

        let mut ranked: Vec<(SemanticRole, f64)> = scores
            .into_iter()
            .filter(|(_, s)| *s > 0.0)
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.id().cmp(b.0.id())));

        let (best_role, best_score) = ranked
            .first()
            .map(|(r, s)| (*r, *s))
            .unwrap_or((SemanticRole::Unknown, 0.0));
        if best_score < self.min_score {
            return RecognitionResult {
                role: SemanticRole::Unknown,
                confidence: 0.0,
                scores: ranked,
            };
        }
        let second = ranked.get(1).map(|(_, s)| *s).unwrap_or(0.0);
        let confidence = if second <= 0.0 {
            1.0
        } else {
            best_score / (best_score + second)
        };

        if confidence < self.min_confidence {
            RecognitionResult {
                role: SemanticRole::Unknown,
                confidence,
                scores: ranked,
            }
        } else {
            RecognitionResult {
                role: best_role,
                confidence,
                scores: ranked,
            }
        }
    }
}

/// Split a file stem into lowercase tokens.
///
/// Handles separators (`_`, `-`, `.`, spaces), camelCase (`BaseColor` →
/// `base`, `color`) and letter/digit boundaries (`Rough2K` → `rough`, `2`,
/// `k`). Digits-only tokens are kept in place (they may number the texture
/// set in the name) but usually carry no meaning.
pub fn tokenize(stem: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = stem.chars().collect();

    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if !cur.is_empty() {
            out.push(std::mem::take(cur));
        }
    };

    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            flush(&mut current, &mut tokens);
            continue;
        }
        let prev = i.checked_sub(1).map(|j| chars[j]);
        let next = chars.get(i + 1).copied();
        let boundary = match prev {
            Some(p) => {
                // lower/digit -> upper: BaseColor
                ((p.is_lowercase() || p.is_numeric()) && ch.is_uppercase())
                    // acronym -> word: AOTexture -> AO, Texture
                    || (p.is_uppercase() && ch.is_uppercase() && next.is_some_and(|n| n.is_lowercase()))
                    // letter/digit boundary: Rough2K
                    || (p.is_alphabetic() != ch.is_alphabetic() && (p.is_numeric() || ch.is_numeric()))
            }
            None => false,
        };
        if boundary {
            flush(&mut current, &mut tokens);
        }
        current.extend(ch.to_lowercase());
    }
    flush(&mut current, &mut tokens);
    tokens
}

/// Classic Levenshtein distance on chars.
fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec() -> Recognizer {
        RuleSet::builtin().compile().unwrap()
    }

    fn role(name: &str) -> SemanticRole {
        rec().classify(name).role
    }

    #[test]
    fn tokenize_handles_separators_and_camel_case() {
        assert_eq!(
            tokenize("T_Metal_BaseColor_2K"),
            vec!["t", "metal", "base", "color", "2", "k"]
        );
        assert_eq!(tokenize("AOTexture"), vec!["ao", "texture"]);
        assert_eq!(tokenize("rough-02"), vec!["rough", "02"]);
    }

    #[test]
    fn recognizes_common_english_names() {
        assert_eq!(role("T_Metal_Albedo.png"), SemanticRole::BaseColor);
        assert_eq!(role("metal_plate_BaseColor.png"), SemanticRole::BaseColor);
        assert_eq!(role("Metal_plate_Roughness.png"), SemanticRole::Roughness);
        assert_eq!(role("M_Metal_002_Metallic.png"), SemanticRole::Metallic);
        assert_eq!(role("concrete_ao.png"), SemanticRole::AmbientOcclusion);
        assert_eq!(role("brick_AmbientOcclusion.png"), SemanticRole::AmbientOcclusion);
        assert_eq!(role("specular.png"), SemanticRole::Specular);
        assert_eq!(role("Glass_Glossiness.tga"), SemanticRole::Glossiness);
        assert_eq!(role("wood_height.png"), SemanticRole::Height);
        assert_eq!(role("brick_normal.png"), SemanticRole::Normal);
        assert_eq!(role("leaf_opacity.png"), SemanticRole::Opacity);
        assert_eq!(role("lamp_Emissive.png"), SemanticRole::Emissive);
    }

    #[test]
    fn recognizes_short_and_russian_names() {
        assert_eq!(role("rock_AO_2k.png"), SemanticRole::AmbientOcclusion);
        assert_eq!(role("rock_R_2k.png"), SemanticRole::Unknown); // too short to trust
        assert_eq!(role("rock_RGH.png"), SemanticRole::Roughness);
        assert_eq!(role("камень_шероховатость.png"), SemanticRole::Roughness);
        assert_eq!(role("камень_металлик.png"), SemanticRole::Metallic);
        assert_eq!(role("камень_затенение.png"), SemanticRole::AmbientOcclusion);
        assert_eq!(role("камень_спекуляр.png"), SemanticRole::Specular);
        assert_eq!(role("камень_альбедо.png"), SemanticRole::BaseColor);
    }

    #[test]
    fn recognizes_real_world_naming_schemes() {
        // Quixel / Megascans style
        assert_eq!(role("T_Rock_BaseColor_2K.png"), SemanticRole::BaseColor);
        assert_eq!(role("T_Rock_Roughness_2K.png"), SemanticRole::Roughness);
        assert_eq!(role("T_Rock_Metalness_2K.png"), SemanticRole::Metallic);
        assert_eq!(role("T_Rock_AO_2K.png"), SemanticRole::AmbientOcclusion);
        assert_eq!(role("T_Rock_Normal_2K.png"), SemanticRole::Normal);
        // ambientCG style
        assert_eq!(role("Bricks075A_2K-JPG_Color.jpg"), SemanticRole::BaseColor);
        assert_eq!(
            role("Bricks075A_2K-JPG_AmbientOcclusion.jpg"),
            SemanticRole::AmbientOcclusion
        );
        assert_eq!(role("Bricks075A_2K-JPG_Roughness.jpg"), SemanticRole::Roughness);
        assert_eq!(role("Bricks075A_2K-JPG_Metalness.jpg"), SemanticRole::Metallic);
        assert_eq!(role("Bricks075A_2K-JPG_Displacement.jpg"), SemanticRole::Height);
        // Poly Haven style
        assert_eq!(role("brick_wall_02_diff_2k.jpg"), SemanticRole::BaseColor);
        assert_eq!(role("brick_wall_02_rough_2k.jpg"), SemanticRole::Roughness);
        assert_eq!(role("brick_wall_02_nor_gl_2k.jpg"), SemanticRole::Normal);
        assert_eq!(role("brick_wall_02_disp_2k.jpg"), SemanticRole::Height);
        assert_eq!(role("brick_wall_02_arm_2k.jpg"), SemanticRole::Unknown); // packed, ambiguous
        // textures.com style and short tokens
        assert_eq!(role("Metal_Plate_02_Specular.jpg"), SemanticRole::Specular);
        assert_eq!(role("wood_planks_col.png"), SemanticRole::BaseColor);
        assert_eq!(role("wood_planks_opacity.png"), SemanticRole::Opacity);
        assert_eq!(role("rubble_mask.tga"), SemanticRole::Opacity);
        // Unity Smoothness is inverse roughness -> detected as Glossiness
        assert_eq!(role("unity_metal_Smoothness.png"), SemanticRole::Glossiness);
        assert_eq!(role("Glass_gloss.png"), SemanticRole::Glossiness);
    }

    #[test]
    fn fuzzy_tolerates_typos() {
        assert_eq!(role("wood_roughnes.png"), SemanticRole::Roughness);
        assert_eq!(role("wood_albedoo.png"), SemanticRole::BaseColor);
        assert_eq!(role("wood_metallicc.png"), SemanticRole::Metallic);
    }

    #[test]
    fn ambiguous_or_unrelated_names_are_unknown() {
        let r = rec().classify("metal_rough.png");
        // metal (0.5) vs "rough" (0.8): still roughness, just less certain
        assert_eq!(r.role, SemanticRole::Roughness);
        assert_eq!(role("random_file_001.png"), SemanticRole::Unknown);
        assert_eq!(role("preview.png"), SemanticRole::Unknown);
    }

    #[test]
    fn user_rules_extend_the_set() {
        let mut set = RuleSet::builtin();
        set.rules.push(RecognitionRule {
            role: SemanticRole::Roughness,
            pattern: "микрошерох".to_string(),
            weight: 1.0,
            negative: false,
            fuzzy: false,
            note: "custom".to_string(),
        });
        let recognizer = set.compile().unwrap();
        assert_eq!(
            recognizer.classify("камень_микрошерох.png").role,
            SemanticRole::Roughness
        );
    }

    #[test]
    fn negative_rules_subtract() {
        let mut set = RuleSet::builtin();
        set.rules.push(RecognitionRule {
            role: SemanticRole::Metallic,
            pattern: "^metal$".to_string(),
            weight: 1.0,
            negative: true,
            fuzzy: false,
            note: String::new(),
        });
        let recognizer = set.compile().unwrap();
        // "metal" no longer pulls toward metallic
        assert_eq!(
            recognizer.classify("metal_plate.png").role,
            SemanticRole::Unknown
        );
    }

    #[test]
    fn invalid_pattern_is_reported() {
        let mut set = RuleSet::builtin();
        set.rules.push(RecognitionRule {
            role: SemanticRole::Height,
            pattern: "(".to_string(),
            weight: 1.0,
            negative: false,
            fuzzy: false,
            note: String::new(),
        });
        assert!(matches!(set.compile(), Err(RuleSetError::InvalidPattern { .. })));
    }
}
