//! Gain-map HDR JPEG writer (Adobe gain map 1.0 / Google Ultra HDR container, the
//! XMP form of ISO 21496-1 gain maps). The file is an ordinary JPEG for every viewer
//! (the SDR "base" rendition); HDR-capable viewers also read a small greyscale JPEG
//! appended after it, the gain map, and brighten each pixel by up to `max` stops:
//!
//!   hdr = (sdr + offset_sdr) * 2^(min + (max - min) * map^(1/gamma)) - offset_hdr
//!
//! (in the base image's linear light, all channels alike). The two images are linked
//! by an XMP container directory and an MPF (CIPA DC-007) index.

/// A single-channel gain map and how to read it.
pub struct GainMap {
    pub w: u32,
    pub h: u32,
    /// Encoded map values, row-major, `w * h`
    pub data: Vec<u8>,
    /// log2 of the smallest and largest gain the map encodes
    pub min: f32,
    pub max: f32,
    pub gamma: f32,
    pub offset_sdr: f32,
    pub offset_hdr: f32,
    /// log2 of the display headroom at which the map starts / is fully applied
    pub capacity_min: f32,
    pub capacity_max: f32,
}

impl GainMap {
    /// Encode a gain (linear factor) as a map value.
    pub fn encode(&self, gain: f32) -> u8 {
        let l = gain.max(1e-6).log2().clamp(self.min, self.max);
        let t = if self.max > self.min { (l - self.min) / (self.max - self.min) } else { 0.0 };
        (t.powf(1.0 / self.gamma) * 255.0).round() as u8
    }

    /// The gain (linear factor) a map value stands for, fully applied.
    #[cfg(test)]
    pub fn decode(&self, v: u8) -> f32 {
        let t = (v as f32 / 255.0).powf(self.gamma);
        (self.min + (self.max - self.min) * t).exp2()
    }
}

const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

fn app_segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut s = vec![0xFF, marker];
    s.extend(((payload.len() + 2) as u16).to_be_bytes());
    s.extend(payload);
    s
}

fn xmp(body: &str) -> Vec<u8> {
    let doc = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"PortalFrame\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">{body}</rdf:RDF></x:xmpmeta>"
    );
    app_segment(0xE1, &[XMP_HEADER, doc.as_bytes()].concat())
}

/// Gain-map image XMP: how to apply it.
fn gain_xmp(g: &GainMap) -> Vec<u8> {
    xmp(&format!(
        "<rdf:Description rdf:about=\"\" xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" \
         hdrgm:Version=\"1.0\" hdrgm:GainMapMin=\"{}\" hdrgm:GainMapMax=\"{}\" hdrgm:Gamma=\"{}\" \
         hdrgm:OffsetSDR=\"{}\" hdrgm:OffsetHDR=\"{}\" hdrgm:HDRCapacityMin=\"{}\" \
         hdrgm:HDRCapacityMax=\"{}\" hdrgm:BaseRenditionIsHDR=\"False\"/>",
        g.min, g.max, g.gamma, g.offset_sdr, g.offset_hdr, g.capacity_min, g.capacity_max
    ))
}

/// Primary image XMP: the container directory pointing at the gain map.
fn primary_xmp(gain_len: usize) -> Vec<u8> {
    xmp(&format!(
        "<rdf:Description rdf:about=\"\" xmlns:Container=\"http://ns.google.com/photos/1.0/container/\" \
         xmlns:Item=\"http://ns.google.com/photos/1.0/container/item/\" \
         xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" hdrgm:Version=\"1.0\">\
         <Container:Directory><rdf:Seq>\
         <rdf:li rdf:parseType=\"Resource\"><Container:Item Item:Semantic=\"Primary\" Item:Mime=\"image/jpeg\"/></rdf:li>\
         <rdf:li rdf:parseType=\"Resource\"><Container:Item Item:Semantic=\"GainMap\" Item:Mime=\"image/jpeg\" \
         Item:Length=\"{gain_len}\"/></rdf:li></rdf:Seq></Container:Directory></rdf:Description>"
    ))
}

/// MPF APP2 segment listing the primary image and the gain map. Offsets count from
/// the TIFF header inside this segment, which sits `mpf_at` bytes into the file.
fn mpf(primary_len: usize, gain_len: usize, mpf_at: usize) -> Vec<u8> {
    let tiff_at = mpf_at + 4 + 4; // FF E2, length, "MPF\0"
    let gain_offset = primary_len.wrapping_sub(tiff_at) as u32; // (size probe calls with zeros)
    let mut p = b"MPF\0".to_vec();
    p.extend(b"MM\0\x2A");
    p.extend(8u32.to_be_bytes()); // first IFD right after the header
    p.extend(3u16.to_be_bytes());
    let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        [&tag.to_be_bytes()[..], &kind.to_be_bytes(), &count.to_be_bytes(), &value].concat()
    };
    p.extend(entry(0xB000, 7, 4, *b"0100")); // MPFVersion
    p.extend(entry(0xB001, 4, 1, 2u32.to_be_bytes())); // NumberOfImages
    let entries_at = 8 + 2 + 3 * 12 + 4; // after the IFD and its next-IFD pointer
    p.extend(entry(0xB002, 7, 32, (entries_at as u32).to_be_bytes())); // MPEntry
    p.extend(0u32.to_be_bytes());
    // MP entries: attribute, size, offset, two dependent-image entries
    p.extend(0x0003_0000u32.to_be_bytes()); // primary image, baseline JPEG
    p.extend((primary_len as u32).to_be_bytes());
    p.extend(0u32.to_be_bytes());
    p.extend([0; 4]);
    p.extend(0u32.to_be_bytes());
    p.extend((gain_len as u32).to_be_bytes());
    p.extend(gain_offset.to_be_bytes());
    p.extend([0; 4]);
    app_segment(0xE2, &p)
}

/// Encode the gain map as a greyscale JPEG with its XMP.
fn gain_jpeg(g: &GainMap) -> Result<Vec<u8>, String> {
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90)
        .encode(&g.data, g.w, g.h, image::ExtendedColorType::L8)
        .map_err(|e| e.to_string())?;
    // Insert the XMP right after SOI (and the encoder's JFIF APP0, if any)
    let at = after_app0(&jpg);
    Ok([&jpg[..at], &gain_xmp(g), &jpg[at..]].concat())
}

fn after_app0(jpg: &[u8]) -> usize {
    if jpg.get(2..4) == Some(&[0xFF, 0xE0][..]) { 4 + u16::from_be_bytes([jpg[4], jpg[5]]) as usize } else { 2 }
}

/// Turn an SDR JPEG (with its own EXIF/ICC segments) into a gain-map HDR JPEG.
pub fn write(primary: &[u8], g: &GainMap) -> Result<Vec<u8>, String> {
    if !primary.starts_with(&[0xFF, 0xD8]) {
        return Err("not a JPEG".into());
    }
    let gain = gain_jpeg(g)?;
    // Primary: SOI [APP0] [existing APPn...] XMP MPF ...rest. The MPF segment goes after
    // every other APP segment it doesn't count, and its size is fixed, so the offsets
    // can be computed before it is built.
    let mut at = 2;
    while primary.get(at) == Some(&0xFF) && primary.get(at + 1).is_some_and(|m| (0xE0..=0xEF).contains(m)) {
        at += 2 + u16::from_be_bytes([primary[at + 2], primary[at + 3]]) as usize;
    }
    let xmp = primary_xmp(gain.len());
    let mpf_at = at + xmp.len();
    let mpf_len = mpf(0, 0, 0).len();
    let primary_len = primary.len() + xmp.len() + mpf_len;
    let mpf = mpf(primary_len, gain.len(), mpf_at);
    debug_assert_eq!(mpf.len(), mpf_len);
    Ok([&primary[..at], &xmp, &mpf, &primary[at..], &gain].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> GainMap {
        GainMap {
            w: 4,
            h: 2,
            data: vec![0, 64, 128, 255, 0, 64, 128, 255],
            min: 0.0,
            max: 2.0,
            gamma: 1.0,
            offset_sdr: 1.0 / 64.0,
            offset_hdr: 1.0 / 64.0,
            capacity_min: 0.0,
            capacity_max: 2.0,
        }
    }

    #[test]
    fn encode_decode_gain() {
        let g = map();
        assert_eq!(g.encode(1.0), 0);
        assert_eq!(g.encode(4.0), 255);
        assert_eq!(g.encode(100.0), 255, "clamped to max");
        assert!((g.decode(g.encode(2.0)) - 2.0).abs() < 0.02);
    }

    #[test]
    fn container_layout() {
        let mut base = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut base, 90)
            .encode(&[128u8; 8 * 4 * 3], 8, 4, image::ExtendedColorType::Rgb8)
            .unwrap();
        let out = write(&base, &map()).unwrap();
        // Still a normal JPEG for SDR decoders
        let sdr = crate::imaging::decode_jpeg(&out, None).unwrap();
        assert_eq!((sdr.w, sdr.h), (8, 4));
        // MPF: find it, check the gain map offset lands on a JPEG SOI with the hdrgm XMP
        let mpf_at = out.windows(4).position(|w| w == b"MPF\0").unwrap();
        let tiff = mpf_at + 4;
        let rd = |o: usize| u32::from_be_bytes(out[o..o + 4].try_into().unwrap()) as usize;
        let entries = tiff + rd(tiff + 8 + 2 + 2 * 12 + 8);
        let (primary_len, gain_len, gain_off) = (rd(entries + 4), rd(entries + 20), rd(entries + 24));
        assert_eq!(primary_len + gain_len, out.len());
        assert_eq!(tiff + gain_off, primary_len, "offset is relative to the MPF TIFF header");
        assert_eq!(&out[primary_len..primary_len + 2], &[0xFF, 0xD8]);
        let gain = &out[primary_len..];
        assert!(gain.windows(17).any(|w| w == b"hdrgm:GainMapMax="));
        let gm = image::load_from_memory(gain).unwrap();
        assert_eq!((gm.width(), gm.height()), (4, 2));
    }
}
