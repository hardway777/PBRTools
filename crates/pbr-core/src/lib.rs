//! Core of PBR Tools. Knows nothing about any UI framework.
//!
//! Layers:
//! - [`role`]      — semantic meaning of a texture (albedo, roughness, ...)
//! - [`recognize`] — fuzzy detection of a role by file name, with user-editable rules
//! - [`preset`]    — how output channels R/G/B/A are assembled from source roles
//! - [`pack`]      — actual pixel operations

pub mod normal_map;
pub mod pack;
pub mod preset;
pub mod recognize;
pub mod role;

pub use pack::{
    PackError, Plane, combine_planes, encode_plane, encode_rgba, load_rgba, save_plane, save_rgba,
};
pub use preset::{
    ChannelLayout, ChannelMapping, ChannelSource, Extraction, OutputFormat, OutputSettings, Preset,
};
pub use normal_map::{
    HeightField, MAX_DEBAND_STRENGTH, MAX_DEBAND_THRESHOLD, MAX_RADIUS, MAX_SMOOTHING,
    MIN_DEBAND_STRENGTH, MIN_DEBAND_THRESHOLD, MIN_STRENGTH, NormalFormat, NormalMapParams, NormalMethod,
    NormalPreset, center_crop, height_to_rgba, load_height, normal_map, preprocess,
};
pub use recognize::{RecognitionResult, RecognitionRule, Recognizer, RuleSet, RuleSetError};
pub use role::SemanticRole;
