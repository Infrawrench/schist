//! `library.json`.

use crate::geo::GeoBounds;
use crate::paths::library_path;
use crate::people::{DeniedFace, PersonFile, TaggedFace};
use std::path::PathBuf;

/// A bucket as `library.json` holds it. Untagged so the shape saved
/// before buckets had rules — a bare `[name, [photos]]` pair — still
/// reads; writes always use the named form.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum BucketFile {
    Rich {
        name: String,
        #[serde(default)]
        exclude_nsfw: bool,
        #[serde(default)]
        photos: Vec<PathBuf>,
        #[serde(default)]
        query: Option<String>,
        /// A content/place query whose matches are left out of the smart
        /// portion of the bucket. Older libraries simply have no exclusion.
        #[serde(default)]
        exclude_query: Option<String>,
        #[serde(default)]
        area: Option<(GeoBounds, String)>,
        /// A smart album's rules over the indexed metadata. Libraries
        /// written before smart albums have none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<crate::smart::RuleGroup>,
    },
    Plain(String, Vec<PathBuf>),
}

impl BucketFile {
    pub fn name(&self) -> &str {
        match self {
            BucketFile::Rich { name, .. } | BucketFile::Plain(name, _) => name,
        }
    }
    pub fn exclude_nsfw(&self) -> bool {
        matches!(
            self,
            BucketFile::Rich {
                exclude_nsfw: true,
                ..
            }
        )
    }
    pub fn photos(&self) -> &[PathBuf] {
        match self {
            BucketFile::Rich { photos, .. } | BucketFile::Plain(_, photos) => photos,
        }
    }
    pub fn query(&self) -> Option<&str> {
        match self {
            BucketFile::Rich { query, .. } => query.as_deref(),
            BucketFile::Plain(..) => None,
        }
    }
    pub fn exclude_query(&self) -> Option<&str> {
        match self {
            BucketFile::Rich { exclude_query, .. } => exclude_query.as_deref(),
            BucketFile::Plain(..) => None,
        }
    }
    pub fn area(&self) -> Option<&(GeoBounds, String)> {
        match self {
            BucketFile::Rich { area, .. } => area.as_ref(),
            BucketFile::Plain(..) => None,
        }
    }
    pub fn filter(&self) -> Option<&crate::smart::RuleGroup> {
        match self {
            BucketFile::Rich { filter, .. } => filter.as_ref(),
            BucketFile::Plain(..) => None,
        }
    }
}

/// What `library.json` persists: the watched folders, the recents, the
/// grid's preferences, the buckets, and the people — every name given
/// to a face, and every detected face waved away as not one. Everything
/// else — sections, thumbnails, the index, the detections themselves —
/// is derived from the disk.
#[derive(Default, serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct LibraryFile {
    pub folders: Vec<PathBuf>,
    /// Opaque account key whose gallery was last chosen over the local
    /// originals. This preference never authorizes an upload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_home: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub culling: std::collections::BTreeMap<PathBuf, crate::culling::PhotoCulling>,
    #[serde(default)]
    pub recents: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_editor: Option<PathBuf>,
    #[serde(default)]
    pub thumb_px: Option<f32>,
    #[serde(default)]
    pub group_by: Option<String>,
    #[serde(default)]
    pub buckets: Vec<BucketFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<PersonFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignored_faces: Vec<TaggedFace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied_faces: Vec<DeniedFace>,
    /// The slideshow's options as last used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slideshow: Option<crate::slideshow::SlideshowSettings>,
}

/// Stands in for the app container's path in the saved file on iOS,
/// where the container moves on every install of the app: a watched
/// folder saved as an absolute path would be lost at the next update.
const SANDBOX_TOKEN: &str = "$SANDBOX";

/// The sandbox path every in-container path is saved relative to; only
/// iOS relocates it.
fn sandbox_home() -> Option<String> {
    if cfg!(target_os = "ios") {
        std::env::var("HOME").ok().filter(|h| !h.is_empty())
    } else {
        None
    }
}

/// Paths saved under an earlier container of this app (before they were
/// saved relative, or by an older build) point at the container's old
/// name, `.../Application/<uuid>`; the contents moved with it, so point
/// them at the current one.
fn relocate_sandbox(text: String, home: &str) -> String {
    let Some((parent, current)) = home.rsplit_once('/') else {
        return text;
    };
    if current.is_empty() {
        return text;
    }
    let prefix = format!("{parent}/");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(&prefix) {
        let after = at + prefix.len();
        out.push_str(&rest[..after]);
        rest = &rest[after..];
        // A container name is a UUID: 36 ASCII characters up to the next
        // path separator.
        let id_len = rest.find(['/', '"']).unwrap_or(rest.len());
        if id_len == current.len() {
            out.push_str(current);
            rest = &rest[id_len..];
        }
    }
    out.push_str(rest);
    out
}

impl LibraryFile {
    /// Read the file, or the defaults when it is missing or unreadable.
    pub fn load() -> LibraryFile {
        library_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|text| match sandbox_home() {
                Some(home) => relocate_sandbox(text.replace(SANDBOX_TOKEN, &home), &home),
                None => text,
            })
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let Some(path) = library_path() else {
            anyhow::bail!("no config directory to save the library in");
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut text = serde_json::to_string_pretty(self)?;
        if let Some(home) = sandbox_home() {
            // Paths never need JSON escaping on iOS (no quotes or
            // backslashes in a container path), so the substitution is
            // safe on the serialised text.
            text = text.replace(&home, SANDBOX_TOKEN);
        }
        write_atomic(&path, text.as_bytes())?;
        Ok(())
    }
}

/// Publish a complete library or index in one rename. Unique sibling files
/// keep independent saves from writing into each other's temporary files.
pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp-{}-{serial}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn culling_atomic_save_replaces_complete_records() {
        let dir = std::env::temp_dir().join(format!("schist-culling-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.json");
        write_atomic(&path, br#"{"folders":[]}"#).unwrap();
        let mut library = LibraryFile::default();
        crate::culling::edit(
            &mut library.culling,
            &[PathBuf::from("/p/a.jpg")],
            crate::culling::CullEdit::Rating(5),
        );
        write_atomic(&path, &serde_json::to_vec(&library).unwrap()).unwrap();
        let loaded: LibraryFile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(loaded.culling[&PathBuf::from("/p/a.jpg")].rating, 5);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saved_paths_follow_the_container() {
        let text = r#"{"folders": ["/c/Application/AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA/Documents/Photos", "/elsewhere/Photos"]}"#.to_string();
        let moved = relocate_sandbox(text, "/c/Application/BBBBBBBB-BBBB-BBBB-BBBB-BBBBBBBBBBBB");
        assert!(
            moved.contains("/c/Application/BBBBBBBB-BBBB-BBBB-BBBB-BBBBBBBBBBBB/Documents/Photos")
        );
        assert!(moved.contains("/elsewhere/Photos"));
        assert!(!moved.contains("AAAAAAAA"));
    }

    #[test]
    fn bucket_content_filter_survives_saving_and_defaults_off_for_old_buckets() {
        for source in [
            r#"["Old", ["/a.jpg"]]"#,
            r#"{"name":"Old","photos":["/a.jpg"]}"#,
        ] {
            let bucket: BucketFile = serde_json::from_str(source).unwrap();
            assert!(!bucket.exclude_nsfw());
        }
        let bucket: BucketFile =
            serde_json::from_str(r#"{"name":"Family","photos":["/a.jpg"],"exclude_nsfw":true}"#)
                .unwrap();
        let saved = serde_json::to_string(&bucket).unwrap();
        let restored: BucketFile = serde_json::from_str(&saved).unwrap();
        assert!(restored.exclude_nsfw());
        assert_eq!(restored.photos(), &[PathBuf::from("/a.jpg")]);
        assert!(restored.query().is_none());
        assert!(restored.exclude_query().is_none());
    }

    #[test]
    fn smart_album_rules_and_slideshow_options_persist_and_old_files_still_read() {
        use crate::smart::{Match, Rule, RuleGroup};
        let old: LibraryFile = serde_json::from_str(
            r#"{"folders":["/p"],"buckets":[["Trip",["/a.jpg"]],{"name":"Dogs","query":"dog"}]}"#,
        )
        .unwrap();
        assert!(old.buckets.iter().all(|b| b.filter().is_none()));
        assert!(old.slideshow.is_none());
        let rules = RuleGroup {
            matching: Match::Any,
            rules: vec![Rule::Edited { yes: true }],
        };
        let file = LibraryFile {
            cloud_home: Some("account-a".into()),
            buckets: vec![BucketFile::Rich {
                name: "Edited".into(),
                exclude_nsfw: false,
                photos: Vec::new(),
                query: None,
                exclude_query: Some("screenshot".into()),
                area: None,
                filter: Some(rules.clone()),
            }],
            slideshow: Some(crate::slideshow::SlideshowSettings {
                shuffle: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let text = serde_json::to_string(&file).unwrap();
        let back: LibraryFile = serde_json::from_str(&text).unwrap();
        assert_eq!(back.cloud_home, file.cloud_home);
        assert_eq!(old.cloud_home, None);
        assert_eq!(back.buckets[0].filter(), Some(&rules));
        assert_eq!(back.buckets[0].exclude_query(), Some("screenshot"));
        assert!(back.slideshow.is_some_and(|s| s.shuffle));
        // A bucket without rules writes no `filter` key at all, so a file
        // read by an older build looks exactly as it did.
        let plain = BucketFile::Rich {
            name: "Plain".into(),
            exclude_nsfw: false,
            photos: Vec::new(),
            query: None,
            exclude_query: None,
            area: None,
            filter: None,
        };
        assert!(!serde_json::to_string(&plain).unwrap().contains("filter"));
    }

    #[test]
    fn buckets_saved_before_they_had_rules_still_read() {
        let legacy: Vec<BucketFile> =
            serde_json::from_str(r#"[["Trip", ["/a.jpg"]]]"#).expect("legacy shape");
        assert!(matches!(&legacy[0], BucketFile::Plain(name, photos)
            if name == "Trip" && photos == &[PathBuf::from("/a.jpg")]));
        let rich: Vec<BucketFile> = serde_json::from_str(
            r#"[{"name": "NYC dogs", "query": "dog",
                 "exclude_query": "screenshot",
                 "area": [{"south": 40.0, "west": -75.0, "north": 41.0, "east": -73.0}, "New York City"]}]"#,
        )
        .expect("rich shape");
        assert_eq!(rich[0].name(), "NYC dogs");
        assert_eq!(rich[0].query(), Some("dog"));
        assert_eq!(rich[0].exclude_query(), Some("screenshot"));
        assert!(rich[0]
            .area()
            .is_some_and(|(b, place)| place == "New York City" && b.contains(40.7, -74.0)));
    }
}
