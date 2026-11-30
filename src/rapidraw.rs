//! RapidRAW interoperability: ratings, pick/reject flags, colour labels and tags
//! stored in RapidRAW's `.rrdata` sidecars, so they show up in RapidRAW (and
//! changes made in RapidRAW show up here).
//!
//! Format (RapidRAW `src-tauri/src/metadata/sidecar.rs`, `library/tagging`):
//! - sidecar = `<file name incl. extension>.rrdata` next to the image
//! - JSON: `{ "version": 1, "rating": 0-5, "flag": "pick"|"reject" (optional),
//!   "adjustments": {...}|null, "tags": [..]|null, "exif": {...} (optional) }`
//! - colour label = one tag `color:<red|yellow|green|blue|purple>`
//! - user tag = `user:<lowercase text>`; other tags (AI tags) have no prefix
//!
//! We edit the JSON as a generic value so RapidRAW's edits (adjustments, AI tags,
//! EXIF cache, future fields) are always preserved.

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub const COLOR_PREFIX: &str = "color:";
pub const USER_PREFIX: &str = "user:";

/// RapidRAW's label colours (src/utils/adjustments.ts `COLOR_LABELS`).
pub const COLORS: [(&str, [u8; 3]); 5] = [
    ("red", [0xef, 0x44, 0x44]),
    ("yellow", [0xfa, 0xcc, 0x15]),
    ("green", [0x4a, 0xde, 0x80]),
    ("blue", [0x60, 0xa5, 0xfa]),
    ("purple", [0xa7, 0x8b, 0xfa]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Pick,
    Reject,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub rating: u8,
    pub flag: Option<Flag>,
    pub color: Option<String>,
    /// User tags, without the `user:` prefix
    pub tags: Vec<String>,
    /// RapidRAW's AI tags (read-only here)
    pub auto_tags: Vec<String>,
}

pub fn sidecar_path(image: &Path) -> PathBuf {
    let name = image.file_name().unwrap_or_default().to_string_lossy();
    image.with_file_name(format!("{name}.rrdata"))
}

fn read_value(image: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read_to_string(sidecar_path(image)).ok()?;
    match serde_json::from_str::<Value>(&text).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

pub fn has_sidecar(image: &Path) -> bool {
    sidecar_path(image).is_file()
}

pub fn read(image: &Path) -> Meta {
    let Some(m) = read_value(image) else { return Meta::default() };
    let mut meta = Meta {
        rating: m.get("rating").and_then(Value::as_u64).unwrap_or(0).min(5) as u8,
        flag: match m.get("flag").and_then(Value::as_str) {
            Some("pick") => Some(Flag::Pick),
            Some("reject") => Some(Flag::Reject),
            _ => None,
        },
        ..Default::default()
    };
    if let Some(tags) = m.get("tags").and_then(Value::as_array) {
        for t in tags.iter().filter_map(Value::as_str) {
            if let Some(c) = t.strip_prefix(COLOR_PREFIX) {
                meta.color = Some(c.to_string());
            } else if let Some(u) = t.strip_prefix(USER_PREFIX) {
                meta.tags.push(u.to_string());
            } else {
                meta.auto_tags.push(t.to_string());
            }
        }
    }
    meta
}

/// Metadata of a RAW+JPEG group: the first file that has a sidecar wins.
pub fn read_group(files: &[PathBuf]) -> Meta {
    files.iter().find(|f| has_sidecar(f)).map(|f| read(f)).unwrap_or_default()
}

/// Normalise a user tag the way RapidRAW does (trim + lowercase).
pub fn clean_tag(t: &str) -> String {
    t.trim().to_lowercase()
}

/// Write rating / flag / colour / user tags into the sidecar, keeping everything else.
pub fn write(image: &Path, meta: &Meta) -> std::io::Result<()> {
    let path = sidecar_path(image);
    let mut m = read_value(image).unwrap_or_else(|| {
        let mut m = Map::new();
        m.insert("version".into(), json!(1));
        m.insert("rating".into(), json!(0));
        m.insert("adjustments".into(), Value::Null);
        m.insert("tags".into(), Value::Null);
        m
    });

    m.insert("rating".into(), json!(meta.rating.min(5)));
    // RapidRAW: giving a rating clears a reject flag
    let flag = if meta.rating > 0 && meta.flag == Some(Flag::Reject) { None } else { meta.flag };
    match flag {
        Some(Flag::Pick) => {
            m.insert("flag".into(), json!("pick"));
        }
        Some(Flag::Reject) => {
            m.insert("flag".into(), json!("reject"));
        }
        None => {
            m.remove("flag");
        }
    }

    // Keep RapidRAW's own (AI) tags, replace colour + user tags
    let mut tags: Vec<String> = m
        .get("tags")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
        .unwrap_or_default();
    tags.retain(|t| !t.starts_with(COLOR_PREFIX) && !t.starts_with(USER_PREFIX));
    let mut user: Vec<String> = meta.tags.iter().map(|t| clean_tag(t)).filter(|t| !t.is_empty()).collect();
    user.sort();
    user.dedup();
    tags.extend(user.into_iter().map(|t| format!("{USER_PREFIX}{t}")));
    if let Some(c) = meta.color.as_deref().filter(|c| !c.is_empty()) {
        tags.push(format!("{COLOR_PREFIX}{c}"));
    }
    m.insert("tags".into(), if tags.is_empty() { Value::Null } else { json!(tags) });

    // Like RapidRAW: a sidecar holding nothing is removed rather than kept around
    let is_empty = m.iter().all(|(k, v)| match k.as_str() {
        "version" => true,
        "rating" => v.as_u64().unwrap_or(0) == 0,
        "adjustments" | "tags" => v.is_null(),
        _ => false,
    });
    if is_empty {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }

    // Atomic replace: RapidRAW may be reading the file at the same moment
    let json = serde_json::to_string_pretty(&Value::Object(m)).map_err(std::io::Error::other)?;
    let tmp = path.with_file_name(format!(".{}.pf-tmp", path.file_name().unwrap_or_default().to_string_lossy()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)
}

/// Apply to every file of a RAW+JPEG group (RapidRAW lists them separately).
pub fn write_group(files: &[PathBuf], meta: &Meta) -> std::io::Result<()> {
    for f in files {
        write(f, meta)?;
    }
    Ok(())
}

/// The RAW/JPEG siblings of `file` (same folder, same stem), including itself.
pub fn siblings(file: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (file.parent(), file.file_stem()) else { return vec![file.to_path_buf()] };
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.file_stem() == Some(stem) && p.extension().is_some_and(|x| x != "rrdata"))
                .filter(|p| crate::gallery::is_image(p))
                .collect()
        })
        .unwrap_or_default();
    if out.is_empty() {
        out.push(file.to_path_buf());
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pf-rr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sidecar_name_matches_rapidraw() {
        assert_eq!(sidecar_path(Path::new("/a/IMG_0001.CR2")), PathBuf::from("/a/IMG_0001.CR2.rrdata"));
    }

    #[test]
    fn writes_rapidraw_format_and_preserves_edits() {
        let d = tmpdir("preserve");
        let img = d.join("A.CR2");
        std::fs::write(&img, b"raw").unwrap();
        // A sidecar as RapidRAW writes it: edits + an AI tag + an old user tag + a label
        std::fs::write(
            sidecar_path(&img),
            r#"{"version":1,"rating":1,"adjustments":{"exposure":0.7,"masks":[]},
               "tags":["landscape","user:old","color:red"],"exif":{"Model":"Canon EOS 760D"},"futureField":42}"#,
        )
        .unwrap();
        let mut m = read(&img);
        assert_eq!(m.rating, 1);
        assert_eq!(m.color.as_deref(), Some("red"));
        assert_eq!(m.tags, ["old"]);
        assert_eq!(m.auto_tags, ["landscape"]);

        m.rating = 4;
        m.flag = Some(Flag::Pick);
        m.color = Some("blue".into());
        m.tags = vec!["  Sunset ".into(), "trip".into(), "sunset".into()];
        write(&img, &m).unwrap();

        let v: Value = serde_json::from_str(&std::fs::read_to_string(sidecar_path(&img)).unwrap()).unwrap();
        assert_eq!(v["rating"], 4);
        assert_eq!(v["flag"], "pick");
        assert_eq!(v["adjustments"]["exposure"], 0.7, "edits must be preserved");
        assert_eq!(v["exif"]["Model"], "Canon EOS 760D");
        assert_eq!(v["futureField"], 42, "unknown fields must be preserved");
        assert_eq!(v["tags"], json!(["landscape", "user:sunset", "user:trip", "color:blue"]));
        assert_eq!(read(&img).tags, ["sunset", "trip"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rating_clears_reject_like_rapidraw() {
        let d = tmpdir("reject");
        let img = d.join("B.JPG");
        write(&img, &Meta { flag: Some(Flag::Reject), ..Default::default() }).unwrap();
        assert_eq!(read(&img).flag, Some(Flag::Reject));
        write(&img, &Meta { rating: 3, flag: Some(Flag::Reject), ..Default::default() }).unwrap();
        assert_eq!(read(&img).flag, None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn empty_sidecar_is_removed_but_edits_keep_it() {
        let d = tmpdir("empty");
        let img = d.join("C.JPG");
        write(&img, &Meta { rating: 2, ..Default::default() }).unwrap();
        assert!(has_sidecar(&img));
        write(&img, &Meta::default()).unwrap();
        assert!(!has_sidecar(&img), "nothing left: sidecar should be removed");

        std::fs::write(sidecar_path(&img), r#"{"version":1,"rating":2,"adjustments":{"contrast":10},"tags":null}"#)
            .unwrap();
        write(&img, &Meta::default()).unwrap();
        assert!(has_sidecar(&img), "RapidRAW edits must never be deleted");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn new_sidecar_parses_as_rapidraw_image_metadata() {
        // Mirror of RapidRAW's ImageMetadata (serde default) to prove it would load our file.
        #[derive(serde::Deserialize)]
        #[serde(default)]
        #[allow(dead_code)]
        struct ImageMetadata {
            version: u32,
            rating: u8,
            flag: Option<String>,
            adjustments: Value,
            tags: Option<Vec<String>>,
        }
        impl Default for ImageMetadata {
            fn default() -> Self {
                ImageMetadata { version: 1, rating: 0, flag: None, adjustments: Value::Null, tags: None }
            }
        }
        let d = tmpdir("parse");
        let img = d.join("D.CR2");
        write(
            &img,
            &Meta { rating: 5, color: Some("green".into()), tags: vec!["portrait".into()], ..Default::default() },
        )
        .unwrap();
        let text = std::fs::read_to_string(sidecar_path(&img)).unwrap();
        let m: ImageMetadata = serde_json::from_str(&text).expect("RapidRAW must be able to parse it");
        assert_eq!(m.version, 1);
        assert_eq!(m.rating, 5);
        assert_eq!(m.tags.unwrap(), ["user:portrait", "color:green"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
