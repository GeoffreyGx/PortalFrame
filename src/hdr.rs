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
pub fn fuse_jpegs(jpegs: &[Vec<u8>], max_dim: Option<u32>) -> Result<(Vec<u8>, usize, usize), String> {
    // Orientation-aware decode: the output has no EXIF, so its pixels must be upright.
    let decoded: Vec<image::RgbImage> = jpegs
        .iter()
        .map(|j| {
            let rgb = crate::imaging::decode_jpeg(j, max_dim)?;
            image::RgbImage::from_raw(rgb.w as u32, rgb.h as u32, (*rgb.px).clone())
                .ok_or_else(|| "bad image buffer".to_string())
        })
        .collect::<Result<_, String>>()?;
    let (w, h) = decoded[0].dimensions();
    if decoded.iter().any(|d| d.dimensions() != (w, h)) {
        return Err("bracket frames have different sizes (image quality changed mid-bracket?)".into());
    }
    let refs: Vec<&[u8]> = decoded.iter().map(|d| d.as_raw().as_slice()).collect();
    let px = fuse(w as usize, h as usize, &refs);
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
    enc.encode(&px, w, h, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
    Ok((out, w as usize, h as usize))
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
