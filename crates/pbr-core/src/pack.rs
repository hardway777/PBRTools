use std::io::Cursor;
use std::path::Path;

use image::{DynamicImage, ImageError, ImageFormat, RgbaImage};

use crate::preset::{Extraction, OutputFormat};

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("failed to read or write image: {0}")]
    Image(#[from] ImageError),
    #[error("channel size mismatch: expected {expected_width}x{expected_height}, got {got_width}x{got_height}")]
    SizeMismatch {
        expected_width: u32,
        expected_height: u32,
        got_width: u32,
        got_height: u32,
    },
    #[error("image is empty (0x0)")]
    EmptyImage,
    #[error("unsupported output format: {0}")]
    UnsupportedFormat(OutputFormat),
}

/// A single-channel 8-bit plane, the working unit of channel packing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plane {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Plane {
    pub fn constant(width: u32, height: u32, value: u8) -> Self {
        Self {
            width,
            height,
            data: vec![value; (width as usize) * (height as usize)],
        }
    }

    /// Extract a plane from an RGBA image and optionally invert it.
    pub fn from_rgba(img: &RgbaImage, extract: Extraction, invert: bool) -> Self {
        let (width, height) = img.dimensions();
        let data = img
            .pixels()
            .map(|p| {
                let value = match extract {
                    Extraction::R => p[0],
                    Extraction::G => p[1],
                    Extraction::B => p[2],
                    Extraction::A => p[3],
                    Extraction::Luminance => {
                        // Rec. 709
                        let l = 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
                        l.round().clamp(0.0, 255.0) as u8
                    }
                };
                if invert { 255 - value } else { value }
            })
            .collect();
        Self { width, height, data }
    }

    pub fn inverted(&self) -> Self {
        Self {
            width: self.width,
            height: self.height,
            data: self.data.iter().map(|v| 255 - v).collect(),
        }
    }
}

/// Combine four single-channel planes into an RGBA image.
/// All planes must have the same non-zero size.
pub fn combine_planes(r: &Plane, g: &Plane, b: &Plane, a: &Plane) -> Result<RgbaImage, PackError> {
    let (w, h) = (r.width, r.height);
    if w == 0 || h == 0 {
        return Err(PackError::EmptyImage);
    }
    for plane in [g, b, a] {
        if (plane.width, plane.height) != (w, h) {
            return Err(PackError::SizeMismatch {
                expected_width: w,
                expected_height: h,
                got_width: plane.width,
                got_height: plane.height,
            });
        }
    }
    let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for i in 0..(w as usize) * (h as usize) {
        out.extend_from_slice(&[r.data[i], g.data[i], b.data[i], a.data[i]]);
    }
    RgbaImage::from_raw(w, h, out).ok_or(PackError::EmptyImage)
}

/// Load any supported image into RGBA8.
pub fn load_rgba(path: &Path) -> Result<RgbaImage, PackError> {
    let img = image::open(path)?;
    Ok(match img {
        DynamicImage::ImageRgba8(buf) => buf,
        other => other.to_rgba8(),
    })
}

fn image_format(format: OutputFormat) -> ImageFormat {
    match format {
        OutputFormat::Png => ImageFormat::Png,
        OutputFormat::Tga => ImageFormat::Tga,
        OutputFormat::Tiff => ImageFormat::Tiff,
    }
}

/// Encode an RGBA image into the requested format (in memory).
pub fn encode_rgba(img: &RgbaImage, format: OutputFormat) -> Result<Vec<u8>, PackError> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img.clone()).write_to(&mut out, image_format(format))?;
    Ok(out.into_inner())
}

/// Save an RGBA image to `path`, choosing the format explicitly by `format`.
pub fn save_rgba(img: &RgbaImage, path: &Path, format: OutputFormat) -> Result<(), PackError> {
    let bytes = encode_rgba(img, format)?;
    std::fs::write(path, bytes)
        .map_err(|e| PackError::Image(ImageError::IoError(e)))?;
    Ok(())
}

/// Encode a single-channel plane as an 8-bit grayscale image (in memory).
pub fn encode_plane(plane: &Plane, format: OutputFormat) -> Result<Vec<u8>, PackError> {
    if plane.width == 0 || plane.height == 0 {
        return Err(PackError::EmptyImage);
    }
    let img = image::GrayImage::from_raw(plane.width, plane.height, plane.data.clone())
        .ok_or(PackError::EmptyImage)?;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageLuma8(img).write_to(&mut out, image_format(format))?;
    Ok(out.into_inner())
}

/// Save a single-channel plane as an 8-bit grayscale image.
pub fn save_plane(plane: &Plane, path: &Path, format: OutputFormat) -> Result<(), PackError> {
    let bytes = encode_plane(plane, format)?;
    std::fs::write(path, bytes).map_err(|e| PackError::Image(ImageError::IoError(e)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(pixels: &[[u8; 4]]) -> RgbaImage {
        RgbaImage::from_fn(pixels.len() as u32, 1, |x, _| {
            let p = pixels[x as usize];
            image::Rgba(p)
        })
    }

    #[test]
    fn extracts_channels_and_luminance() {
        let img = img(&[[255, 0, 0, 128], [0, 255, 0, 255]]);
        let r = Plane::from_rgba(&img, Extraction::R, false);
        assert_eq!(r.data, vec![255, 0]);
        let a = Plane::from_rgba(&img, Extraction::A, false);
        assert_eq!(a.data, vec![128, 255]);
        let l = Plane::from_rgba(&img, Extraction::Luminance, false);
        // 0.2126*255 = 54.2, 0.7152*255 = 182.4
        assert_eq!(l.data, vec![54, 182]);
        let inv = Plane::from_rgba(&img, Extraction::R, true);
        assert_eq!(inv.data, vec![0, 255]);
    }

    #[test]
    fn combines_planes_into_rgba() {
        let r = Plane { width: 2, height: 1, data: vec![10, 20] };
        let g = Plane { width: 2, height: 1, data: vec![30, 40] };
        let b = Plane { width: 2, height: 1, data: vec![50, 60] };
        let a = Plane { width: 2, height: 1, data: vec![70, 80] };
        let out = combine_planes(&r, &g, &b, &a).unwrap();
        assert_eq!(out.dimensions(), (2, 1));
        assert_eq!(out.get_pixel(0, 0).0, [10, 30, 50, 70]);
        assert_eq!(out.get_pixel(1, 0).0, [20, 40, 60, 80]);
    }

    #[test]
    fn size_mismatch_is_an_error() {
        let r = Plane::constant(2, 2, 0);
        let g = Plane::constant(2, 1, 0);
        let b = Plane::constant(2, 2, 0);
        let a = Plane::constant(2, 2, 0);
        assert!(matches!(
            combine_planes(&r, &g, &b, &a),
            Err(PackError::SizeMismatch { .. })
        ));
    }

    #[test]
    fn png_roundtrip_preserves_rgba() {
        let src = img(&[[1, 2, 3, 4], [250, 251, 252, 253]]);
        let bytes = encode_rgba(&src, OutputFormat::Png).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (2, 1));
        assert_eq!(decoded.get_pixel(0, 0).0, [1, 2, 3, 4]);
        assert_eq!(decoded.get_pixel(1, 0).0, [250, 251, 252, 253]);
    }

    #[test]
    fn gray_plane_png_roundtrip_keeps_single_channel() {
        let plane = Plane { width: 2, height: 1, data: vec![0, 173] };
        let bytes = encode_plane(&plane, OutputFormat::Png).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert!(matches!(decoded, DynamicImage::ImageLuma8(_)));
        let gray = decoded.to_luma8();
        assert_eq!(gray.dimensions(), (2, 1));
        assert_eq!(gray.get_pixel(0, 0).0[0], 0);
        assert_eq!(gray.get_pixel(1, 0).0[0], 173);
    }

    #[test]
    fn gray_plane_tga_and_tiff_roundtrip() {
        let plane = Plane { width: 2, height: 1, data: vec![7, 200] };
        let tga = encode_plane(&plane, OutputFormat::Tga).unwrap();
        let dec = image::load_from_memory_with_format(&tga, ImageFormat::Tga)
            .unwrap()
            .to_luma8();
        assert_eq!(dec.get_pixel(0, 0).0[0], 7);
        assert_eq!(dec.get_pixel(1, 0).0[0], 200);
        let tiff = encode_plane(&plane, OutputFormat::Tiff).unwrap();
        let dec = image::load_from_memory_with_format(&tiff, ImageFormat::Tiff)
            .unwrap()
            .to_luma8();
        assert_eq!(dec.get_pixel(0, 0).0[0], 7);
        assert_eq!(dec.get_pixel(1, 0).0[0], 200);
    }

    #[test]
    fn tga_roundtrip_preserves_rgb() {
        let src = img(&[[10, 20, 30, 255], [40, 50, 60, 255]]);
        let bytes = encode_rgba(&src, OutputFormat::Tga).unwrap();
        // TGA has no magic bytes, so the format has to be named explicitly.
        let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::Tga)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.get_pixel(1, 0).0[..3], [40, 50, 60]);
    }
}
