//! Frame decoding and analysis: histogram + over/under-exposure mask.

use eframe::egui::{Color32, ColorImage};
use std::sync::Arc;

#[derive(Clone)]
pub struct Histogram {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub l: [u32; 256],
    pub total: u32,
}

impl Default for Histogram {
    fn default() -> Self {
        Histogram { r: [0; 256], g: [0; 256], b: [0; 256], l: [0; 256], total: 0 }
    }
}

/// A decoded RGB image ready for analysis.
#[derive(Clone)]
pub struct RgbImage {
    pub w: usize,
    pub h: usize,
    pub px: Arc<Vec<u8>>,
    /// Colour space of `px` (the file's own values; converted only for display)
    pub space: crate::colour::Space,
}

/// Result of analysing one frame.
pub struct Analyzed {
    pub image: ColorImage,
    pub mask: Option<ColorImage>,
    /// Focus-peaking overlay (in-focus edges), live view only
    pub peak: Option<ColorImage>,
    pub hist: Histogram,
    /// Fraction of pixels with at least one channel blown out / crushed.
    pub clip_hi: f32,
    pub clip_lo: f32,
}

/// Decode a JPEG, apply its EXIF orientation (so portrait shots stand upright) and
/// optionally downscale so the longest side is at most `max_dim`.
pub fn decode_jpeg(bytes: &[u8], max_dim: Option<u32>) -> Result<RgbImage, String> {
    decode_oriented(bytes, max_dim, None, None)
}

/// Like `decode_jpeg`, with a fallback orientation (EXIF value 1-8) and colour space
/// for JPEGs that carry none themselves, e.g. the preview embedded in a RAW file.
/// Untagged JPEGs are taken as sRGB.
pub fn decode_oriented(
    bytes: &[u8],
    max_dim: Option<u32>,
    fallback: Option<u8>,
    fallback_space: Option<crate::colour::Space>,
) -> Result<RgbImage, String> {
    use image::ImageDecoder;
    let mut dec = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let icc = dec.icc_profile().ok().flatten();
    let exif = dec.exif_metadata().ok().flatten();
    let space = crate::colour::jpeg_space(icc.as_deref(), exif.as_deref()).or(fallback_space).unwrap_or_default();
    let orientation = match dec.orientation() {
        Ok(o) if o != image::metadata::Orientation::NoTransforms => o,
        _ => fallback
            .and_then(image::metadata::Orientation::from_exif)
            .unwrap_or(image::metadata::Orientation::NoTransforms),
    };
    let img = image::DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
    let mut img = match max_dim {
        Some(m) if img.width() > m || img.height() > m => {
            let s = m as f32 / img.width().max(img.height()) as f32;
            let (w, h) = (((img.width() as f32 * s) as u32).max(1), ((img.height() as f32 * s) as u32).max(1));
            image::DynamicImage::ImageRgb8(image::imageops::thumbnail(&img.to_rgb8(), w, h))
        }
        _ => img,
    };
    img.apply_orientation(orientation);
    let rgb = img.to_rgb8();
    Ok(RgbImage { w: rgb.width() as usize, h: rgb.height() as usize, px: Arc::new(rgb.into_raw()), space })
}

/// EXIF orientation (1-8) of a JPEG, read from its header only (no pixel decode).
pub fn jpeg_orientation(bytes: &[u8]) -> Option<u8> {
    use image::ImageDecoder;
    let mut dec = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    Some(dec.orientation().ok()?.to_exif())
}

/// EXIF orientation (1-8) from the first IFD of a TIFF-based file (CR2, NEF, ARW,
/// DNG, ...), where RAW files store it.
pub fn tiff_orientation(d: &[u8]) -> Option<u8> {
    let le = match d.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let b = d.get(o..o + 2)?;
        Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let b = d.get(o..o + 4)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) })
    };
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    for i in 0..n.min(512) {
        let e = ifd + 2 + i * 12;
        if u16_at(e)? == 0x0112 {
            let v = u16_at(e + 8)?;
            return (1..=8).contains(&v).then_some(v as u8);
        }
    }
    None
}

/// Default clipping-overlay colours: blown highlights, crushed shadows.
pub const CLIP_HOT: [u8; 3] = [255, 40, 60];
pub const CLIP_COLD: [u8; 3] = [40, 120, 255];

/// Set the EXIF orientation (1-8) in the first IFD of a TIFF structure, if present.
pub fn set_tiff_orientation(d: &mut [u8], v: u16) {
    let le = match d.get(0..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return,
    };
    let rd16 = |d: &[u8], o: usize| -> Option<u16> {
        let b = d.get(o..o + 2)?;
        Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let Some(ifd) = d.get(4..8).map(|b| {
        let a = [b[0], b[1], b[2], b[3]];
        (if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }) as usize
    }) else {
        return;
    };
    let n = rd16(d, ifd).unwrap_or(0) as usize;
    for i in 0..n.min(512) {
        let e = ifd + 2 + i * 12;
        if rd16(d, e) == Some(0x0112)
            && let Some(slot) = d.get_mut(e + 8..e + 10)
        {
            slot.copy_from_slice(&if le { v.to_le_bytes() } else { v.to_be_bytes() });
            return;
        }
    }
}

/// Build texture data, histogram and (optionally) a clipping highlight mask in the
/// given `[highlights, shadows]` colours.
/// `hi`: a channel >= hi counts as blown. `lo`: all channels <= lo counts as crushed.
pub fn analyze(img: &RgbImage, mask_colors: Option<[Color32; 2]>, hi: u8, lo: u8) -> Analyzed {
    let mut hist = Histogram::default();
    let n = img.w * img.h;
    let mask = mask_colors.is_some();
    let mut m = if mask { vec![Color32::TRANSPARENT; n] } else { Vec::new() };
    let (mut nhi, mut nlo) = (0u32, 0u32);
    let [hot, cold] = mask_colors.unwrap_or([Color32::TRANSPARENT; 2]);

    for (i, p) in img.px.as_chunks::<3>().0.iter().enumerate() {
        let (r, g, b) = (p[0], p[1], p[2]);
        hist.r[r as usize] += 1;
        hist.g[g as usize] += 1;
        hist.b[b as usize] += 1;
        // Rec.709 luma, integer approximation
        let l = ((r as u32 * 54 + g as u32 * 183 + b as u32 * 19) >> 8) as usize;
        hist.l[l.min(255)] += 1;

        if r >= hi || g >= hi || b >= hi {
            nhi += 1;
            if mask {
                m[i] = hot;
            }
        } else if r <= lo && g <= lo && b <= lo {
            nlo += 1;
            if mask {
                m[i] = cold;
            }
        }
    }
    hist.total = n as u32;

    // On-screen copy in the display's colour space; the statistics above stay on the file's values
    let mut image = ColorImage::from_rgb([img.w, img.h], &img.px);
    crate::colour::to_display(&img.space, &mut image);
    let mask = mask.then(|| {
        let mut ci = ColorImage::filled([img.w, img.h], Color32::TRANSPARENT);
        ci.pixels = m;
        ci
    });
    Analyzed {
        image,
        mask,
        peak: None,
        hist,
        clip_hi: nhi as f32 / n.max(1) as f32,
        clip_lo: nlo as f32 / n.max(1) as f32,
    }
}

/// Focus peaking: highlight pixels with strong local contrast (Sobel on luma).
/// `sensitivity` 0..=100: higher marks more (weaker) edges.
pub fn peaking(img: &RgbImage, sensitivity: u8, color: Color32) -> ColorImage {
    let (w, h) = (img.w, img.h);
    let luma: Vec<i32> = img
        .px
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| (p[0] as i32 * 54 + p[1] as i32 * 183 + p[2] as i32 * 19) >> 8)
        .collect();
    // Sobel |gx|+|gy| ranges 0..2040; in-focus edges in a live-view JPEG are typically > 200
    let t = 620 - (sensitivity.min(100) as i32) * 46 / 10; // 620 (low) .. 160 (high)
    let mut px = vec![Color32::TRANSPARENT; w * h];
    if w >= 3 && h >= 3 {
        for y in 1..h - 1 {
            let (a, b, c) = ((y - 1) * w, y * w, (y + 1) * w);
            for x in 1..w - 1 {
                let gx = (luma[a + x + 1] + 2 * luma[b + x + 1] + luma[c + x + 1])
                    - (luma[a + x - 1] + 2 * luma[b + x - 1] + luma[c + x - 1]);
                let gy = (luma[c + x - 1] + 2 * luma[c + x] + luma[c + x + 1])
                    - (luma[a + x - 1] + 2 * luma[a + x] + luma[a + x + 1]);
                if gx.abs() + gy.abs() > t {
                    px[b + x] = color;
                }
            }
        }
    }
    let mut ci = ColorImage::filled([w, h], Color32::TRANSPARENT);
    ci.pixels = px;
    ci
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_and_clipping() {
        // 4 pixels: white, black, mid grey, pure red
        let px = vec![255, 255, 255, 0, 0, 0, 128, 128, 128, 255, 0, 0];
        let img = RgbImage { w: 2, h: 2, px: Arc::new(px), space: Default::default() };
        let a = analyze(&img, Some([Color32::RED, Color32::BLUE]), 250, 4);
        assert_eq!(a.hist.total, 4);
        assert_eq!(a.hist.r[255], 2);
        assert_eq!(a.hist.l[0], 1);
        assert!((a.clip_hi - 0.5).abs() < 1e-6); // white + red
        assert!((a.clip_lo - 0.25).abs() < 1e-6);
        let m = a.mask.unwrap();
        assert_eq!(m.pixels[2], Color32::TRANSPARENT);
        assert_eq!(m.pixels[0], Color32::RED, "blown pixel in the highlight colour");
        assert_eq!(m.pixels[1], Color32::BLUE, "crushed pixel in the shadow colour");
    }

    #[test]
    fn exif_orientation_is_applied() {
        // 4x2 landscape JPEG tagged "rotate 90° CW" (6) must decode as 2x4 portrait.
        let px = vec![200u8; 4 * 2 * 3];
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90)
            .encode(&px, 4, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!((decode_jpeg(&jpg, None).unwrap().w, decode_jpeg(&jpg, None).unwrap().h), (4, 2));
        // Insert an APP1 Exif segment with Orientation = 6 right after SOI
        let tiff: Vec<u8> = [
            &b"II*\0"[..],
            &8u32.to_le_bytes(),
            &1u16.to_le_bytes(),
            &0x0112u16.to_le_bytes(),
            &3u16.to_le_bytes(),
            &1u32.to_le_bytes(),
            &6u16.to_le_bytes(),
            &[0, 0],
            &0u32.to_le_bytes(),
        ]
        .concat();
        assert_eq!(tiff_orientation(&tiff), Some(6));
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
        app1.extend_from_slice(b"Exif\0\0");
        app1.extend_from_slice(&tiff);
        let mut tagged = jpg[..2].to_vec();
        tagged.extend_from_slice(&app1);
        tagged.extend_from_slice(&jpg[2..]);
        let img = decode_jpeg(&tagged, None).unwrap();
        assert_eq!((img.w, img.h), (2, 4), "EXIF rotation not applied");
        // RAW preview without EXIF: fallback orientation from the RAW header
        let img = decode_oriented(&jpg, None, Some(8), None).unwrap();
        assert_eq!((img.w, img.h), (2, 4));
    }

    #[test]
    fn peaking_marks_sharp_edges_only() {
        // Left half: hard edge at x=8. Right half: gentle ramp.
        let (w, h) = (32, 8);
        let mut px = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let v: u8 = if x < 16 { if x < 8 { 20 } else { 230 } } else { (100 + (x - 16) * 3) as u8 };
                px.extend_from_slice(&[v, v, v]);
            }
        }
        let img = RgbImage { w, h, px: Arc::new(px), space: Default::default() };
        let p = peaking(&img, 50, Color32::RED);
        let at = |x: usize| p.pixels[4 * w + x] != Color32::TRANSPARENT;
        assert!(at(7) || at(8), "hard edge not marked");
        assert!(!(17..w - 1).any(at), "soft ramp wrongly marked");
        assert!(!at(3), "flat area marked");
    }
}
