//! Normal map generation from a height map.
//!
//! Supports several gradient methods, OpenGL / DirectX green-channel
//! convention, configurable kernel radius, pre-smoothing, strength, height
//! inversion and optional writing of the height into the alpha channel.
//!
//! Heavy work is parallelized over output rows with rayon.

use std::path::Path;

use image::{DynamicImage, RgbaImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::pack::PackError;

/// Height values in `0..=1`, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct HeightField {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
}

/// Gradient operator used to build the normal map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NormalMethod {
    /// Simple central difference: only the two neighbours on each axis.
    #[default]
    #[serde(rename = "central_difference")]
    CentralDifference,
    /// Prewitt 3×3 (all weights equal).
    #[serde(rename = "prewitt")]
    Prewitt,
    /// Sobel 3×3 (weights 1-2-1).
    #[serde(rename = "sobel")]
    Sobel,
    /// Scharr 3×3 (weights 3-10-3): more isotropic, smoother than Sobel.
    #[serde(rename = "scharr")]
    Scharr,
}

impl NormalMethod {
    pub const ALL: [NormalMethod; 4] = [
        NormalMethod::CentralDifference,
        NormalMethod::Prewitt,
        NormalMethod::Sobel,
        NormalMethod::Scharr,
    ];

    pub fn id(self) -> &'static str {
        match self {
            NormalMethod::CentralDifference => "central_difference",
            NormalMethod::Prewitt => "prewitt",
            NormalMethod::Sobel => "sobel",
            NormalMethod::Scharr => "scharr",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            NormalMethod::CentralDifference => "Центральные разности",
            NormalMethod::Prewitt => "Prewitt",
            NormalMethod::Sobel => "Sobel",
            NormalMethod::Scharr => "Scharr",
        }
    }
}

/// Green-channel convention of the resulting tangent-space normal map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NormalFormat {
    /// Y up (OpenGL, Blender, glTF, Unity before flips, most engines' default).
    #[default]
    #[serde(rename = "opengl")]
    OpenGl,
    /// Y down (DirectX, Unreal Engine).
    #[serde(rename = "directx")]
    DirectX,
}

impl NormalFormat {
    pub const ALL: [NormalFormat; 2] = [NormalFormat::OpenGl, NormalFormat::DirectX];

    pub fn id(self) -> &'static str {
        match self {
            NormalFormat::OpenGl => "opengl",
            NormalFormat::DirectX => "directx",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            NormalFormat::OpenGl => "OpenGL (Y вверх)",
            NormalFormat::DirectX => "DirectX (Y вниз)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NormalMapParams {
    pub method: NormalMethod,
    pub format: NormalFormat,
    /// Kernel radius in pixels (1 = 3×3). Larger values widen the gradient
    /// and produce softer, broader slopes.
    pub radius: u32,
    /// Pre-smoothing box-blur radius in pixels (0 = off). Makes the result
    /// smoother, removes noise from the height map.
    pub smoothing: u32,
    /// Edge-aware "smart" smoothing (de-banding): removes quantization
    /// staircases on smooth ramps while keeping real height edges sharp.
    pub deband: bool,
    /// Smart smoothing strength: radius of the averaging window in pixels
    /// (1..=MAX_DEBAND_STRENGTH). Larger = smoother plateaus and ramps.
    pub deband_strength: f32,
    /// Smart smoothing threshold in height units (0..=MAX_DEBAND_THRESHOLD):
    /// neighbouring pixels that differ by more than this are treated as an
    /// edge, and smoothing never crosses it.
    pub deband_threshold: f32,
    /// Normal strength multiplier (1.0 = neutral).
    pub strength: f32,
    /// Upper limit of the strength slider (UI parameter, kept in presets).
    pub strength_max: f32,
    /// Invert the height (1 - h) before processing.
    pub invert_height: bool,
    /// Stretch the height range to the full 0..1 before processing
    /// (brightness normalization): gives the same relief regardless of how
    /// much of the 8/16-bit range the source actually uses.
    pub normalize: bool,
    /// Write the processed height into the output alpha channel.
    pub height_in_alpha: bool,
}

impl Default for NormalMapParams {
    fn default() -> Self {
        Self {
            method: NormalMethod::Sobel,
            format: NormalFormat::OpenGl,
            radius: 1,
            smoothing: 0,
            deband: false,
            deband_strength: 3.0,
            deband_threshold: 0.04,
            strength: 1.0,
            strength_max: 5.0,
            invert_height: false,
            normalize: false,
            height_in_alpha: false,
        }
    }
}

pub const MAX_RADIUS: u32 = 8;
pub const MAX_SMOOTHING: u32 = 8;
pub const MIN_STRENGTH: f32 = 0.01;
pub const MIN_STRENGTH_MAX: f32 = 0.5;
pub const MAX_STRENGTH_MAX: f32 = 50.0;
pub const MIN_DEBAND_STRENGTH: f32 = 1.0;
pub const MAX_DEBAND_STRENGTH: f32 = 8.0;
pub const MIN_DEBAND_THRESHOLD: f32 = 0.002;
pub const MAX_DEBAND_THRESHOLD: f32 = 0.5;

impl NormalMapParams {
    /// Clamp the parameters into their valid ranges.
    pub fn sanitized(&self) -> NormalMapParams {
        let mut p = self.clone();
        p.radius = p.radius.clamp(1, MAX_RADIUS);
        p.smoothing = p.smoothing.min(MAX_SMOOTHING);
        p.deband_strength = if p.deband_strength.is_finite() {
            p.deband_strength.clamp(MIN_DEBAND_STRENGTH, MAX_DEBAND_STRENGTH)
        } else {
            Self::default().deband_strength
        };
        p.deband_threshold = if p.deband_threshold.is_finite() {
            p.deband_threshold.clamp(MIN_DEBAND_THRESHOLD, MAX_DEBAND_THRESHOLD)
        } else {
            Self::default().deband_threshold
        };
        p.strength_max = if p.strength_max.is_finite() {
            p.strength_max.clamp(MIN_STRENGTH_MAX, MAX_STRENGTH_MAX)
        } else {
            Self::default().strength_max
        };
        p.strength = if p.strength.is_finite() {
            p.strength.clamp(MIN_STRENGTH, p.strength_max)
        } else {
            1.0
        };
        p
    }
}

/// A named set of normal-map parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalPreset {
    pub name: String,
    #[serde(default)]
    pub builtin: bool,
    pub params: NormalMapParams,
}

impl NormalPreset {
    fn new(name: &str, builtin: bool, params: NormalMapParams) -> Self {
        Self {
            name: name.to_string(),
            builtin,
            params: params.sanitized(),
        }
    }

    pub fn builtins() -> Vec<NormalPreset> {
        vec![
            NormalPreset::new("Стандарт", true, NormalMapParams::default()),
            NormalPreset::new(
                "DirectX (Unreal)",
                true,
                NormalMapParams {
                    format: NormalFormat::DirectX,
                    ..NormalMapParams::default()
                },
            ),
            NormalPreset::new(
                "Мягкий рельеф",
                true,
                NormalMapParams {
                    method: NormalMethod::Scharr,
                    radius: 3,
                    smoothing: 1,
                    deband: true,
                    strength: 2.0,
                    strength_max: 5.0,
                    ..NormalMapParams::default()
                },
            ),
            NormalPreset::new(
                "Чёткие грани",
                true,
                NormalMapParams {
                    method: NormalMethod::Sobel,
                    radius: 1,
                    smoothing: 0,
                    deband: false,
                    strength: 3.0,
                    strength_max: 5.0,
                    ..NormalMapParams::default()
                },
            ),
        ]
    }
}

/// Load a height map as normalized `f32` values. Supports 8/16-bit
/// grayscale/RGB(A) images and 32-bit float images; the first channel or
/// luminance is used.
pub fn load_height(path: &Path) -> Result<HeightField, PackError> {
    let img = image::open(path)?;
    let (width, height) = (img.width(), img.height());
    if width == 0 || height == 0 {
        return Err(PackError::EmptyImage);
    }
    let data: Vec<f32> = match &img {
        DynamicImage::ImageLuma8(buf) => buf.pixels().map(|p| p.0[0] as f32 / 255.0).collect(),
        DynamicImage::ImageLumaA8(buf) => buf.pixels().map(|p| p.0[0] as f32 / 255.0).collect(),
        DynamicImage::ImageRgb8(buf) => buf
            .pixels()
            .map(|p| luma8(p.0[0], p.0[1], p.0[2]))
            .collect(),
        DynamicImage::ImageRgba8(buf) => buf
            .pixels()
            .map(|p| luma8(p.0[0], p.0[1], p.0[2]))
            .collect(),
        DynamicImage::ImageLuma16(buf) => buf.pixels().map(|p| p.0[0] as f32 / 65535.0).collect(),
        DynamicImage::ImageLumaA16(buf) => buf.pixels().map(|p| p.0[0] as f32 / 65535.0).collect(),
        DynamicImage::ImageRgb16(buf) => buf
            .pixels()
            .map(|p| luma16(p.0[0], p.0[1], p.0[2]))
            .collect(),
        DynamicImage::ImageRgba16(buf) => buf
            .pixels()
            .map(|p| luma16(p.0[0], p.0[1], p.0[2]))
            .collect(),
        DynamicImage::ImageRgb32F(buf) => buf
            .pixels()
            .map(|p| clamp01(0.2126 * p.0[0] + 0.7152 * p.0[1] + 0.0722 * p.0[2]))
            .collect(),
        DynamicImage::ImageRgba32F(buf) => buf
            .pixels()
            .map(|p| clamp01(0.2126 * p.0[0] + 0.7152 * p.0[1] + 0.0722 * p.0[2]))
            .collect(),
        other => {
            let rgba = other.to_rgba8();
            rgba.pixels().map(|p| luma8(p.0[0], p.0[1], p.0[2])).collect()
        }
    };
    Ok(HeightField {
        width,
        height,
        data,
    })
}

fn luma8(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

fn luma16(r: u16, g: u16, b: u16) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 65535.0
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// Gradients are computed on normalized height; scaling by 256 keeps the
/// familiar 8-bit "one gray level per pixel ≈ 45°" feel and makes the result
/// consistent between 8-bit and 16-bit sources.
const GRADIENT_SCALE: f32 = 256.0;

/// Build a tangent-space normal map (RGBA8) from a height field.
///
/// Memory layout of the result matches the input dimensions. Alpha is 255
/// unless `params.height_in_alpha` is set, in which case it holds the
/// processed height (after inversion/smoothing).
/// Working height after the pre-processing stage: clamp/invert, optional box
/// smoothing and optional edge-aware de-banding. This is what gradients are
/// taken from and what lands in the alpha channel.
pub fn preprocess(field: &HeightField, params: &NormalMapParams) -> HeightField {
    let w = field.width as usize;
    let h = field.height as usize;
    let params = params.sanitized();
    let mut data: Vec<f32> = field
        .data
        .iter()
        .map(|&v| {
            let v = v.clamp(0.0, 1.0);
            if params.invert_height { 1.0 - v } else { v }
        })
        .collect();
    if params.normalize {
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for &v in &data {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        let span = hi - lo;
        if span > 1e-4 {
            for v in data.iter_mut() {
                *v = (*v - lo) / span;
            }
        }
    }
    if params.smoothing > 0 {
        data = box_blur(&data, w, h, params.smoothing as usize);
    }
    if params.deband {
        data = smart_smooth(&data, w, h, params.deband_strength, params.deband_threshold);
    }
    HeightField {
        width: field.width,
        height: field.height,
        data,
    }
}

/// Convert a height field to an 8-bit grayscale RGBA image (for previews).
pub fn height_to_rgba(field: &HeightField) -> RgbaImage {
    let mut out = vec![0u8; (field.width * field.height * 4) as usize];
    for (i, &v) in field.data.iter().enumerate() {
        let g = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        out[i * 4] = g;
        out[i * 4 + 1] = g;
        out[i * 4 + 2] = g;
        out[i * 4 + 3] = 255;
    }
    RgbaImage::from_raw(field.width, field.height, out).expect("buffer matches dimensions")
}

/// Center crop to at most `side` pixels on each axis (for quick previews).
pub fn center_crop(field: &HeightField, side: u32) -> HeightField {
    let w = field.width;
    let h = field.height;
    let cw = w.min(side.max(1));
    let ch = h.min(side.max(1));
    let x0 = (w - cw) / 2;
    let y0 = (h - ch) / 2;
    let mut data = Vec::with_capacity((cw * ch) as usize);
    for y in y0..y0 + ch {
        let row = (y * w + x0) as usize;
        data.extend_from_slice(&field.data[row..row + cw as usize]);
    }
    HeightField {
        width: cw,
        height: ch,
        data,
    }
}

pub fn normal_map(field: &HeightField, params: &NormalMapParams) -> RgbaImage {
    let w = field.width as usize;
    let h = field.height as usize;
    let params = params.sanitized();
    let radius = params.radius as isize;
    let strength = params.strength.max(0.0) * GRADIENT_SCALE;
    let directx = params.format == NormalFormat::DirectX;

    // Prepare the working height: invert, smooth, de-band.
    let processed = preprocess(field, &params);
    let heights = processed.data;

    let mut out = vec![0u8; w * h * 4];
    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let (gx, gy) = gradient(&heights, w, h, x as isize, y as isize, radius, params.method);
            // OpenGL: +Y is up, image rows grow down => green follows +dh/dy_img.
            let mut nx = -gx * strength;
            let mut ny = gy * strength;
            if directx {
                ny = -ny;
            }
            let nz = 1.0_f32;
            let len = (nx * nx + ny * ny + nz * nz).sqrt();
            nx /= len;
            ny /= len;
            let nz = nz / len;

            let r = encode_channel(nx);
            let g = encode_channel(ny);
            let b = encode_channel(nz);
            let a = if params.height_in_alpha {
                (heights[y * w + x].clamp(0.0, 1.0) * 255.0).round() as u8
            } else {
                255
            };
            let i = x * 4;
            row[i] = r;
            row[i + 1] = g;
            row[i + 2] = b;
            row[i + 3] = a;
        }
    });

    RgbaImage::from_raw(field.width, field.height, out).expect("buffer size matches dimensions")
}

fn encode_channel(v: f32) -> u8 {
    ((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8
}

#[inline]
fn sample(h: &[f32], w: usize, hh: usize, x: isize, y: isize) -> f32 {
    let xi = x.clamp(0, w as isize - 1) as usize;
    let yi = y.clamp(0, hh as isize - 1) as usize;
    h[yi * w + xi]
}

fn gradient(
    h: &[f32],
    w: usize,
    hh: usize,
    x: isize,
    y: isize,
    r: isize,
    method: NormalMethod,
) -> (f32, f32) {
    let rf = r as f32;
    let s = |dx: isize, dy: isize| sample(h, w, hh, x + dx, y + dy);
    match method {
        NormalMethod::CentralDifference => {
            let gx = (s(r, 0) - s(-r, 0)) / (2.0 * rf);
            let gy = (s(0, r) - s(0, -r)) / (2.0 * rf);
            (gx, gy)
        }
        NormalMethod::Prewitt => {
            let gx = ((s(r, -r) + s(r, 0) + s(r, r)) - (s(-r, -r) + s(-r, 0) + s(-r, r)))
                / (6.0 * rf);
            let gy = ((s(-r, r) + s(0, r) + s(r, r)) - (s(-r, -r) + s(0, -r) + s(r, -r)))
                / (6.0 * rf);
            (gx, gy)
        }
        NormalMethod::Sobel => {
            let gx = ((s(r, -r) + 2.0 * s(r, 0) + s(r, r))
                - (s(-r, -r) + 2.0 * s(-r, 0) + s(-r, r)))
                / (8.0 * rf);
            let gy = ((s(-r, r) + 2.0 * s(0, r) + s(r, r))
                - (s(-r, -r) + 2.0 * s(0, -r) + s(r, -r)))
                / (8.0 * rf);
            (gx, gy)
        }
        NormalMethod::Scharr => {
            let gx = ((3.0 * s(r, -r) + 10.0 * s(r, 0) + 3.0 * s(r, r))
                - (3.0 * s(-r, -r) + 10.0 * s(-r, 0) + 3.0 * s(-r, r)))
                / (32.0 * rf);
            let gy = ((3.0 * s(-r, r) + 10.0 * s(0, r) + 3.0 * s(r, r))
                - (3.0 * s(-r, -r) + 10.0 * s(0, -r) + 3.0 * s(r, -r)))
                / (32.0 * rf);
            (gx, gy)
        }
    }
}

/// Edge-aware "smart" smoothing for de-banding.
///
/// Two steps, as the name suggests:
/// 1. Find edges: a pixel is an edge when it differs from a 4-neighbour by
///    more than `threshold` (height units, 0..1). Pixels connected through
///    non-edge links form a region.
/// 2. Smooth inside regions only: every pixel is replaced by a Gaussian
///    average of its neighbours *from the same region* within a radius of
///    `strength` pixels. Quantization stairs and noise on smooth ramps sit
///    inside one region and get blended into a smooth ramp, while real
///    height jumps stay sharp because averaging never crosses an edge.
fn smart_smooth(src: &[f32], w: usize, h: usize, strength: f32, threshold: f32) -> Vec<f32> {
    let radius = strength.round().clamp(MIN_DEBAND_STRENGTH, MAX_DEBAND_STRENGTH) as isize;
    let sigma = radius as f32 * 0.5;
    let inv_two_sigma2 = 1.0 / (2.0 * sigma * sigma);

    // 1. Connected regions through non-edge links (union-find, row-major).
    fn find(parent: &mut [u32], mut x: u32) -> u32 {
        while parent[x as usize] != x {
            let p = parent[x as usize];
            parent[x as usize] = parent[p as usize];
            x = p;
        }
        x
    }
    let mut parent: Vec<u32> = (0..(w * h) as u32).collect();
    fn union(parent: &mut [u32], a: u32, b: u32) {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra != rb {
            parent[ra.max(rb) as usize] = ra.min(rb);
        }
    }
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if x + 1 < w && (src[i] - src[i + 1]).abs() <= threshold {
                union(&mut parent, i as u32, (i + 1) as u32);
            }
            if y + 1 < h && (src[i] - src[i + w]).abs() <= threshold {
                union(&mut parent, i as u32, (i + w) as u32);
            }
        }
    }
    let mut labels = vec![0u32; w * h];
    for (i, slot) in labels.iter_mut().enumerate() {
        *slot = find(&mut parent, i as u32);
    }

    // Precompute the spatial Gaussian kernel.
    let side = (2 * radius + 1) as usize;
    let mut kernel = vec![0.0_f32; side * side];
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let d2 = (dx * dx + dy * dy) as f32;
            kernel[(dy + radius) as usize * side + (dx + radius) as usize] =
                (-d2 * inv_two_sigma2).exp();
        }
    }

    // 2. Region-restricted Gaussian average, parallel over rows.
    let mut out = vec![0.0_f32; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, slot) in row.iter_mut().enumerate() {
            let center = y * w + x;
            let label = labels[center];
            let mut sum = 0.0_f32;
            let mut wsum = 0.0_f32;
            for dy in -radius..=radius {
                let yy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                let krow = (dy + radius) as usize * side;
                for dx in -radius..=radius {
                    let xx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                    let j = yy * w + xx;
                    if labels[j] != label {
                        continue;
                    }
                    let k = kernel[krow + (dx + radius) as usize];
                    sum += src[j] * k;
                    wsum += k;
                }
            }
            *slot = if wsum > 0.0 { sum / wsum } else { src[center] };
        }
    });
    out
}

/// Separable box blur with edge clamping. Radius 0 returns a copy.
fn box_blur(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    if r == 0 {
        return src.to_vec();
    }
    let r = r as isize;
    let win = (2 * r + 1) as f32;

    // Horizontal pass: running sum per row.
    let mut tmp = vec![0.0_f32; w * h];
    tmp.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let base = y * w;
        let mut sum = 0.0_f32;
        for k in -r..=r {
            let x = k.clamp(0, w as isize - 1) as usize;
            sum += src[base + x];
        }
        for (x, slot) in row.iter_mut().enumerate() {
            *slot = sum / win;
            let out_x = (x as isize - r).clamp(0, w as isize - 1) as usize;
            let in_x = (x as isize + r + 1).clamp(0, w as isize - 1) as usize;
            sum += src[base + in_x] - src[base + out_x];
        }
    });

    // Vertical pass: parallel over rows, small radius so direct summation is
    // cache-friendly and fast enough even for 8K images.
    let mut out = vec![0.0_f32; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let y0 = (y as isize - r).max(0) as usize;
        let y1 = (y as isize + r).min(h as isize - 1) as usize;
        for (x, slot) in row.iter_mut().enumerate() {
            let mut sum = 0.0_f32;
            for yy in y0..=y1 {
                sum += tmp[yy * w + x];
            }
            *slot = sum / win;
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(w: u32, h: u32, f: impl Fn(u32, u32) -> f32) -> HeightField {
        let mut data = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                data.push(f(x, y));
            }
        }
        HeightField {
            width: w,
            height: h,
            data,
        }
    }

    #[test]
    fn flat_height_gives_flat_normal_and_opaque_alpha() {
        let f = field(4, 4, |_, _| 0.5);
        let img = normal_map(&f, &NormalMapParams::default());
        assert_eq!(img.dimensions(), (4, 4));
        let p = img.get_pixel(2, 2).0;
        assert_eq!((p[0], p[1], p[2], p[3]), (128, 128, 255, 255));
    }

    #[test]
    fn rising_to_the_right_tilts_red_left() {
        let f = field(5, 1, |x, _| x as f32 / 4.0);
        let img = normal_map(&f, &NormalMapParams::default());
        let p = img.get_pixel(2, 0).0;
        assert!(p[0] < 128, "red should tilt negative, got {}", p[0]);
        assert!((p[1] as i32 - 128).abs() <= 1, "no vertical tilt, got {}", p[1]);
        assert!(p[2] > 128, "blue should stay dominant, got {}", p[2]);
    }

    #[test]
    fn green_convention_differs_between_opengl_and_directx() {
        let f = field(1, 5, |_, y| y as f32 / 4.0); // rises downward
        let mut params = NormalMapParams::default();
        params.format = NormalFormat::OpenGl;
        let gl = normal_map(&f, &params).get_pixel(0, 2).0;
        params.format = NormalFormat::DirectX;
        let dx = normal_map(&f, &params).get_pixel(0, 2).0;
        assert!(gl[1] > 128, "OpenGL green should be above 128, got {}", gl[1]);
        assert!(dx[1] < 128, "DirectX green should be below 128, got {}", dx[1]);
        assert_eq!(gl[0], dx[0]);
        assert_eq!(gl[2], dx[2]);
    }

    #[test]
    fn height_can_be_written_into_alpha() {
        let f = field(2, 2, |x, y| if x == 0 && y == 0 { 1.0 } else { 0.0 });
        let mut params = NormalMapParams::default();
        params.height_in_alpha = true;
        let img = normal_map(&f, &params);
        assert_eq!(img.get_pixel(0, 0).0[3], 255);
        assert_eq!(img.get_pixel(1, 1).0[3], 0);
    }

    #[test]
    fn invert_height_flips_the_slope() {
        let f = field(5, 1, |x, _| x as f32 / 4.0);
        let base = normal_map(&f, &NormalMapParams::default()).get_pixel(2, 0).0;
        let mut params = NormalMapParams::default();
        params.invert_height = true;
        let inv = normal_map(&f, &params).get_pixel(2, 0).0;
        assert!(base[0] < 128 && inv[0] > 128);
        assert_eq!(base[2], inv[2]);
    }

    #[test]
    fn strength_increases_tilt() {
        let f = field(5, 1, |x, _| x as f32 / 4.0 * 0.02);
        let mut params = NormalMapParams::default();
        params.strength = 1.0;
        let weak = normal_map(&f, &params).get_pixel(2, 0).0;
        params.strength = 8.0;
        let strong = normal_map(&f, &params).get_pixel(2, 0).0;
        assert!((128 - strong[0] as i32) > (128 - weak[0] as i32));
    }

    #[test]
    fn all_methods_produce_valid_normals() {
        let f = field(7, 7, |x, y| {
            let dx = x as f32 - 3.0;
            let dy = y as f32 - 3.0;
            (1.0 - (dx * dx + dy * dy) / 18.0).max(0.0)
        });
        for method in NormalMethod::ALL {
            let mut params = NormalMapParams::default();
            params.method = method;
            let img = normal_map(&f, &params);
            let p = img.get_pixel(3, 3).0;
            assert_eq!(p[3], 255);
            // Reconstructed vector must be unit length.
            let nx = p[0] as f32 / 127.5 - 1.0;
            let ny = p[1] as f32 / 127.5 - 1.0;
            let nz = p[2] as f32 / 127.5 - 1.0;
            let len = (nx * nx + ny * ny + nz * nz).sqrt();
            assert!((len - 1.0).abs() < 0.03, "{method:?}: len {len}");
            assert!(p[2] >= 128, "z must point out of the surface");
        }
    }

    #[test]
    fn larger_radius_widens_the_gradient() {
        // A narrow 1px ridge: radius 1 gradient at the shoulder must be
        // steeper than with radius 4.
        let f = field(9, 1, |x, _| if x == 4 { 1.0 } else { 0.0 });
        let mut params = NormalMapParams::default();
        params.method = NormalMethod::CentralDifference;
        params.radius = 1;
        let near = normal_map(&f, &params).get_pixel(2, 0).0[0];
        params.radius = 4;
        let wide = normal_map(&f, &params).get_pixel(0, 0).0[0];
        // Radius 1 from x=2 does not reach the ridge at x=4; radius 4 sees it
        // from the very edge of the image.
        assert_eq!(near, 128, "radius 1 at distance 2 has no slope");
        assert!(wide < 128, "wide kernel reaches the ridge");
    }

    #[test]
    fn smoothing_reduces_noise_steepness() {
        let mut data = vec![0.5_f32; 9 * 9];
        data[4 * 9 + 4] = 1.0;
        let f = HeightField {
            width: 9,
            height: 9,
            data,
        };
        let mut params = NormalMapParams::default();
        params.strength = 2.0;
        let sharp = normal_map(&f, &params).get_pixel(3, 4).0[0];
        params.smoothing = 2;
        let smooth = normal_map(&f, &params).get_pixel(3, 4).0[0];
        assert!((128 - smooth as i32) < (128 - sharp as i32));
    }

    #[test]
    fn deband_smooths_quantization_stairs_but_keeps_edges() {
        // 8-bit-like ramp with visible steps (each step is 1/255 high over
        // 4 pixels) followed by a hard edge.
        let w = 40u32;
        let h = 5u32;
        let mut data = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let v = if x < 20 {
                    ((x / 4) as f32) / 255.0
                } else {
                    1.0
                };
                data.push(v);
            }
        }
        let field = HeightField { width: w, height: h, data };
        let mut params = NormalMapParams::default();
        params.deband = false;
        let plain = preprocess(&field, &params);
        params.deband = true;
        let smart = preprocess(&field, &params);

        // On the ramp the steps are gone: monotonic and strictly between
        // neighbours instead of flat plateaus.
        let mid = (2 * w + 10) as usize;
        assert!((smart.data[mid] - plain.data[mid]).abs() > 1e-4, "ramp should change");
        assert!(
            smart.data[mid - 1] < smart.data[mid] && smart.data[mid] < smart.data[mid + 1],
            "ramp must stay smooth and monotonic"
        );
        // Across the hard edge the jump stays sharp (>= 90% of the original).
        let before = smart.data[(2 * w + 19) as usize];
        let after = smart.data[(2 * w + 20) as usize];
        assert!(
            after - before > 0.6,
            "hard edge should survive, gap was {}",
            after - before
        );
    }

    #[test]
    fn smart_smoothing_threshold_controls_what_counts_as_an_edge() {
        // Ramp then a moderate jump (~0.22): a low threshold protects the
        // edge, a high threshold treats it as part of the ramp and blurs it.
        let w = 40u32;
        let h = 5u32;
        let mut data = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let v = if x < 20 { ((x / 4) as f32) / 255.0 } else { 0.3 };
                data.push(v);
            }
        }
        let field = HeightField { width: w, height: h, data };
        let mut params = NormalMapParams::default();
        params.deband = true;
        params.deband_strength = 3.0;
        params.deband_threshold = 0.04;
        let sharp_edge = preprocess(&field, &params);
        let gap = sharp_edge.data[(2 * w + 20) as usize] - sharp_edge.data[(2 * w + 19) as usize];
        assert!(gap > 0.18, "low threshold must keep the edge, gap {gap}");

        params.deband_threshold = 0.5;
        let soft_edge = preprocess(&field, &params);
        let gap2 = soft_edge.data[(2 * w + 20) as usize] - soft_edge.data[(2 * w + 19) as usize];
        assert!(gap2 < gap - 0.05, "high threshold should blur the edge: {gap2} vs {gap}");

        // Sanitized ranges.
        let mut p = NormalMapParams::default();
        assert_eq!(p.deband_strength, 3.0);
        assert_eq!(p.deband_threshold, 0.04);
        p.deband_strength = 100.0;
        p.deband_threshold = -1.0;
        let q = p.sanitized();
        assert_eq!(q.deband_strength, MAX_DEBAND_STRENGTH);
        assert_eq!(q.deband_threshold, MIN_DEBAND_THRESHOLD);
    }

    #[test]
    fn normalize_stretches_the_height_range_to_full() {
        // Low-contrast ramp 0.2..0.6: without normalization it stays cramped,
        // with it the processed height spans 0..1.
        let f = field(21, 5, |x, _| 0.2 + 0.02 * x as f32);
        let mut params = NormalMapParams::default();
        params.normalize = false;
        let plain = preprocess(&f, &params);
        assert!((plain.data[0] - 0.2).abs() < 1e-4);
        assert!((plain.data[20] - 0.6).abs() < 1e-4);

        params.normalize = true;
        let norm = preprocess(&f, &params);
        assert!(norm.data[0].abs() < 1e-4);
        assert!((norm.data[20] - 1.0).abs() < 1e-4);
        assert!((norm.data[10] - 0.5).abs() < 1e-4);

        // A flat image has no range to stretch and must not produce NaNs.
        let flat = field(4, 4, |_, _| 0.3);
        let out = preprocess(&flat, &params);
        assert!(out.data.iter().all(|v| (v - 0.3).abs() < 1e-6));
    }

    #[test]
    fn height_to_rgba_and_center_crop() {
        let f = field(9, 7, |x, y| (x + y) as f32 / 100.0);
        let img = height_to_rgba(&f);
        assert_eq!(img.dimensions(), (9, 7));
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 0, 255]);

        let crop = center_crop(&f, 3);
        assert_eq!((crop.width, crop.height), (3, 3));
        // Center of a 9x7 image starts at (3, 2).
        assert_eq!(crop.data[0], f.data[(2 * 9 + 3) as usize]);
        let small = center_crop(&f, 50);
        assert_eq!((small.width, small.height), (9, 7));
    }

    #[test]
    fn strength_is_clamped_to_strength_max_and_presets_ship() {
        let mut p = NormalMapParams::default();
        assert_eq!(p.strength_max, 5.0);
        p.strength = 9.0;
        assert_eq!(p.sanitized().strength, 5.0);
        p.strength_max = 1000.0;
        assert_eq!(p.sanitized().strength_max, MAX_STRENGTH_MAX);

        let presets = NormalPreset::builtins();
        assert!(presets.len() >= 2);
        assert!(presets.iter().all(|p| p.builtin));
        assert!(presets.iter().any(|p| p.params.format == NormalFormat::DirectX));
        // Every builtin survives a JSON round-trip.
        for preset in &presets {
            let json = serde_json::to_string(preset).unwrap();
            let back: NormalPreset = serde_json::from_str(&json).unwrap();
            assert_eq!(&back.params, &preset.params);
        }
    }

    #[test]
    fn params_use_stable_serde_names() {
        let json = r#"{
            "method": "sobel",
            "format": "directx",
            "radius": 2,
            "smoothing": 0,
            "strength": 1.0,
            "invert_height": false,
            "height_in_alpha": true
        }"#;
        let p: NormalMapParams = serde_json::from_str(json).unwrap();
        assert_eq!(p.method, NormalMethod::Sobel);
        assert_eq!(p.format, NormalFormat::DirectX);
        assert_eq!(p.radius, 2);
        assert!(p.height_in_alpha);
        for f in NormalFormat::ALL {
            let text = serde_json::to_string(&f).unwrap();
            assert_eq!(text, format!("\"{}\"", f.id()), "format id must match serde name");
        }
        for m in NormalMethod::ALL {
            let text = serde_json::to_string(&m).unwrap();
            assert_eq!(text, format!("\"{}\"", m.id()), "method id must match serde name");
        }
    }

    #[test]
    fn loads_16_bit_height_as_normalized_floats() {
        let dir = std::env::temp_dir().join(format!("pbr-normal-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("h16.png");
        let img: image::ImageBuffer<image::Luma<u16>, Vec<u16>> =
            image::ImageBuffer::from_fn(2, 1, |x, _| image::Luma([if x == 0 { 0 } else { 65535 }]));
        img.save(&path).unwrap();

        let f = load_height(&path).unwrap();
        assert_eq!((f.width, f.height), (2, 1));
        assert_eq!(f.data, vec![0.0, 1.0]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
