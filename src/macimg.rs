//! macOS image decoding through ImageIO: HDR pictures (gain-map JPEG/HEIF, HDR
//! HEIF/AVIF in PQ or HLG) decoded with their extended range for the HDR view, and
//! SDR decoding of formats the `image` crate lacks (HEIF, AVIF).

use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, kCGColorSpaceDisplayP3,
};
use objc2_image_io::{
    CGImageSource, kCGImageAuxiliaryDataTypeHDRGainMap, kCGImageAuxiliaryDataTypeISOGainMap,
    kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    kCGImageSourceDecodeRequest, kCGImageSourceDecodeToHDR, kCGImageSourceThumbnailMaxPixelSize,
};
use std::path::Path;

/// File types ImageIO decodes that the `image` crate does not.
pub const EXTRA_EXT: &[&str] = &["heic", "heif", "hif", "avif"];

/// A decoded HDR picture, ready to hand to Core Animation.
pub struct HdrImage {
    pub image: CFRetained<CGImage>,
}

// CGImage is immutable and thread-safe.
unsafe impl Send for HdrImage {}

fn source(bytes: &[u8]) -> Option<CFRetained<CGImageSource>> {
    let data = CFData::from_bytes(bytes);
    unsafe { CGImageSource::with_data(&data, None) }
}

/// Decode at most `max` pixels on the long side, upright (EXIF orientation applied),
/// with `hdr` asking ImageIO for the extended-range rendition.
fn thumbnail(src: &CGImageSource, max: u32, hdr: bool) -> Option<CFRetained<CGImage>> {
    let max = CFNumber::new_i32(max as i32);
    let yes = CFBoolean::new(true);
    let mut keys: Vec<&CFString> = unsafe {
        vec![
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceThumbnailMaxPixelSize,
        ]
    };
    let mut values: Vec<&CFType> = vec![yes, yes, &max];
    if hdr {
        keys.push(unsafe { kCGImageSourceDecodeRequest });
        values.push(unsafe { kCGImageSourceDecodeToHDR });
    }
    let opts = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    unsafe { src.thumbnail_at_index(0, Some(opts.as_opaque())) }
}

/// Is the file an HDR picture? Cheap: looks for a gain map, or an HDR colour space
/// in the decoded image's tags, without decoding pixels.
pub fn is_hdr(bytes: &[u8]) -> bool {
    let Some(src) = source(bytes) else { return false };
    let gain_map = |t: &CFString| unsafe { src.auxiliary_data_info_at_index(0, t) }.is_some();
    if unsafe { gain_map(kCGImageAuxiliaryDataTypeISOGainMap) || gain_map(kCGImageAuxiliaryDataTypeHDRGainMap) } {
        return true;
    }
    // PQ / HLG HEIF and AVIF: the colour space says so
    unsafe { src.image_at_index(0, None) }
        .and_then(|img| CGImage::color_space(Some(&img)))
        .is_some_and(|cs| CGColorSpace::is_hdr(&cs))
}

/// Decode an HDR picture with its extended range; None if it is not HDR.
pub fn decode_hdr(bytes: &[u8], max: u32) -> Option<HdrImage> {
    if !is_hdr(bytes) {
        return None;
    }
    let src = source(bytes)?;
    let image = thumbnail(&src, max, true)?;
    let headroom = CGImage::content_headroom(Some(&image));
    // 0 = unknown (PQ/HLG without metadata): Core Animation still shows it in HDR
    (headroom == 0.0 || headroom > 1.0).then_some(HdrImage { image })
}

/// SDR decode to 8-bit RGB in Display P3 (for HEIF/AVIF in the gallery).
pub fn decode_sdr(path: &Path, max: u32) -> Option<crate::imaging::RgbImage> {
    let bytes = std::fs::read(path).ok()?;
    let src = source(&bytes)?;
    let img = thumbnail(&src, max, false)?;
    let (w, h) = (CGImage::width(Some(&img)), CGImage::height(Some(&img)));
    let p3 = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceDisplayP3 }))?;
    let mut rgba = vec![0u8; w * h * 4];
    let ctx: CFRetained<CGContext> = unsafe {
        CGBitmapContextCreate(rgba.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&p3), CGImageAlphaInfo::NoneSkipLast.0)
    }?;
    let rect = objc2_core_foundation::CGRect::new(
        objc2_core_foundation::CGPoint::new(0.0, 0.0),
        objc2_core_foundation::CGSize::new(w as f64, h as f64),
    );
    CGContext::draw_image(Some(&ctx), rect, Some(&img));
    drop(ctx);
    let px: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    Some(crate::imaging::RgbImage { w, h, px: std::sync::Arc::new(px), space: crate::colour::Space::DisplayP3 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gain-map JPEG as the HDR merge writes it
    fn gain_map_jpeg() -> Vec<u8> {
        let (w, h) = (32u32, 16u32);
        let px: Vec<u8> = (0..w * h).flat_map(|i| [((i % w) * 8) as u8; 3]).collect();
        let mut base = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut base, 95)
            .encode(&px, w, h, image::ExtendedColorType::Rgb8)
            .unwrap();
        let g = crate::gainmap::GainMap {
            w: 8,
            h: 4,
            data: vec![255; 32],
            min: 0.0,
            max: 2.0,
            gamma: 1.0,
            offset_sdr: 1.0 / 64.0,
            offset_hdr: 1.0 / 64.0,
            capacity_min: 0.0,
            capacity_max: 2.0,
        };
        crate::gainmap::write(&base, &g).unwrap()
    }

    #[test]
    fn gain_map_jpegs_decode_as_hdr() {
        let hdr = gain_map_jpeg();
        assert!(is_hdr(&hdr));
        let img = decode_hdr(&hdr, 64).expect("HDR decode");
        let headroom = CGImage::content_headroom(Some(&img.image));
        assert!((headroom - 4.0).abs() < 0.01, "headroom {headroom}");
        assert_eq!((CGImage::width(Some(&img.image)), CGImage::height(Some(&img.image))), (32, 16));
        // A plain JPEG is not HDR
        let mut sdr = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut sdr, 90)
            .encode(&[100u8; 8 * 8 * 3], 8, 8, image::ExtendedColorType::Rgb8)
            .unwrap();
        assert!(!is_hdr(&sdr));
        assert!(decode_hdr(&sdr, 64).is_none());
    }
}
