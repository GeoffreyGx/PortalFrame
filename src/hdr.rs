//! Exposure fusion (Mertens, Kautz & Van Reeth 2007): blends a bracket of JPEGs
//! into one well-exposed image without tone-mapping artefacts. Each pixel is
//! weighted by contrast, saturation and well-exposedness, and the blend happens
//! across a Laplacian pyramid so there are no seams or halos.
//!
//! Assumes the frames are aligned (tripod).

use std::thread;

/// A planar float image, `c` channels of `w*h` values each, range ~[0,1].
#[derive(Clone)]
struct Img {
    w: usize,
    h: usize,
    c: usize,
    d: Vec<f32>,
}

impl Img {
    fn new(w: usize, h: usize, c: usize) -> Self {
        Img { w, h, c, d: vec![0.0; w * h * c] }
    }
    #[inline]
    fn plane(&self, k: usize) -> &[f32] {
        &self.d[k * self.w * self.h..(k + 1) * self.w * self.h]
    }
    #[inline]
    fn plane_mut(&mut self, k: usize) -> &mut [f32] {
        let n = self.w * self.h;
        &mut self.d[k * n..(k + 1) * n]
    }
}

fn from_rgb8(w: usize, h: usize, px: &[u8]) -> Img {
    let mut im = Img::new(w, h, 3);
    let n = w * h;
    for i in 0..n {
        for k in 0..3 {
            im.d[k * n + i] = px[i * 3 + k] as f32 / 255.0;
        }
    }
    im
}

/// 5-tap binomial blur [1 4 6 4 1]/16 + 2x decimation.
fn down(src: &Img) -> Img {
    let (w, h) = (src.w, src.h);
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = Img::new(nw, nh, src.c);
    let k = [1.0f32 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
    let cl = |v: isize, max: usize| v.clamp(0, max as isize - 1) as usize;
    for ch in 0..src.c {
        let p = src.plane(ch);
        // horizontal pass at decimated columns
        let mut tmp = vec![0.0f32; nw * h];
        for y in 0..h {
            let row = &p[y * w..(y + 1) * w];
            for x in 0..nw {
                let cx = (x * 2) as isize;
                let mut s = 0.0;
                for (t, kv) in k.iter().enumerate() {
                    s += kv * row[cl(cx + t as isize - 2, w)];
                }
                tmp[y * nw + x] = s;
            }
        }
        // vertical pass at decimated rows
        let o = out.plane_mut(ch);
        for y in 0..nh {
            let cy = (y * 2) as isize;
            for x in 0..nw {
                let mut s = 0.0;
                for (t, kv) in k.iter().enumerate() {
                    s += kv * tmp[cl(cy + t as isize - 2, h) * nw + x];
                }
                o[y * nw + x] = s;
            }
        }
    }
    out
}

/// Bilinear upsample to an exact size. (Any upsampler gives exact pyramid
/// reconstruction as long as build and collapse use the same one.)
fn up(src: &Img, w: usize, h: usize) -> Img {
    let mut out = Img::new(w, h, src.c);
    let sx = src.w as f32 / w as f32;
    let sy = src.h as f32 / h as f32;
    // precompute column taps
    let cols: Vec<(usize, usize, f32)> = (0..w)
        .map(|x| {
            let fx = ((x as f32 + 0.5) * sx - 0.5).max(0.0);
            let x0 = (fx as usize).min(src.w - 1);
            let x1 = (x0 + 1).min(src.w - 1);
            (x0, x1, fx - x0 as f32)
        })
        .collect();
    for ch in 0..src.c {
        let p = src.plane(ch);
        let o = out.plane_mut(ch);
        for y in 0..h {
            let fy = ((y as f32 + 0.5) * sy - 0.5).max(0.0);
            let y0 = (fy as usize).min(src.h - 1);
            let y1 = (y0 + 1).min(src.h - 1);
            let ty = fy - y0 as f32;
            let (r0, r1) = (&p[y0 * src.w..(y0 + 1) * src.w], &p[y1 * src.w..(y1 + 1) * src.w]);
            for (x, &(x0, x1, tx)) in cols.iter().enumerate() {
                let a = r0[x0] + (r0[x1] - r0[x0]) * tx;
                let b = r1[x0] + (r1[x1] - r1[x0]) * tx;
                o[y * w + x] = a + (b - a) * ty;
            }
        }
    }
    out
}

fn gaussian_pyr(im: Img, levels: usize) -> Vec<Img> {
    let mut v = vec![im];
    for _ in 1..levels {
        let n = down(v.last().unwrap());
        v.push(n);
    }
    v
}

fn laplacian_pyr(im: Img, levels: usize) -> Vec<Img> {
    let g = gaussian_pyr(im, levels);
    let mut l = Vec::with_capacity(levels);
    for i in 0..levels - 1 {
        let u = up(&g[i + 1], g[i].w, g[i].h);
        let mut d = g[i].clone();
        for (a, b) in d.d.iter_mut().zip(&u.d) {
            *a -= b;
        }
        l.push(d);
    }
    l.push(g[levels - 1].clone());
    l
}

fn collapse(mut pyr: Vec<Img>) -> Img {
    let mut cur = pyr.pop().unwrap();
    while let Some(mut lvl) = pyr.pop() {
        let u = up(&cur, lvl.w, lvl.h);
        for (a, b) in lvl.d.iter_mut().zip(&u.d) {
            *a += b;
        }
        cur = lvl;
    }
    cur
}

/// Mertens quality measure per pixel: contrast * saturation * well-exposedness.
fn weight_map(im: &Img) -> Vec<f32> {
    let (w, h) = (im.w, im.h);
    let n = w * h;
    let (r, g, b) = (im.plane(0), im.plane(1), im.plane(2));
    let grey: Vec<f32> = (0..n).map(|i| 0.2126 * r[i] + 0.7152 * g[i] + 0.0722 * b[i]).collect();
    let mut out = vec![0.0f32; n];
    const SIGMA2: f32 = 2.0 * 0.2 * 0.2;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            // Laplacian (contrast), clamped at the borders
            let xl = if x > 0 { i - 1 } else { i };
            let xr = if x + 1 < w { i + 1 } else { i };
            let yu = if y > 0 { i - w } else { i };
            let yd = if y + 1 < h { i + w } else { i };
            let lap = (grey[xl] + grey[xr] + grey[yu] + grey[yd] - 4.0 * grey[i]).abs();
            // Saturation: std-dev of the channels
            let mu = (r[i] + g[i] + b[i]) / 3.0;
            let sat = (((r[i] - mu).powi(2) + (g[i] - mu).powi(2) + (b[i] - mu).powi(2)) / 3.0).sqrt();
            // Well-exposedness: close to mid-grey in every channel
            let we = (-((r[i] - 0.5).powi(2) + (g[i] - 0.5).powi(2) + (b[i] - 0.5).powi(2)) / SIGMA2).exp();
            out[i] = (lap + 1e-3) * (sat + 1e-3) * we + 1e-12;
        }
    }
    out
}

/// Fuse aligned 8-bit RGB frames of identical size. Returns 8-bit RGB.
pub fn fuse(w: usize, h: usize, frames: &[&[u8]]) -> Vec<u8> {
    assert!(!frames.is_empty());
    // Coarsest level ~4-8 px: the low frequencies must blend over the whole frame,
    // otherwise transitions between frames show up as seams.
    let levels = ((w.min(h) as f32).log2() as usize).clamp(1, 12);
    let n = w * h;

    // Weights for all frames (in parallel), then normalise per pixel.
    let mut weights: Vec<Vec<f32>> = thread::scope(|s| {
        let hs: Vec<_> = frames.iter().map(|f| s.spawn(move || weight_map(&from_rgb8(w, h, f)))).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for i in 0..n {
        let sum: f32 = weights.iter().map(|wm| wm[i]).sum();
        for wm in weights.iter_mut() {
            wm[i] /= sum;
        }
    }

    // Blend Laplacian pyramids; one frame at a time keeps memory bounded.
    let mut acc: Option<Vec<Img>> = None;
    for (f, wm) in frames.iter().zip(weights) {
        let (lp, gw) = thread::scope(|s| {
            let a = s.spawn(|| laplacian_pyr(from_rgb8(w, h, f), levels));
            let b = s.spawn(|| gaussian_pyr(Img { w, h, c: 1, d: wm }, levels));
            (a.join().unwrap(), b.join().unwrap())
        });
        let acc = acc.get_or_insert_with(|| lp.iter().map(|l| Img::new(l.w, l.h, 3)).collect());
        for ((a, l), g) in acc.iter_mut().zip(&lp).zip(&gw) {
            let m = l.w * l.h;
            for k in 0..3 {
                let (ap, lp) = (&mut a.d[k * m..(k + 1) * m], &l.d[k * m..(k + 1) * m]);
                for i in 0..m {
                    ap[i] += g.d[i] * lp[i];
                }
            }
        }
    }

    let out = collapse(acc.unwrap());
    let mut px = vec![0u8; n * 3];
    for i in 0..n {
        for k in 0..3 {
            px[i * 3 + k] = (out.d[k * n + i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
    px
}

/// Decode JPEG brackets, fuse them, encode as JPEG. `max_dim` downsizes first (faster).
/// When the scene holds highlights brighter than the middle frame can show, the JPEG
/// also carries a gain map (see `gainmap`): HDR screens show those highlights above
/// SDR white, every other viewer sees the plain fused image.
pub fn fuse_jpegs(jpegs: &[Vec<u8>], max_dim: Option<u32>) -> Result<(Vec<u8>, usize, usize), String> {
    // Orientation-aware decode: the output's pixels are upright (its EXIF says so too).
    let frames: Vec<crate::imaging::RgbImage> =
        jpegs.iter().map(|j| crate::imaging::decode_jpeg(j, max_dim)).collect::<Result<_, String>>()?;
    let (w, h) = (frames[0].w, frames[0].h);
    if frames.iter().any(|f| (f.w, f.h) != (w, h)) {
        return Err("bracket frames have different sizes (image quality changed mid-bracket?)".into());
    }
    let refs: Vec<&[u8]> = frames.iter().map(|f| f.px.as_slice()).collect();
    let px = fuse(w, h, &refs);
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
    enc.encode(&px, w as u32, h as u32, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
    let space = frames[0].space.clone();
    let primary = with_icc(carry_metadata(out, &jpegs[0]), &space);
    let exposures = bracket_exposures(jpegs, &frames);
    let out = match gain_map(&frames, &exposures, &px, w, h, &space) {
        Some(g) => crate::gainmap::write(&primary, &g)?,
        None => primary,
    };
    Ok((out, w, h))
}

/// Highest HDR brightness the merge produces, relative to SDR white (4 = 2 stops).
const HDR_HEADROOM: f32 = 4.0;

/// Relative exposure of each frame: from EXIF (shutter, aperture, ISO) when every frame
/// has it, else estimated from how mid-tones scale between frames.
fn bracket_exposures(jpegs: &[Vec<u8>], frames: &[crate::imaging::RgbImage]) -> Vec<f64> {
    use image::ImageDecoder;
    let exif: Option<Vec<f64>> = jpegs
        .iter()
        .map(|j| {
            let mut d = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(j)).ok()?;
            crate::exif::exposure(&d.exif_metadata().ok()??)
        })
        .collect();
    if let Some(e) = exif.filter(|e| e.iter().all(|v| *v > 0.0)) {
        return e;
    }
    // Median ratio of linear values over pixels well exposed in both frames
    let lin = crate::colour::linear_table(&frames[0].space);
    let r = &frames[0];
    frames
        .iter()
        .map(|f| {
            let mut ratios: Vec<f32> = (0..r.w * r.h)
                .step_by(7)
                .filter_map(|i| {
                    let (a, b) = (f.px[i * 3 + 1], r.px[i * 3 + 1]);
                    ((20..=235).contains(&a) && (20..=235).contains(&b))
                        .then(|| lin[1][a as usize] / lin[1][b as usize])
                })
                .collect();
            if ratios.is_empty() {
                return 1.0;
            }
            let mid = ratios.len() / 2;
            ratios.select_nth_unstable_by(mid, f32::total_cmp);
            ratios[mid] as f64
        })
        .collect()
}

/// Gain map lifting the fused image's highlights to the scene's real brightness, up to
/// HDR_HEADROOM, at 1/4 resolution. None when nothing in the scene exceeds SDR white.
fn gain_map(
    frames: &[crate::imaging::RgbImage],
    exposures: &[f64],
    base: &[u8],
    w: usize,
    h: usize,
    space: &crate::colour::Space,
) -> Option<crate::gainmap::GainMap> {
    if frames.len() < 2 || exposures.len() != frames.len() {
        return None;
    }
    let lin = crate::colour::linear_table(space);
    let wt = crate::colour::luma_weights(space);
    let luma = |p: &[u8]| wt[0] * lin[0][p[0] as usize] + wt[1] * lin[1][p[1] as usize] + wt[2] * lin[2][p[2] as usize];
    // Reference: the middle exposure (the "0 EV" frame of a bracket)
    let mut order: Vec<usize> = (0..frames.len()).collect();
    order.sort_by(|a, b| exposures[*a].total_cmp(&exposures[*b]));
    let e_ref = exposures[order[order.len() / 2]];
    let darkest = order[0];
    // Scene luminance relative to what the reference frame shows as white
    let radiance = |i: usize| -> f32 {
        let (mut sum, mut wsum) = (0f32, 0f32);
        for (k, f) in frames.iter().enumerate() {
            let p = &f.px[i * 3..i * 3 + 3];
            let m = p[0].max(p[1]).max(p[2]) as f32;
            let wk = (m.min(255.0 - m) / 48.0).clamp(0.0, 1.0); // trust mid-tones, not clipped/black
            sum += wk * luma(p) * (e_ref / exposures[k]) as f32;
            wsum += wk;
        }
        if wsum > 1e-3 {
            sum / wsum
        } else {
            // Clipped everywhere: the darkest frame is a lower bound; black everywhere: 0
            let p = &frames[darkest].px[i * 3..i * 3 + 3];
            luma(p) * (e_ref / exposures[darkest]) as f32
        }
    };
    let (gw, gh) = (w.div_ceil(4), h.div_ceil(4));
    let mut gains = vec![1f32; gw * gh];
    let mut base_y = vec![0f32; gw * gh];
    let hr = HDR_HEADROOM;
    for gy in 0..gh {
        for gx in 0..gw {
            let (mut r, mut b, mut n) = (0f32, 0f32, 0f32);
            for y in gy * 4..((gy + 1) * 4).min(h) {
                for x in gx * 4..((gx + 1) * 4).min(w) {
                    let i = y * w + x;
                    r += radiance(i);
                    b += luma(&base[i * 3..i * 3 + 3]);
                    n += 1.0;
                }
            }
            let (r, b) = (r / n, b / n);
            // Smooth roll-off above SDR white, slope 1 at white, approaching the headroom
            let target = if r <= 1.0 { b } else { b.max(hr - (hr - 1.0) * (-(r - 1.0) / (hr - 1.0)).exp()) };
            gains[gy * gw + gx] = (target / b.max(1.0 / 64.0)).clamp(1.0, hr);
            base_y[gy * gw + gx] = b;
        }
    }
    // Soften block edges
    let blurred: Vec<f32> = (0..gw * gh)
        .map(|i| {
            let (x, y) = ((i % gw) as isize, (i / gw) as isize);
            let mut s = 0f32;
            let mut n = 0f32;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (xx, yy) = (x + dx, y + dy);
                    if xx >= 0 && yy >= 0 && (xx as usize) < gw && (yy as usize) < gh {
                        s += gains[yy as usize * gw + xx as usize];
                        n += 1.0;
                    }
                }
            }
            s / n
        })
        .collect();
    if blurred.iter().all(|g| *g < 1.02) {
        return None; // nothing brighter than SDR white: keep a plain JPEG
    }
    let offset = 1.0 / 64.0;
    let mut map = crate::gainmap::GainMap {
        w: gw as u32,
        h: gh as u32,
        data: Vec::new(),
        min: 0.0,
        max: hr.log2(),
        gamma: 1.0,
        offset_sdr: offset,
        offset_hdr: offset,
        capacity_min: 0.0,
        capacity_max: hr.log2(),
    };
    // Stored gain includes the offsets, so the decoder reproduces Y * gain
    map.data = blurred.iter().zip(&base_y).map(|(g, b)| map.encode((b * g + offset) / (b + offset))).collect();
    Some(map)
}

/// Embed an ICC profile for `space` unless the JPEG already carries one.
fn with_icc(jpeg: Vec<u8>, space: &crate::colour::Space) -> Vec<u8> {
    if jpeg.windows(12).any(|w| w == b"ICC_PROFILE\0") {
        return jpeg;
    }
    let Some(icc) = crate::colour::icc_profile(space) else { return jpeg };
    let mut seg = vec![0xFF, 0xE2];
    seg.extend(((2 + 14 + icc.len()) as u16).to_be_bytes());
    seg.extend(b"ICC_PROFILE\0");
    seg.extend([1, 1]); // chunk 1 of 1
    seg.extend(&icc);
    // After SOI/APP0 and any EXIF APP1 (ICC customarily follows EXIF)
    let mut at = 2;
    while jpeg.get(at) == Some(&0xFF) && matches!(jpeg.get(at + 1), Some(0xE0 | 0xE1)) {
        at += 2 + u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
    }
    [&jpeg[..at], &seg, &jpeg[at..]].concat()
}

/// Copy the first frame's EXIF and ICC segments into the merged JPEG, so it keeps the
/// camera's colour space (an Adobe RGB bracket stays Adobe RGB for every viewer) and
/// shooting data. Its orientation is reset: the merged pixels are already upright.
fn carry_metadata(merged: Vec<u8>, source: &[u8]) -> Vec<u8> {
    let mut segs: Vec<Vec<u8>> = Vec::new();
    let mut i = 2;
    // APPn segments come first, before the image data
    while source.len() >= i + 4 && source[i] == 0xFF && (0xE0..=0xEF).contains(&source[i + 1]) {
        let len = u16::from_be_bytes([source[i + 2], source[i + 3]]) as usize;
        let Some(seg) = source.get(i..i + 2 + len) else { break };
        let exif = source[i + 1] == 0xE1 && seg.get(4..10) == Some(&b"Exif\0\0"[..]);
        let icc = source[i + 1] == 0xE2 && seg.get(4..16) == Some(&b"ICC_PROFILE\0"[..]);
        if exif || icc {
            let mut seg = seg.to_vec();
            if exif {
                crate::imaging::set_tiff_orientation(&mut seg[10..], 1);
            }
            segs.push(seg);
        }
        i += 2 + len;
    }
    if segs.is_empty() || !merged.starts_with(&[0xFF, 0xD8]) {
        return merged;
    }
    // After the encoder's JFIF APP0, if any
    let mut at = 2;
    if merged.get(2..4) == Some(&[0xFF, 0xE0][..]) {
        at += 2 + u16::from_be_bytes([merged[4], merged[5]]) as usize;
    }
    let mut out = Vec::with_capacity(merged.len() + segs.iter().map(Vec::len).sum::<usize>());
    out.extend_from_slice(&merged[..at]);
    segs.iter().for_each(|s| out.extend_from_slice(s));
    out.extend_from_slice(&merged[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 8-stop radiance ramp with a fine ±25% checker texture, "shot" at `gain` (then sRGB-ish gamma).
    fn scene(w: usize, h: usize, gain: f32) -> Vec<u8> {
        let mut v = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let ramp = 2f32.powf(-8.0 + 8.0 * x as f32 / (w - 1) as f32);
                let tex = if (x / 2 + y / 2) % 2 == 0 { 1.25 } else { 0.75 };
                let val = (ramp * tex * gain).min(1.0).powf(1.0 / 2.2);
                let p = (val * 255.0) as u8;
                v.extend_from_slice(&[p, p, (p as f32 * 0.9) as u8]);
            }
        }
        v
    }

    /// Mean absolute difference between neighbouring texture cells around column x0.
    fn detail(px: &[u8], w: usize, h: usize, x0: usize) -> f32 {
        let mut s = 0.0;
        let mut n = 0.0;
        for y in h / 4..3 * h / 4 {
            for x in x0..x0 + 16 {
                let a = px[(y * w + x) * 3] as f32;
                let b = px[(y * w + x + 2) * 3] as f32;
                s += (a - b).abs();
                n += 1.0;
            }
        }
        s / n
    }

    #[test]
    fn pyramid_reconstructs_exactly() {
        let px = scene(97, 61, 16.0);
        let im = from_rgb8(97, 61, &px);
        let back = collapse(laplacian_pyr(im.clone(), 5));
        let err = im.d.iter().zip(&back.d).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(err < 1e-4, "max error {err}");
    }

    #[test]
    fn fusion_keeps_detail_in_shadows_and_highlights() {
        let (w, h) = (512, 128);
        // 5 frames, 2 EV apart (a typical HDR bracket)
        let frames: Vec<Vec<u8>> = [0.25, 1.0, 4.0, 16.0, 64.0].iter().map(|g| scene(w, h, *g)).collect();
        let refs: Vec<&[u8]> = frames.iter().map(|f| f.as_slice()).collect();
        let out = fuse(w, h, &refs);
        assert_eq!(out.len(), w * h * 3);

        let (shadow, highlight) = (8, w - 40);
        let dark = &frames[0];
        let bright = &frames[4];
        // Each single extreme frame loses detail at one end…
        assert!(detail(dark, w, h, shadow) < 8.0, "dark frame shadows {}", detail(dark, w, h, shadow));
        assert!(detail(bright, w, h, highlight) < 1.0, "bright frame highlights {}", detail(bright, w, h, highlight));
        // …the fused image keeps texture at both ends.
        let (fs, fh) = (detail(&out, w, h, shadow), detail(&out, w, h, highlight));
        assert!(fs > 20.0, "fused shadow detail {fs}");
        assert!(fh > 20.0, "fused highlight detail {fh}");
        // And nothing is clipped
        let clipped = out.chunks(3).filter(|p| p[0] == 255 || p[0] == 0).count();
        assert!(clipped < w * h / 100, "{clipped} clipped pixels");
    }
    #[test]
    fn merged_file_keeps_colour_space_and_stands_upright() {
        // Two 4x2 frames tagged "rotate 90° CW" (6) and Adobe RGB (EXIF ColorSpace 2)
        let tiff: Vec<u8> = [
            &b"II*\0"[..],
            &8u32.to_le_bytes(),
            &2u16.to_le_bytes(),
            // Orientation = 6
            &0x0112u16.to_le_bytes(),
            &3u16.to_le_bytes(),
            &1u32.to_le_bytes(),
            &6u32.to_le_bytes(),
            // ExifIFD at 38
            &0x8769u16.to_le_bytes(),
            &4u16.to_le_bytes(),
            &1u32.to_le_bytes(),
            &38u32.to_le_bytes(),
            &0u32.to_le_bytes(),
            // EXIF IFD: ColorSpace = 2
            &1u16.to_le_bytes(),
            &0xA001u16.to_le_bytes(),
            &3u16.to_le_bytes(),
            &1u32.to_le_bytes(),
            &2u32.to_le_bytes(),
            &0u32.to_le_bytes(),
        ]
        .concat();
        let frame = |v: u8| {
            let mut jpg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90)
                .encode(&[v; 4 * 2 * 3], 4, 2, image::ExtendedColorType::Rgb8)
                .unwrap();
            let mut app1 = vec![0xFF, 0xE1];
            app1.extend(((2 + 6 + tiff.len()) as u16).to_be_bytes());
            app1.extend(b"Exif\0\0");
            app1.extend(&tiff);
            [&jpg[..2], &app1, &jpg[2..]].concat()
        };
        let (out, w, h) = fuse_jpegs(&[frame(60), frame(180)], None).unwrap();
        assert_eq!((w, h), (2, 4), "frames rotated upright before merging");
        let img = crate::imaging::decode_jpeg(&out, None).unwrap();
        assert_eq!((img.w, img.h), (2, 4), "orientation reset: not rotated a second time");
        assert_eq!(img.space, crate::colour::Space::AdobeRgb, "colour space carried over");
    }

    #[test]
    fn bright_scenes_get_a_gain_map() {
        let (w, h) = (128, 32);
        let jpeg = |px: &[u8]| {
            let mut j = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut j, 95)
                .encode(px, w as u32, h as u32, image::ExtendedColorType::Rgb8)
                .unwrap();
            j
        };
        // -2 / 0 / +2 EV of a scene whose bright end is 4x past the middle frame's white
        let bright: Vec<Vec<u8>> = [1.0, 4.0, 16.0].iter().map(|g| jpeg(&scene(w, h, g * 4.0))).collect();
        let frames: Vec<_> = bright.iter().map(|j| crate::imaging::decode_jpeg(j, None).unwrap()).collect();
        let e = bracket_exposures(&bright, &frames);
        assert!((e[1] / e[0] - 4.0).abs() < 0.8 && (e[2] / e[1] - 4.0).abs() < 1.2, "estimated exposures {e:?}");
        let (out, ..) = fuse_jpegs(&bright, None).unwrap();
        assert!(out.windows(4).any(|w| w == b"MPF\0"), "gain map written");
        assert!(out.windows(12).any(|w| w == b"ICC_PROFILE\0"), "colour space embedded");
        // Dim scene: nothing past white in the middle frame, so no gain map
        let dim: Vec<Vec<u8>> = [0.0625, 0.25, 1.0].iter().map(|g| jpeg(&scene(w, h, g * 0.2))).collect();
        let (out, ..) = fuse_jpegs(&dim, None).unwrap();
        assert!(!out.windows(4).any(|w| w == b"MPF\0"), "no HDR content, plain JPEG");
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn speed_5_frames_6mp() {
        let (w, h) = (3000, 2000);
        let f: Vec<Vec<u8>> =
            (0..5).map(|i| (0..w * h * 3).map(|p| ((p * 7 + i * 40) % 256) as u8).collect()).collect();
        let r: Vec<&[u8]> = f.iter().map(|v| v.as_slice()).collect();
        let t = std::time::Instant::now();
        let out = super::fuse(w, h, &r);
        eprintln!("fused 5 x {w}x{h} in {:.2}s", t.elapsed().as_secs_f32());
        assert_eq!(out.len(), w * h * 3);
    }
}
