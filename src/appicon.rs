//! The app icon, drawn procedurally so every size comes from one definition.
//!
//! Follows Apple's macOS app-icon template (Big Sur and later): a 1024×1024 canvas
//! with the icon body as an 824×824 rounded square ("squircle", continuous corners)
//! centred with a 100 px margin, and a soft drop shadow underneath. The artwork is
//! an amber camera-aperture iris on a dark body, matching the app's theme.

/// Design units: everything below is laid out on Apple's 1024 grid.
const CANVAS: f32 = 1024.0;
const BODY_HALF: f32 = 412.0; // 824 / 2
/// Superellipse exponent; ≈5 matches Apple's continuous-corner squircle.
const SQUIRCLE_N: f32 = 5.0;

const RING_OUT: f32 = 262.0;
const RING_IN: f32 = 228.0;
/// Apothem of the hexagonal opening in the middle of the iris.
const HOLE: f32 = 88.0;

type Rgba = [f32; 4]; // premultiplied, 0..1

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn rgb(r: u8, g: u8, b: u8) -> [f32; 3] {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

/// Paint `c` with opacity `a` over premultiplied `dst`.
fn over(dst: Rgba, c: [f32; 3], a: f32) -> Rgba {
    let k = 1.0 - a;
    [c[0] * a + dst[0] * k, c[1] * a + dst[1] * k, c[2] * a + dst[2] * k, a + dst[3] * k]
}

/// Superellipse "radius": < 1 inside the squircle of half-size `half`.
fn squircle(x: f32, y: f32, half: f32) -> f32 {
    let (u, v) = ((x / half).abs(), (y / half).abs());
    (u.powf(SQUIRCLE_N) + v.powf(SQUIRCLE_N)).powf(1.0 / SQUIRCLE_N)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Colour of one point (design units, origin at the canvas centre, y down).
fn sample(x: f32, y: f32) -> Rgba {
    let mut px: Rgba = [0.0; 4];

    // Drop shadow: soft, slightly below the body (Apple template style)
    let sd = (squircle(x, y - 12.0, BODY_HALF) - 1.0) * BODY_HALF; // ≈ distance in units
    let shadow = 0.38 * (1.0 - smoothstep(-14.0, 26.0, sd));
    px = over(px, [0.0; 3], shadow);

    let q = squircle(x, y, BODY_HALF);
    if q > 1.0 {
        return px;
    }
    // Body: dark vertical gradient with a faint lighter rim
    let t = (y + BODY_HALF) / (2.0 * BODY_HALF);
    let mut body = mix(rgb(44, 48, 58), rgb(15, 16, 21), t);
    let rim = smoothstep(0.975, 0.997, q);
    body = mix(body, rgb(78, 84, 98), rim * (1.0 - t) * 0.8);
    px = over(px, body, 1.0);

    let r = (x * x + y * y).sqrt();
    if r > RING_OUT + 1.0 {
        return px;
    }
    let theta = y.atan2(x);

    // Outer ring: bright amber, lit from the top
    if r >= RING_IN {
        let light = 0.5 - 0.5 * theta.sin(); // 1 at the top (screen y points down)
        let ring = mix(rgb(214, 128, 20), rgb(255, 205, 105), light);
        return over(px, ring, 1.0);
    }

    // Hexagonal opening (apothem HOLE, edge normals every 60°)
    let inside_hole = (0..6).all(|k| {
        let a = k as f32 * std::f32::consts::FRAC_PI_3 + std::f32::consts::FRAC_PI_6;
        x * a.cos() + y * a.sin() <= HOLE
    });
    if inside_hole {
        let glow = 1.0 - (r / HOLE).min(1.0);
        let hole = mix(rgb(10, 11, 15), rgb(34, 38, 48), glow * 0.6);
        // small specular glint, like light on a lens element
        let g = ((x + 28.0).powi(2) + (y + 30.0).powi(2)).sqrt();
        let glint = 1.0 - smoothstep(6.0, 22.0, g);
        return over(over(px, hole, 1.0), rgb(255, 240, 210), glint * 0.55);
    }

    // Blades: their edges continue the hexagon's sides tangentially outward, which
    // gives the curved, swirling look of a real iris.
    let phi = theta - (HOLE / r.max(HOLE)).acos() - std::f32::consts::FRAC_PI_6;
    let sector = phi / std::f32::consts::FRAC_PI_3;
    let k = sector.floor().rem_euclid(6.0) as usize;
    let frac = sector - sector.floor();
    const TONE: [f32; 6] = [1.0, 0.84, 0.70, 0.62, 0.74, 0.90];
    let blade = mix(rgb(120, 70, 12), rgb(247, 168, 40), TONE[k]);
    // Thin dark seam between blades (width ≈ 4 units at any radius)
    let seam_w = 4.0 / (r * std::f32::consts::FRAC_PI_3);
    let edge = frac.min(1.0 - frac);
    let seam = 1.0 - smoothstep(seam_w * 0.5, seam_w, edge);
    let c = mix(blade, rgb(70, 40, 8), seam * 0.85);
    over(px, c, 1.0)
}

/// Render the icon as straight (non-premultiplied) RGBA8, `size`×`size`.
pub fn render(size: u32) -> Vec<u8> {
    // Supersample for smooth edges; small sizes need more samples per pixel.
    let ss: u32 = match size {
        0..=64 => 8,
        65..=256 => 4,
        _ => 3,
    };
    let scale = CANVAS / size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px as f32 + (sx as f32 + 0.5) / ss as f32) * scale - CANVAS / 2.0;
                    let y = (py as f32 + (sy as f32 + 0.5) / ss as f32) * scale - CANVAS / 2.0;
                    let s = sample(x, y);
                    for i in 0..4 {
                        acc[i] += s[i];
                    }
                }
            }
            let n = (ss * ss) as f32;
            let a = acc[3] / n;
            let i = ((py * size + px) * 4) as usize;
            for c in 0..3 {
                let v = if a > 0.0 { acc[c] / n / a } else { 0.0 };
                out[i + c] = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
            out[i + 3] = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
    out
}

/// Icon for the window / Dock at runtime.
pub fn icon_data() -> eframe::egui::IconData {
    let size = 512;
    eframe::egui::IconData { rgba: render(size), width: size, height: size }
}

/// Write a macOS `.iconset` folder (all sizes Apple's `iconutil` expects) plus a
/// 1024 px `icon.png`. Used by `scripts/bundle-macos.sh` to build `AppIcon.icns`.
pub fn export(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let save = |px: u32, name: &str| -> Result<(), String> {
        let img = image::RgbaImage::from_raw(px, px, render(px)).ok_or("bad buffer")?;
        img.save(dir.join(name)).map_err(|e| format!("{name}: {e}"))
    };
    for pt in [16u32, 32, 128, 256, 512] {
        save(pt, &format!("icon_{pt}x{pt}.png"))?;
        save(pt * 2, &format!("icon_{pt}x{pt}@2x.png"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(img: &[u8], size: u32, x: u32, y: u32) -> u8 {
        img[((y * size + x) * 4 + 3) as usize]
    }

    #[test]
    fn follows_the_macos_grid() {
        let s = 256;
        let img = render(s);
        // The 100/1024 margin is empty (only the shadow may reach slightly into it)
        let margin = s * 100 / 1024;
        assert_eq!(alpha(&img, s, 2, s / 2), 0, "left margin must be transparent");
        assert_eq!(alpha(&img, s, s / 2, 2), 0, "top margin must be transparent");
        assert!(alpha(&img, s, margin - 6, s / 2) < 40);
        // The body fills the 824 square, and is opaque inside it
        assert_eq!(alpha(&img, s, margin + 3, s / 2), 255);
        assert_eq!(alpha(&img, s, s / 2, s / 2), 255);
        // Continuous corners: the corner of the 824 square itself is outside the body…
        assert!(alpha(&img, s, margin + 1, margin + 1) < 128);
        // …but much less rounded than a circle: a point at 15% in from the corner is inside
        let k = margin + (s - 2 * margin) * 15 / 100;
        assert_eq!(alpha(&img, s, k, k), 255);
        // Shadow sits below: more coverage under the bottom edge than above the top edge
        let below = alpha(&img, s, s / 2, s - margin + 2);
        let above = alpha(&img, s, s / 2, margin - 3);
        assert!(below > above, "shadow should fall downward ({below} vs {above})");
    }

    #[test]
    fn exports_a_complete_iconset() {
        let d = std::env::temp_dir().join(format!("pf-iconset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        export(&d).unwrap();
        let mut names: Vec<String> =
            std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into()).collect();
        names.sort();
        assert_eq!(names.len(), 10);
        assert!(names.contains(&"icon_512x512@2x.png".to_string()));
        let big = image::open(d.join("icon_512x512@2x.png")).unwrap();
        assert_eq!((big.width(), big.height()), (1024, 1024));
        let _ = std::fs::remove_dir_all(&d);
    }
}
