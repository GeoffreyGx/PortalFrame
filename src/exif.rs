//! Minimal TIFF/EXIF reader: the few tags PortalFrame needs from camera files
//! (colour space, exposure). Works on a JPEG's APP1 payload or a whole TIFF-based RAW.

pub struct Tiff<'a> {
    d: &'a [u8],
    le: bool,
}

/// One IFD entry: where it is and its TIFF type.
pub struct Entry {
    pub at: usize,
    kind: u16,
}

impl<'a> Tiff<'a> {
    /// `d` starts with the TIFF header ("II*\0" / "MM\0*"); an "Exif\0\0" prefix is skipped.
    pub fn new(d: &'a [u8]) -> Option<Self> {
        let d = d.strip_prefix(b"Exif\0\0").unwrap_or(d);
        let le = match d.get(0..2)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        Some(Tiff { d, le })
    }
    pub fn bytes(&self, o: usize, n: usize) -> Option<&'a [u8]> {
        self.d.get(o..o + n)
    }
    pub fn u16_at(&self, o: usize) -> Option<u16> {
        let b: [u8; 2] = self.d.get(o..o + 2)?.try_into().ok()?;
        Some(if self.le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    }
    pub fn u32_at(&self, o: usize) -> Option<u32> {
        let b: [u8; 4] = self.d.get(o..o + 4)?.try_into().ok()?;
        Some(if self.le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    }
    pub fn ifd0(&self) -> Option<usize> {
        self.u32_at(4).map(|o| o as usize)
    }
    pub fn exif_ifd(&self) -> Option<usize> {
        let e = self.find(self.ifd0()?, 0x8769)?;
        self.u32_value(&e).map(|o| o as usize)
    }
    pub fn find(&self, ifd: usize, tag: u16) -> Option<Entry> {
        let n = self.u16_at(ifd)? as usize;
        (0..n.min(1024)).map(|i| ifd + 2 + i * 12).find_map(|at| {
            if self.u16_at(at)? != tag {
                return None;
            }
            Some(Entry { at, kind: self.u16_at(at + 2)? })
        })
    }
    pub fn u16_value(&self, e: &Entry) -> Option<u16> {
        self.u16_at(e.at + 8)
    }
    /// SHORT or LONG value
    pub fn u32_value(&self, e: &Entry) -> Option<u32> {
        if e.kind == 3 { self.u16_value(e).map(u32::from) } else { self.u32_at(e.at + 8) }
    }
    /// RATIONAL (stored at an offset) or SHORT/LONG as a number
    pub fn number(&self, e: &Entry) -> Option<f64> {
        match e.kind {
            5 => {
                let o = self.u32_at(e.at + 8)? as usize;
                let (n, d) = (self.u32_at(o)?, self.u32_at(o + 4)?);
                (d != 0).then(|| n as f64 / d as f64)
            }
            3 | 4 => self.u32_value(e).map(f64::from),
            _ => None,
        }
    }
}

/// Relative exposure of a shot from its EXIF: exposure time × ISO / f-number².
/// Only ratios between frames of one bracket matter.
pub fn exposure(tiff: &[u8]) -> Option<f64> {
    let t = Tiff::new(tiff)?;
    let exif = t.exif_ifd()?;
    let get = |tag| t.find(exif, tag).and_then(|e| t.number(&e));
    let time = get(0x829A)?; // ExposureTime
    let iso = get(0x8827).unwrap_or(100.0); // ISO
    let f = get(0x829D).unwrap_or(1.0); // FNumber
    (time > 0.0 && f > 0.0).then(|| time * iso / (f * f))
}

#[cfg(test)]
pub mod tests {
    /// A little-endian TIFF with IFD0 -> EXIF IFD holding the given (tag, type, value)
    /// entries; RATIONAL values are (numerator, denominator).
    pub fn exif_tiff(entries: &[(u16, u16, (u32, u32))]) -> Vec<u8> {
        let mut t: Vec<u8> = b"II*\0".to_vec();
        t.extend(8u32.to_le_bytes());
        // IFD0 at 8: ExifIFD -> 26
        t.extend(1u16.to_le_bytes());
        t.extend(0x8769u16.to_le_bytes());
        t.extend(4u16.to_le_bytes());
        t.extend(1u32.to_le_bytes());
        t.extend(26u32.to_le_bytes());
        t.extend(0u32.to_le_bytes());
        // EXIF IFD at 26, rationals after it
        let data_at = 26 + 2 + entries.len() * 12 + 4;
        let mut data = Vec::new();
        t.extend((entries.len() as u16).to_le_bytes());
        for &(tag, kind, (a, b)) in entries {
            t.extend(tag.to_le_bytes());
            t.extend(kind.to_le_bytes());
            t.extend(1u32.to_le_bytes());
            if kind == 5 {
                t.extend(((data_at + data.len()) as u32).to_le_bytes());
                data.extend(a.to_le_bytes());
                data.extend(b.to_le_bytes());
            } else {
                t.extend(a.to_le_bytes());
            }
        }
        t.extend(0u32.to_le_bytes());
        t.extend(data);
        t
    }

    #[test]
    fn exposure_from_exif() {
        // 1/30 s, f/1.8, ISO 800
        let t = exif_tiff(&[(0x829A, 5, (1, 30)), (0x829D, 5, (18, 10)), (0x8827, 3, (800, 0))]);
        let e = super::exposure(&t).unwrap();
        assert!((e - (1.0 / 30.0) * 800.0 / (1.8 * 1.8)).abs() < 1e-9);
        // One stop more light: 1/15 s
        let t2 = exif_tiff(&[(0x829A, 5, (1, 15)), (0x829D, 5, (18, 10)), (0x8827, 3, (800, 0))]);
        assert!((super::exposure(&t2).unwrap() / e - 2.0).abs() < 1e-9);
        assert_eq!(super::exposure(b"junk"), None);
    }
}
