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
pub struct NormalMapParams {
    pub method: NormalMethod,
    pub format: NormalFormat,
    /// Kernel radius in pixels (1 = 3×3). Larger values widen the gradient
    /// and produce softer, broader slopes.
    pub radius: u32,
    /// Pre-smoothing box-blur radius in pixels (0 = off). Makes the result
    /// smoother, removes noise from the height map.
    pub smoothing: u32,
    /// Normal strength multiplier (1.0 = neutral).
    pub strength: f32,
    /// Invert the height (1 - h) before processing.
    pub invert_height: bool,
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
            strength: 1.0,
            invert_height: false,
            height_in_alpha: false,
        }
    }
}

pub const MAX_RADIUS: u32 = 8;
pub const MAX_SMOOTHING: u32 = 8;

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
pub fn normal_map(field: &HeightField, params: &NormalMapParams) -> RgbaImage {
    let w = field.width as usize;
    let h = field.height as usize;
    let radius = params.radius.clamp(1, MAX_RADIUS) as isize;
    let strength = params.strength.max(0.0) * GRADIENT_SCALE;
    let invert = params.invert_height;
    let directx = params.format == NormalFormat::DirectX;

    // Prepare the working height: invert and optionally smooth.
    let mut heights: Vec<f32> = field
        .data
        .iter()
        .map(|&v| if invert { 1.0 - v.clamp(0.0, 1.0) } else { v.clamp(0.0, 1.0) })
        .collect();
    if params.smoothing > 0 {
        heights = box_blur(&heights, w, h, params.smoothing.min(MAX_SMOOTHING) as usize);
    }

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
