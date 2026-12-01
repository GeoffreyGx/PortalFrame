//! Colour management for display: pictures are converted from their own colour space
//! (sRGB, Adobe RGB, Display P3, or any matrix/TRC ICC profile such as ProPhoto) to the
//! space the window is tagged with: Display P3 on macOS (see `app::macos`), where the
//! system then matches it to each screen; sRGB elsewhere, the usual monitor default.
//!
//! Only the copy shown on screen is converted. Histograms, clipping and peaking keep
//! working on the file's own values, which is what "blown" means for the file.
//!
//! Matrix/shaper only (what cameras and photo editors write); LUT-based ICC profiles
//! are not parsed and fall back to sRGB.

use eframe::egui::{Color32, ColorImage};
use std::sync::{Arc, OnceLock};

/// Colour space of a decoded picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Space {
    /// sRGB, and the assumption for anything untagged
    #[default]
    Srgb,
    AdobeRgb,
    DisplayP3,
    /// Embedded ICC profile (matrix/TRC)
    Icc(Arc<Profile>),
}

/// RGB colour space as primaries (to PCS XYZ, D50) and one tone curve per channel.
#[derive(Debug, PartialEq)]
pub struct Profile {
    /// Linear RGB -> XYZ (D50, as in ICC); columns are the R, G, B colorants
    to_xyz: [[f64; 3]; 3],
    trc: [Trc; 3],
}

#[derive(Clone, Debug, PartialEq)]
enum Trc {
    Gamma(f64),
    /// IEC 61966-2-1 (sRGB and Display P3)
    Srgb,
    /// ICC parametric curve, function types 0-4: (type, g, a, b, c, d, e, f)
    Param(u16, [f64; 7]),
    /// Sampled curve, 0..=1 -> 0..=1
    Table(Vec<f64>),
}

impl Trc {
    fn decode(&self, v: f64) -> f64 {
        match self {
            Trc::Gamma(g) => v.powf(*g),
            Trc::Srgb => {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            }
            Trc::Param(kind, p) => {
                let [g, a, b, c, d, e, f] = *p;
                match kind {
                    0 => v.powf(g),
                    1 => {
                        if v >= -b / a {
                            (a * v + b).powf(g)
                        } else {
                            0.0
                        }
                    }
                    2 => {
                        if v >= -b / a {
                            (a * v + b).powf(g) + c
                        } else {
                            c
                        }
                    }
                    3 => {
                        if v >= d {
                            (a * v + b).powf(g)
                        } else {
                            c * v
                        }
                    }
                    _ => {
                        if v >= d {
                            (a * v + b).powf(g) + e
                        } else {
                            c * v + f
                        }
                    }
                }
            }
            Trc::Table(t) => {
                let x = v.clamp(0.0, 1.0) * (t.len() - 1) as f64;
                let i = (x as usize).min(t.len() - 2);
                t[i] + (t[i + 1] - t[i]) * (x - i as f64)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Built-in spaces
// ---------------------------------------------------------------------------

const D65: (f64, f64) = (0.3127, 0.3290);
/// ICC PCS white (D50), XYZ
const D50_XYZ: [f64; 3] = [0.9642, 1.0, 0.8249];

/// Primaries + white -> RGB-to-XYZ matrix, chromatically adapted to D50 (Bradford).
fn rgb_to_xyz_d50(r: (f64, f64), g: (f64, f64), b: (f64, f64), w: (f64, f64)) -> [[f64; 3]; 3] {
    let xyz = |(x, y): (f64, f64)| [x / y, 1.0, (1.0 - x - y) / y];
    let (pr, pg, pb, pw) = (xyz(r), xyz(g), xyz(b), xyz(w));
    let m = [[pr[0], pg[0], pb[0]], [pr[1], pg[1], pb[1]], [pr[2], pg[2], pb[2]]];
    let s = mul_vec(&inverse(&m), pw);
    let m = [
        [m[0][0] * s[0], m[0][1] * s[1], m[0][2] * s[2]],
        [m[1][0] * s[0], m[1][1] * s[1], m[1][2] * s[2]],
        [m[2][0] * s[0], m[2][1] * s[1], m[2][2] * s[2]],
    ];
    mul(&bradford(pw, D50_XYZ), &m)
}

/// Bradford chromatic adaptation from white `src` to white `dst` (XYZ).
fn bradford(src: [f64; 3], dst: [f64; 3]) -> [[f64; 3]; 3] {
    const B: [[f64; 3]; 3] = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
    let (s, d) = (mul_vec(&B, src), mul_vec(&B, dst));
    let scale = [[d[0] / s[0], 0.0, 0.0], [0.0, d[1] / s[1], 0.0], [0.0, 0.0, d[2] / s[2]]];
    mul(&inverse(&B), &mul(&scale, &B))
}

fn builtin(space: &Space) -> Option<&'static Profile> {
    static SRGB: OnceLock<Profile> = OnceLock::new();
    static ADOBE: OnceLock<Profile> = OnceLock::new();
    static P3: OnceLock<Profile> = OnceLock::new();
    Some(match space {
        Space::Srgb => SRGB.get_or_init(|| Profile {
            to_xyz: rgb_to_xyz_d50((0.64, 0.33), (0.30, 0.60), (0.15, 0.06), D65),
            trc: [Trc::Srgb, Trc::Srgb, Trc::Srgb],
        }),
        Space::AdobeRgb => ADOBE.get_or_init(|| {
            let g = Trc::Gamma(563.0 / 256.0);
            Profile {
                to_xyz: rgb_to_xyz_d50((0.64, 0.33), (0.21, 0.71), (0.15, 0.06), D65),
                trc: [g.clone(), g.clone(), g],
            }
        }),
        Space::DisplayP3 => P3.get_or_init(|| Profile {
            to_xyz: rgb_to_xyz_d50((0.680, 0.320), (0.265, 0.690), (0.150, 0.060), D65),
            trc: [Trc::Srgb, Trc::Srgb, Trc::Srgb],
        }),
        Space::Icc(_) => return None,
    })
}

impl Space {
    fn profile(&self) -> &Profile {
        match self {
            Space::Icc(p) => p,
            other => builtin(other).expect("built-in space"),
        }
    }
}

/// 8-bit value -> linear light, per channel, for pictures in `space`.
pub fn linear_table(space: &Space) -> [[f32; 256]; 3] {
    let p = space.profile();
    let mut t = [[0f32; 256]; 3];
    for (c, row) in t.iter_mut().enumerate() {
        for (i, v) in row.iter_mut().enumerate() {
            *v = p.trc[c].decode(i as f64 / 255.0) as f32;
        }
    }
    t
}

/// Weights giving relative luminance (Y) from linear RGB in `space`.
pub fn luma_weights(space: &Space) -> [f32; 3] {
    let y = space.profile().to_xyz[1];
    [y[0] as f32, y[1] as f32, y[2] as f32]
}

/// The space the windows show: Display P3 on macOS (windows are tagged with it), sRGB
/// elsewhere.
pub fn display_space() -> Space {
    if cfg!(target_os = "macos") { Space::DisplayP3 } else { Space::Srgb }
}

// ---------------------------------------------------------------------------
// Detection
// ---------------------------------------------------------------------------

/// Colour space of a JPEG: its embedded ICC profile, else the EXIF colour-space tags
/// (Canon/DCF mark Adobe RGB as ColorSpace "uncalibrated" + interop index "R03").
pub fn jpeg_space(icc: Option<&[u8]>, exif: Option<&[u8]>) -> Option<Space> {
    if let Some(s) = icc.and_then(from_icc) {
        return Some(s);
    }
    let exif = exif?;
    let tiff = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    exif_space(tiff)
}

/// Colour space from the EXIF block of a TIFF structure: a JPEG's APP1 payload or a
/// whole TIFF-based RAW file (CR2, NEF, ARW, DNG...), whose embedded preview carries
/// no tags of its own.
pub fn exif_space(tiff: &[u8]) -> Option<Space> {
    let t = crate::exif::Tiff::new(tiff)?;
    let exif = t.exif_ifd()?;
    let cs = t.find(exif, 0xA001).and_then(|e| t.u16_value(&e));
    let interop = t.find(exif, 0xA005).and_then(|e| t.u32_value(&e)).and_then(|o| {
        let e = t.find(o as usize, 0x0001)?;
        t.bytes(e.at + 8, 3).map(|b| b.to_vec())
    });
    match (cs, interop.as_deref()) {
        (Some(1), _) => Some(Space::Srgb),
        (Some(2), _) | (_, Some(b"R03")) => Some(Space::AdobeRgb),
        (_, Some(b"R98")) => Some(Space::Srgb),
        _ => None,
    }
}

/// A matrix/TRC ICC profile. Recognisable standard spaces map to the built-ins (so
/// their transforms are shared); anything else becomes `Space::Icc`.
pub fn from_icc(icc: &[u8]) -> Option<Space> {
    let be16 = |o: usize| Some(u16::from_be_bytes(icc.get(o..o + 2)?.try_into().ok()?));
    let be32 = |o: usize| Some(u32::from_be_bytes(icc.get(o..o + 4)?.try_into().ok()?));
    let s15 = |o: usize| Some(be32(o)? as i32 as f64 / 65536.0);
    if icc.get(16..20)? != b"RGB " || icc.get(20..24)? != b"XYZ " {
        return None;
    }
    let count = be32(128)? as usize;
    let tag = |sig: &[u8; 4]| {
        (0..count.min(256)).find_map(|i| {
            let e = 132 + i * 12;
            (icc.get(e..e + 4)? == sig).then(|| Some((be32(e + 4)? as usize, be32(e + 8)? as usize)))?
        })
    };
    let xyz = |sig: &[u8; 4]| -> Option<[f64; 3]> {
        let (o, _) = tag(sig)?;
        (icc.get(o..o + 4)? == b"XYZ ").then_some(())?;
        Some([s15(o + 8)?, s15(o + 12)?, s15(o + 16)?])
    };
    let curve = |sig: &[u8; 4]| -> Option<Trc> {
        let (o, _) = tag(sig)?;
        match icc.get(o..o + 4)? {
            b"curv" => {
                let n = be32(o + 8)? as usize;
                match n {
                    0 => Some(Trc::Gamma(1.0)),
                    1 => Some(Trc::Gamma(be16(o + 12)? as f64 / 256.0)),
                    _ => Some(Trc::Table(
                        (0..n.min(65536))
                            .map(|i| Some(be16(o + 12 + 2 * i)? as f64 / 65535.0))
                            .collect::<Option<_>>()?,
                    )),
                }
            }
            b"para" => {
                let kind = be16(o + 8)?;
                let n = [1, 3, 4, 5, 7].get(kind as usize).copied()?;
                let mut p = [0.0; 7];
                for (i, v) in p.iter_mut().enumerate().take(n) {
                    *v = s15(o + 12 + 4 * i)?;
                }
                Some(Trc::Param(kind, p))
            }
            _ => None,
        }
    };
    let (r, g, b) = (xyz(b"rXYZ")?, xyz(b"gXYZ")?, xyz(b"bXYZ")?);
    let p = Profile {
        to_xyz: [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]],
        trc: [curve(b"rTRC")?, curve(b"gTRC")?, curve(b"bTRC")?],
    };
    // Same primaries and curves as a built-in (within ICC's fixed-point precision)?
    for s in [Space::Srgb, Space::AdobeRgb, Space::DisplayP3] {
        if same_space(&p, s.profile()) {
            return Some(s);
        }
    }
    Some(Space::Icc(Arc::new(p)))
}

fn same_space(a: &Profile, b: &Profile) -> bool {
    let close = a.to_xyz.iter().flatten().zip(b.to_xyz.iter().flatten()).all(|(x, y)| (x - y).abs() < 0.002);
    close
        && (0..=16).all(|i| {
            let v = i as f64 / 16.0;
            (0..3).all(|c| (a.trc[c].decode(v) - b.trc[c].decode(v)).abs() < 0.002)
        })
}

// ---------------------------------------------------------------------------
// ICC writer
// ---------------------------------------------------------------------------

/// An ICC v4 display profile for a built-in space, to embed in files PortalFrame
/// writes (HDR merges), so every viewer knows their colour space.
pub fn icc_profile(space: &Space) -> Option<Vec<u8>> {
    let name = match space {
        Space::Srgb => "sRGB",
        Space::AdobeRgb => "Adobe RGB (1998) compatible",
        Space::DisplayP3 => "Display P3",
        Space::Icc(_) => return None,
    };
    let p = space.profile();
    let s15 = |v: f64| ((v * 65536.0).round() as i32).to_be_bytes();
    let xyz = |v: [f64; 3]| -> Vec<u8> { [&b"XYZ \0\0\0\0"[..], &s15(v[0]), &s15(v[1]), &s15(v[2])].concat() };
    let mluc = |text: &str| -> Vec<u8> {
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        [
            &b"mluc\0\0\0\0"[..],
            &1u32.to_be_bytes(),
            &12u32.to_be_bytes(),
            b"enUS",
            &(utf16.len() as u32).to_be_bytes(),
            &28u32.to_be_bytes(),
            &utf16,
        ]
        .concat()
    };
    let curve = match &p.trc[0] {
        Trc::Gamma(g) => {
            [&b"curv\0\0\0\0"[..], &1u32.to_be_bytes(), &((g * 256.0).round() as u16).to_be_bytes()].concat()
        }
        Trc::Srgb => [
            &b"para\0\0\0\0"[..],
            &3u16.to_be_bytes(),
            &[0, 0],
            &s15(2.4),
            &s15(1.0 / 1.055),
            &s15(0.055 / 1.055),
            &s15(1.0 / 12.92),
            &s15(0.04045),
        ]
        .concat(),
        _ => return None,
    };
    let col = |i: usize| [p.to_xyz[0][i], p.to_xyz[1][i], p.to_xyz[2][i]];
    // Chromatic adaptation used for the colorants (D65 -> D50)
    let d65 = [D65.0 / D65.1, 1.0, (1.0 - D65.0 - D65.1) / D65.1];
    let chad: Vec<u8> =
        [&b"sf32\0\0\0\0"[..], &bradford(d65, D50_XYZ).iter().flatten().flat_map(|v| s15(*v)).collect::<Vec<u8>>()]
            .concat();
    let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"desc", mluc(name)),
        (b"cprt", mluc("No copyright, use freely")),
        (b"wtpt", xyz(D50_XYZ)),
        (b"chad", chad),
        (b"rXYZ", xyz(col(0))),
        (b"gXYZ", xyz(col(1))),
        (b"bXYZ", xyz(col(2))),
        (b"rTRC", curve.clone()),
        (b"gTRC", curve.clone()),
        (b"bTRC", curve),
    ];
    let table_end = 128 + 4 + tags.len() * 12;
    let mut table = (tags.len() as u32).to_be_bytes().to_vec();
    let mut body = Vec::new();
    for (sig, data) in &tags {
        table.extend(*sig);
        table.extend(((table_end + body.len()) as u32).to_be_bytes());
        table.extend((data.len() as u32).to_be_bytes());
        body.extend(data);
        body.resize(body.len().div_ceil(4) * 4, 0);
    }
    let size = table_end + body.len();
    let mut h = vec![0u8; 128];
    h[0..4].copy_from_slice(&(size as u32).to_be_bytes());
    h[8..12].copy_from_slice(&0x0430_0000u32.to_be_bytes());
    h[12..16].copy_from_slice(b"mntr");
    h[16..20].copy_from_slice(b"RGB ");
    h[20..24].copy_from_slice(b"XYZ ");
    for (i, v) in [2026u16, 1, 1, 0, 0, 0].iter().enumerate() {
        h[24 + 2 * i..26 + 2 * i].copy_from_slice(&v.to_be_bytes());
    }
    h[36..40].copy_from_slice(b"acsp");
    for (i, v) in D50_XYZ.iter().enumerate() {
        h[68 + 4 * i..72 + 4 * i].copy_from_slice(&s15(*v));
    }
    h[80..84].copy_from_slice(b"PFrm");
    Some([h, table, body].concat())
}

// ---------------------------------------------------------------------------
// Transform
// ---------------------------------------------------------------------------

/// 8-bit RGB conversion between two spaces: per-channel decode table, 3×3 matrix in
/// linear light, sRGB-curve encode table (the display spaces both use that curve).
pub struct Transform {
    decode: [[f32; 256]; 3],
    m: [[f32; 3]; 3],
    identity: bool,
}

/// Linear 0..=1 -> 8-bit with the sRGB curve, sampled finely enough for dark tones.
const ENC_N: usize = 16384;
fn encode_table() -> &'static [u8; ENC_N] {
    static T: OnceLock<Box<[u8; ENC_N]>> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = Box::new([0u8; ENC_N]);
        for (i, v) in t.iter_mut().enumerate() {
            let l = i as f64 / (ENC_N - 1) as f64;
            let e = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
            *v = (e * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        t
    })
}

impl Transform {
    /// Conversion to a display space (sRGB or Display P3: both use the sRGB curve).
    pub fn new(from: &Space, to: &Space) -> Transform {
        let (a, b) = (from.profile(), to.profile());
        debug_assert!(b.trc.iter().all(|t| *t == Trc::Srgb), "display spaces use the sRGB curve");
        let m = mul(&inverse(&b.to_xyz), &a.to_xyz);
        let mut decode = [[0f32; 256]; 3];
        for (c, d) in decode.iter_mut().enumerate() {
            for (i, v) in d.iter_mut().enumerate() {
                *v = a.trc[c].decode(i as f64 / 255.0) as f32;
            }
        }
        Transform { decode, m: m.map(|r| r.map(|v| v as f32)), identity: from == to || same_space(a, b) }
    }

    #[inline]
    fn px(&self, r: u8, g: u8, b: u8, enc: &[u8; ENC_N]) -> [u8; 3] {
        let l = [self.decode[0][r as usize], self.decode[1][g as usize], self.decode[2][b as usize]];
        let m = &self.m;
        let out = |row: &[f32; 3]| {
            let v = row[0] * l[0] + row[1] * l[1] + row[2] * l[2];
            enc[((v.clamp(0.0, 1.0) * (ENC_N - 1) as f32) + 0.5) as usize]
        };
        [out(&m[0]), out(&m[1]), out(&m[2])]
    }

    /// Convert opaque pixels in place.
    pub fn apply(&self, pixels: &mut [Color32]) {
        if self.identity {
            return;
        }
        let enc = encode_table();
        for p in pixels {
            let [r, g, b] = self.px(p.r(), p.g(), p.b(), enc);
            *p = Color32::from_rgb(r, g, b);
        }
    }
}

/// Convert a picture's on-screen copy from `from` to the display space. The common
/// conversions are built once and shared.
pub fn to_display(from: &Space, img: &mut ColorImage) {
    static CACHE: OnceLock<[Transform; 3]> = OnceLock::new();
    let d = display_space();
    let cache = CACHE.get_or_init(|| {
        [Transform::new(&Space::Srgb, &d), Transform::new(&Space::AdobeRgb, &d), Transform::new(&Space::DisplayP3, &d)]
    });
    match from {
        Space::Srgb => cache[0].apply(&mut img.pixels),
        Space::AdobeRgb => cache[1].apply(&mut img.pixels),
        Space::DisplayP3 => cache[2].apply(&mut img.pixels),
        Space::Icc(_) => Transform::new(from, &d).apply(&mut img.pixels),
    }
}

// ---------------------------------------------------------------------------
// 3×3 maths
// ---------------------------------------------------------------------------

fn mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

fn mul_vec(a: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i][0] * v[0] + a[i][1] * v[1] + a[i][2] * v[2])
}

fn inverse(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [(e * i - f * h) / det, (c * h - b * i) / det, (b * f - c * e) / det],
        [(f * g - d * i) / det, (a * i - c * g) / det, (c * d - a * f) / det],
        [(d * h - e * g) / det, (b * g - a * h) / det, (a * e - b * d) / det],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv(from: Space, to: Space, rgb: [u8; 3]) -> [u8; 3] {
        let t = Transform::new(&from, &to);
        let mut px = [Color32::from_rgb(rgb[0], rgb[1], rgb[2])];
        t.apply(&mut px);
        [px[0].r(), px[0].g(), px[0].b()]
    }

    fn near(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (*x as i16 - y as i16).abs() <= 1)
    }

    #[test]
    fn srgb_to_p3_matches_reference_values() {
        // Reference: Apple ColorSync / CSS Color 4 (sRGB red is P3 0.9175 0.2003 0.1386)
        assert!(near(conv(Space::Srgb, Space::DisplayP3, [255, 0, 0]), [234, 51, 35]));
        assert!(near(conv(Space::Srgb, Space::DisplayP3, [0, 255, 0]), [117, 251, 76]));
        // Neutral greys are the same in both (same white, same curve)
        for v in [0u8, 1, 18, 128, 200, 255] {
            assert!(near(conv(Space::Srgb, Space::DisplayP3, [v, v, v]), [v, v, v]), "grey {v}");
        }
    }

    #[test]
    fn adobe_rgb_is_more_saturated_than_its_numbers_say() {
        // Adobe RGB (0,128,0) is a deeper green than sRGB (0,128,0): as P3 it must stay
        // greener than the same numbers read as sRGB
        let a = conv(Space::AdobeRgb, Space::DisplayP3, [0, 128, 0]);
        let s = conv(Space::Srgb, Space::DisplayP3, [0, 128, 0]);
        assert!(a[1] as i16 - a[0] as i16 > s[1] as i16 - s[0] as i16, "{a:?} vs {s:?}");
        // Greys stay neutral; Adobe's 2.2 gamma vs the sRGB curve shifts them slightly
        let g = conv(Space::AdobeRgb, Space::DisplayP3, [128, 128, 128]);
        assert!(g[0] == g[1] && g[1] == g[2] && (129..=131).contains(&g[0]), "{g:?}");
        assert!(Transform::new(&Space::DisplayP3, &Space::DisplayP3).identity);
    }

    /// A minimal matrix/TRC ICC profile, as editors and cameras embed them.
    fn icc(p: &Profile, gamma: f64) -> Vec<u8> {
        let mut tags: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        for (i, sig) in [b"rXYZ", b"gXYZ", b"bXYZ"].into_iter().enumerate() {
            let mut d = b"XYZ \0\0\0\0".to_vec();
            for row in &p.to_xyz {
                d.extend(((row[i] * 65536.0).round() as i32).to_be_bytes());
            }
            tags.push((*sig, d));
        }
        for sig in [b"rTRC", b"gTRC", b"bTRC"] {
            let mut d = b"curv\0\0\0\0".to_vec();
            d.extend(1u32.to_be_bytes());
            d.extend(((gamma * 256.0).round() as u16).to_be_bytes());
            tags.push((*sig, d));
        }
        let mut out = vec![0u8; 128];
        out[16..20].copy_from_slice(b"RGB ");
        out[20..24].copy_from_slice(b"XYZ ");
        out.extend((tags.len() as u32).to_be_bytes());
        let mut off = 132 + tags.len() * 12;
        let mut body = Vec::new();
        for (sig, d) in &tags {
            out.extend(sig);
            out.extend((off as u32).to_be_bytes());
            out.extend((d.len() as u32).to_be_bytes());
            body.extend(d);
            body.resize(body.len().div_ceil(4) * 4, 0);
            off = 132 + tags.len() * 12 + body.len();
        }
        out.extend(body);
        out
    }

    #[test]
    fn icc_profiles_are_read() {
        // An embedded Adobe RGB profile is recognised as Adobe RGB
        let adobe = icc(Space::AdobeRgb.profile(), 563.0 / 256.0);
        assert_eq!(from_icc(&adobe), Some(Space::AdobeRgb));
        // ProPhoto-like primaries: a profile of its own, converted like any other
        let pro = Profile {
            to_xyz: rgb_to_xyz_d50((0.7347, 0.2653), (0.1596, 0.8404), (0.0366, 0.0001), (0.3457, 0.3585)),
            trc: [Trc::Gamma(1.8), Trc::Gamma(1.8), Trc::Gamma(1.8)],
        };
        let space = from_icc(&icc(&pro, 1.8)).unwrap();
        assert!(matches!(space, Space::Icc(_)));
        let g = conv(space, Space::DisplayP3, [255, 255, 255]);
        assert!(near(g, [255, 255, 255]), "white stays white: {g:?}");
        assert_eq!(from_icc(b"not a profile"), None);
    }

    #[test]
    fn exif_colour_space_tags() {
        // IFD0 -> EXIF IFD (ColorSpace = 0xFFFF, interop -> "R03") as Canon writes Adobe RGB
        let mut t: Vec<u8> = b"II*\0".to_vec();
        t.extend(8u32.to_le_bytes());
        let entry = |tag: u16, kind: u16, val: u32| {
            let mut e = tag.to_le_bytes().to_vec();
            e.extend(kind.to_le_bytes());
            e.extend(1u32.to_le_bytes());
            e.extend(val.to_le_bytes());
            e
        };
        // IFD0 at 8: one entry (ExifIFD -> 26)
        t.extend(1u16.to_le_bytes());
        t.extend(entry(0x8769, 4, 26));
        t.extend(0u32.to_le_bytes());
        // EXIF IFD at 26: ColorSpace, InteropIFD -> 56
        t.extend(2u16.to_le_bytes());
        t.extend(entry(0xA001, 3, 0xFFFF));
        t.extend(entry(0xA005, 4, 56));
        t.extend(0u32.to_le_bytes());
        // Interop IFD at 56: InteroperabilityIndex "R03"
        t.extend(1u16.to_le_bytes());
        let mut e = 1u16.to_le_bytes().to_vec();
        e.extend(2u16.to_le_bytes());
        e.extend(4u32.to_le_bytes());
        e.extend(b"R03\0");
        t.extend(e);
        t.extend(0u32.to_le_bytes());
        assert_eq!(exif_space(&t), Some(Space::AdobeRgb));
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend(&t);
        assert_eq!(jpeg_space(None, Some(&exif)), Some(Space::AdobeRgb));
        // ColorSpace = 1 -> sRGB
        let mut srgb = t.clone();
        let at = 26 + 2 + 8; // value of the first EXIF entry
        srgb[at..at + 2].copy_from_slice(&1u16.to_le_bytes());
        assert_eq!(exif_space(&srgb), Some(Space::Srgb));
        assert_eq!(exif_space(b"nothing"), None);
    }

    #[test]
    fn written_icc_profiles_read_back() {
        for space in [Space::Srgb, Space::AdobeRgb, Space::DisplayP3] {
            let icc = icc_profile(&space).unwrap();
            assert_eq!(u32::from_be_bytes(icc[0..4].try_into().unwrap()) as usize, icc.len());
            assert_eq!(from_icc(&icc), Some(space.clone()), "{space:?}");
        }
    }
}
