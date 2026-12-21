//! The photo gallery: watched folders, thumbnails, camera import, and
//! the PSD backing files behind gallery edits.
//!
//! Half Picasa, half Lightroom: folders are watched in place rather than
//! copied into a catalogue, and edits never touch the original file.
//! Opening a photo from the gallery gives the document a hidden sidecar
//! (`<folder>/.schist/<name>.psd`) as its save path, so ⌘S writes the
//! layered edit there — with the previous state copied into
//! `.schist/versions/` first — and the gallery thumbnails render from
//! the sidecar once one exists. Desktop only: a browser tab has no
//! folders to watch and no cameras to mount, so the whole module is
//! compiled out of the web build.

use super::camera_import::{CloudImportTarget, ImportDestination};
use super::gallery_chrome::GridScroll;
use super::library_geo;
use super::*;
// The on-disk model — folders, buckets, the index snapshot, the caches
// beside the thumbnails — lives in `schist-gallery`, shared with the
// headless MCP server. This file is what the window does with it.
use schist_gallery::*;
pub use schist_gallery::{backing_psd, Entry, Section};
use schist_i18n::{t, tf, tn};
use std::collections::BTreeMap;
use std::path::Path;

/// Thumbnails decoded per background batch — in parallel, one task
/// each, so a batch costs its slowest decode rather than their sum.
/// Small enough that the first screenful streams in rather than
/// arriving all at once at the end.
const THUMB_BATCH: usize = 8;
/// Decoded thumbnails kept in memory before the least recently shown
/// go back to the disk cache. Each is up to 256 KB of BGRA, so this is
/// a ~256 MB ceiling where an afternoon of scrolling used to pin every
/// photo it ever passed.
const THUMB_KEEP: usize = 1024;
/// What the map shrinks to while the gallery is off screen: enough for
/// the first screenfuls to reappear instantly, a fraction of the RAM.
const THUMB_KEEP_PARKED: usize = 256;
/// The grid scrollbar's breathing room at each end of its track.
/// How many recently opened files the start screen lists.
const RECENTS_KEPT: usize = 10;
/// Longest edge the viewer decodes a photo at: enough to fill a
/// window, little enough to decode in the time a click takes.
pub(super) const VIEW_EDGE: u32 = 1600;
/// Longest edge the recogniser's face crops are cut from. A face in a
/// 256 px thumbnail is twenty pixels wide, which is not a face; the
/// detector is happy with the thumbnail, the recogniser is not.
const EMBED_EDGE: u32 = 1024;
/// Faces smaller than this in the thumbnail are texture, not people.
const MIN_FACE_PX: f32 = 12.0;
/// A face at least this wide in the thumbnail is cropped for the
/// recogniser straight from the thumbnail; smaller ones — a group
/// photo's — earn a larger decode of the original. The recogniser's
/// frame is 112 px, so this is a modest upsample at worst, and it
/// spares a portrait library a second full decode of every photo.
const EMBED_FROM_THUMB_PX: f32 = 72.0;
/// The face avatars in the sidebar and the people panel, in pixels.
pub(super) const AVATAR_PX: u32 = 64;

/// A thumbnail's place in the pipeline.
pub enum Thumb {
    /// Queued or decoding.
    Pending,
    Ready(Arc<RenderImage>),
    /// Decode failed; the cell shows a placeholder and nothing retries.
    Failed,
}

/// One queued thumbnail decode.
#[derive(Clone)]
struct ThumbJob {
    /// The original image path, which is what the grid keys cells by.
    key: PathBuf,
    /// What actually gets rendered: the PSD sidecar when one exists.
    source: PathBuf,
    mtime: u64,
    /// Queued by the search indexer rather than a visible cell: score
    /// and embed, but don't keep the pixels — a whole camera roll of
    /// retained thumbnails would be gigabytes.
    for_index: bool,
}

/// A named basket of photos, dragged in and acted on as a group — or,
/// with a rule set, a smart one that keeps filling itself.
#[derive(Clone)]
pub struct Bucket {
    pub name: String,
    /// Exclude flagged photos from manual and smart membership. Persisted.
    pub exclude_nsfw: bool,
    /// Photos put in by hand (drag, right-click). Persisted.
    pub photos: Vec<PathBuf>,
    /// The smart rule: a search query and/or a map area. Either being
    /// set makes the bucket fill itself from the index — both set
    /// means both must hold. Persisted.
    pub query: Option<String>,
    /// Matches of this content/place query are removed from the derived
    /// matches. Hand-added photos remain explicit overrides. Persisted.
    pub exclude_query: Option<String>,
    pub area: Option<(GeoBounds, String)>,
    /// A smart album's rules over the indexed metadata — rating, flag,
    /// keywords, camera, People and the rest. Holds alongside the
    /// query and area when those are set too. Persisted.
    pub filter: Option<smart::RuleGroup>,
    /// What the rule currently matches, best first. Derived — rebuilt
    /// whenever the index moves — so never persisted.
    pub matches: Vec<PathBuf>,
}

impl Bucket {
    pub fn is_smart(&self) -> bool {
        self.query.is_some()
            || self.exclude_query.is_some()
            || self.area.is_some()
            || self.is_album()
    }

    /// A smart album: a bucket defined by metadata rules, listed in the
    /// sidebar's own section.
    pub fn is_album(&self) -> bool {
        self.filter.is_some()
    }

    /// Everything in the bucket: the hand-picked photos in the order
    /// they were dropped, then what the rule matched.
    pub fn contents(&self, is_flagged: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        let mut all = self.photos.clone();
        for path in &self.matches {
            if !all.contains(path) {
                all.push(path.clone());
            }
        }
        if self.exclude_nsfw {
            all.retain(|path| !is_flagged(path));
        }
        all
    }

    /// The rule, described for people: what shows under the bucket's
    /// header and in its editor.
    pub fn rule_label(&self) -> String {
        let mut parts = Vec::new();
        if let Some(query) = &self.query {
            parts.push(tf!("library.bucket.rule_matches", query = query));
        }
        if let Some(query) = &self.exclude_query {
            parts.push(format!(
                "− {}",
                tf!("library.bucket.rule_matches", query = query)
            ));
        }
        if let Some((_, name)) = &self.area {
            parts.push(tf!("library.bucket.rule_taken_in", name = name));
        }
        if let Some(filter) = &self.filter {
            parts.push(super::library_smart::rules_summary(filter));
        }
        parts.join(" · ")
    }
}

/// What the gallery's right-click menu was opened on.
#[derive(Clone)]
pub enum GalleryContext {
    Photo(PathBuf),
    /// Freeze the clicked marker's members independently of selection or zoom.
    MapCluster(Vec<PathBuf>),
    Bucket(usize),
    /// "+ Add folder…" with a cloud signed in: local or cloud?
    AddFolder,
    /// "+ New bucket" with a cloud signed in: local or cloud?
    NewBucket,
    Person(usize),
    /// A watched local folder's row.
    LocalFolder(PathBuf),
}

/// What the sidebar's People rows show instead of the folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonFilter {
    /// One person's photos.
    Person(usize),
    /// Photos with detected faces nobody has named yet — Picasa's
    /// "Unnamed" album, where the naming gets done.
    Unnamed,
}

/// What the sidebar has narrowed the gallery to, resolved once.
enum Scope {
    All,
    Folder(PathBuf),
    Bucket(FxHashSet<PathBuf>),
}

/// What the sidebar's people counts were computed against.
#[derive(Clone, PartialEq)]
struct SummaryKey {
    index_gen: u64,
    people_rev: u64,
    bucket_filter: Option<usize>,
    folder_filter: Option<PathBuf>,
    map_filter: Option<GeoBounds>,
    culling_filter: schist_gallery::culling::CullFilter,
    smart_synced: Option<(u64, u64, u64)>,
}

/// The sidebar's people numbers, within the scope on show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PeopleSummary {
    /// Per person, in `people` order: their photos in scope.
    pub photo_counts: Vec<usize>,
    pub unnamed_faces: usize,
}

/// One face as the viewer shows it: the box, who it is (if anyone),
/// who it might be, and whether the detector or the user drew it.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceView {
    pub rect: FaceRect,
    pub person: Option<usize>,
    /// The recogniser put it with this person, nobody confirmed it.
    pub auto: bool,
    /// The recogniser's best guess and its cosine, for an unnamed face.
    pub suggestion: Option<(usize, f32)>,
    pub detected: bool,
}

/// The photo the viewer has decoded, at up to [`VIEW_EDGE`] px: the
/// pixels stay, for face crops and for the recogniser's look at a
/// face drawn by hand.
pub struct ViewImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
    pub render: Arc<RenderImage>,
}

/// The viewer: one photo on show instead of the grid, its faces to
/// name. Session-only, like the selection.
pub struct Viewer {
    pub path: PathBuf,
    pub image: Option<ViewImage>,
    pub loading: bool,
    /// Where the picture landed last paint, in window coordinates —
    /// what turns a pointer position into a fraction of the photo.
    pub image_bounds: Bounds<Pixels>,
    /// The picture's room, recorded each paint so the fit can be
    /// worked out before the image element is built.
    pub area: Bounds<Pixels>,
    /// A box being dragged out: where the press was and where the
    /// pointer is, as fractions of the photo.
    pub drawing: Option<((f32, f32), (f32, f32))>,
    /// The face being named.
    pub pick: Option<FaceRect>,
    /// The name field's live text.
    pub name: String,
    /// Face crops cut from the decoded picture, by face key.
    pub crops: FxHashMap<String, Arc<RenderImage>>,
    /// Where the photo sits in the grid's order, `(index, of)`, worked
    /// out once on opening rather than per frame.
    pub position: Option<(usize, usize)>,
}

/// A drag of gallery photos, headed for a folder or a bucket.
#[derive(Clone)]
pub struct GalleryDrag {
    pub paths: Vec<PathBuf>,
}

/// A query the engine already answered: its text embedding and the
/// place it named, so retyping — every prefix, every backspace — costs
/// a lookup instead of a model run.
#[derive(Clone)]
struct CachedQuery {
    text: Option<Arc<Vec<f32>>>,
    place: Option<library_geo::GeoMatch>,
}

impl CachedQuery {
    fn for_text(query: &str) -> Self {
        Self {
            text: if schist_neural::embed::ready() {
                schist_neural::embed::embed_text(query).map(Arc::new)
            } else {
                None
            },
            place: library_geo::find_place(query),
        }
    }
}

/// What the metadata pass learned about a photo beyond where and when:
/// the camera, the lens and the XMP keywords, which smart albums ask
/// about.
#[derive(Clone, Debug, Default)]
pub(super) struct PhotoDetails {
    camera: Option<String>,
    lens: Option<String>,
    keywords: Vec<String>,
}

impl PhotoDetails {
    fn of(meta: &PhotoMeta) -> PhotoDetails {
        PhotoDetails {
            camera: meta.camera.clone(),
            lens: meta.lens.clone(),
            keywords: meta.keywords.clone(),
        }
    }
}

/// The ranking task's view of the index, shared rather than copied: a
/// keystroke used to clone every path and vector in the library.
#[derive(Clone)]
struct SearchSnapshot {
    /// Every photo whose metadata/index probe has completed. This is the
    /// candidate set for a rule made solely from a negative query.
    paths: Arc<Vec<PathBuf>>,
    metadata_text: Arc<Vec<(PathBuf, String)>>,
    vectors: Arc<Vec<(PathBuf, Arc<Vec<f32>>)>>,
    positions: Arc<Vec<(PathBuf, (f64, f64))>>,
}

/// Only follow an upload of the watched folder being browsed. A drop of
/// loose files or an upload from a different folder is background work.
pub(super) struct FolderUpload {
    pub id: schist_cloud::Uuid,
    root: PathBuf,
    filter: Option<PathBuf>,
    selection: Vec<PathBuf>,
}

impl FolderUpload {
    pub(super) fn start(
        id: schist_cloud::Uuid,
        paths: &[PathBuf],
        library: &Library,
    ) -> Option<Self> {
        let [root] = paths else { return None };
        if !library.browsing_library()
            || !library.folders.contains(root)
            || library.folder_filter.as_ref().is_some_and(|f| f != root)
        {
            return None;
        }
        Some(Self {
            id,
            root: root.clone(),
            filter: library.folder_filter.clone(),
            selection: library.selected.clone(),
        })
    }

    pub(super) fn should_follow(
        &self,
        library: &Library,
        summary: &schist_cloud_transfer::UploadSummary,
    ) -> bool {
        summary.skipped.is_empty()
            && (summary.uploaded > 0 || summary.existing > 0)
            && library.browsing_library()
            && library.folders.contains(&self.root)
            && self.filter == library.folder_filter
            && self.selection == library.selected
    }
}

pub struct Library {
    pub(super) similar: super::library_similar::SimilarReview,
    /// The GPX geotagging session: loaded tracks, capture times and the map.
    pub(super) geotag: super::library_geotag::Geotag,
    /// Content hashes the duplicate finder computed, persisted in the index
    /// snapshot and trusted only while the file's length and mtime match.
    pub(super) digests: FxHashMap<PathBuf, schist_gallery::FileDigest>,

    pub(super) tethered: super::library_tethered::Tethered,
    /// Owns the most recent asynchronous sidecar refresh.
    pub(super) metadata_generation: u64,
    /// Distinguishes modal requests from earlier saves still finishing.
    pub(super) metadata_edit_generation: u64,
    metadata_text: FxHashMap<PathBuf, String>,
    metadata_ready: FxHashSet<PathBuf>,
    /// Camera, lens and XMP keywords per photo, from the metadata pass —
    /// what smart albums ask about beyond the culling decisions.
    details: FxHashMap<PathBuf, PhotoDetails>,
    /// The slideshow's options as last used, persisted.
    pub slideshow_settings: schist_gallery::slideshow::SlideshowSettings,
    /// The slideshow on show, if any. Session-only.
    pub(super) slideshow: Option<super::library_slideshow::Slideshow>,
    /// A slideshow that put the window in fullscreen has ended; the next
    /// frame takes it back out.
    pub(super) fullscreen_restore: bool,
    /// Whether the gallery view is showing instead of the editor.
    pub open: bool,
    /// The watched folder roots, persisted.
    pub folders: Vec<PathBuf>,
    /// Remember the cloud gallery only for the account it belongs to.
    cloud_home: Option<String>,
    /// Recently opened files, newest first, persisted.
    pub recents: Vec<PathBuf>,
    pub video_editor: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    pub video: Option<super::video::VideoViewer>,
    #[cfg(not(target_arch = "wasm32"))]
    pub video_retired: Arc<std::sync::Mutex<Vec<Arc<RenderImage>>>>,
    /// Scan result, grouped by directory.
    pub sections: Vec<Section>,
    layout_count: usize,
    pub(super) variant_names: FxHashMap<PathBuf, String>,
    /// Sidebar filter: show only sections under this root. `None` = all.
    pub folder_filter: Option<PathBuf>,
    /// The selected photos, in the order they were picked; the last is
    /// the lead — what arrows move and Enter opens.
    pub selected: Vec<PathBuf>,
    pub culling: BTreeMap<PathBuf, schist_gallery::culling::PhotoCulling>,
    pub culling_filter: schist_gallery::culling::CullFilter,
    pub(super) comparison: Option<super::library_culling::Comparison>,
    pub culling_error: Option<String>,
    /// Where a Shift-click range extends from.
    select_anchor: Option<PathBuf>,
    /// The buckets: named baskets photos are dragged into, acted on as
    /// a group (ZIP them, upscale them). Persisted.
    pub buckets: Vec<Bucket>,
    /// Bumped whenever any bucket's rule changes (or a bucket goes
    /// away, which shifts the indices an in-flight compute is keyed
    /// by), so stale smart-bucket results can be recognised.
    rule_rev: u64,
    /// The `(index_gen, rule_rev)` the smart buckets were last scored
    /// against, and whether a scoring pass is in flight. `None` = never
    /// scored this session.
    smart_synced: Option<(u64, u64, u64)>,
    smart_running: bool,
    /// Showing one bucket's contents instead of the folders.
    pub bucket_filter: Option<usize>,
    /// The gallery's own right-click menu: where, and on what.
    pub context: Option<(Point<Pixels>, GalleryContext)>,
    /// Thumbnail cell edge in pixels, the tray slider's value.
    pub thumb_px: f32,
    pub scanning: bool,
    rescan_pending: bool,
    /// A camera import in flight, so a second click does not start one.
    pub importing: bool,
    /// The destination captured by the Import button, including while a source
    /// picker or retry dialog is open. None means a local gallery import.
    pub(super) import_cloud: Option<CloudImportTarget>,
    #[cfg(target_os = "android")]
    pub(super) media_import_destination: Option<ImportDestination>,
    /// Thumbnail states, tagged with the mtime they were built from: a
    /// file that changed underneath — a photo still landing off a
    /// camera when its first decode ran, an edit — loads again.
    pub(super) thumbs: FxHashMap<PathBuf, (u64, Thumb)>,
    /// The frame each thumbnail was last visible on — what decides who
    /// goes when the map is over budget. Cells near the viewport
    /// re-stamp every frame, and eviction refuses anything stamped
    /// with the current frame, so what is on screen can never be taken
    /// no matter how far over budget a huge window gets.
    thumb_used: FxHashMap<PathBuf, u64>,
    thumb_frame: u64,
    queue: Vec<ThumbJob>,
    /// Whether a thumbnail loader task is live (only ever one at a time).
    ticker: bool,
    /// Originals being decoded. Avoid duplicate tabs and protect captures
    /// from moves or deletions until the open completes.
    pub(super) pending_backing: FxHashMap<PathBuf, GalleryTarget>,
    /// Original image path per open document that came from the gallery,
    /// so a save can refresh that image's thumbnail.
    pub(super) edit_backings: FxHashMap<schist_core::DocumentId, PathBuf>,
    /// The import dialog's navigable map: view, tiles, and the drawn
    /// boundary (kept here so it survives closing the dialog).
    pub map: library_geo::MapState,
    /// The photo map has its own camera, independent of import boundaries.
    pub world_map: library_geo::MapState,
    pub map_view: bool,
    pub map_photos: Vec<PathBuf>,
    /// Photos the content filter flagged as explicit, filled by the
    /// thumbnail loader. Only consulted while the preference is on.
    flagged: FxHashMap<PathBuf, bool>,
    /// The search index: one unit vector per embedded photo, filled by
    /// the thumbnail loader and the background indexer. Ranking is a
    /// dot product over the lot — thousands of photos is nothing.
    embeddings: FxHashMap<PathBuf, Arc<Vec<f32>>>,
    /// Where each probed photo was taken, from its EXIF, so a place
    /// named in the search can pull its photos in. `None` = probed and
    /// positionless, which is most photos off most cameras.
    pub(super) positions: FxHashMap<PathBuf, Option<(f64, f64)>>,
    /// Capture times as sortable text, and the city each positioned
    /// photo groups under — the other two readings of the same EXIF.
    taken: FxHashMap<PathBuf, String>,
    places: FxHashMap<PathBuf, Option<String>>,
    /// The faces the detector found per photo, filled by the loader;
    /// an empty list is a photo it looked at and found nobody in.
    faces: FxHashMap<PathBuf, Vec<DetectedFace>>,
    /// The people: every name given to a face. Persisted.
    pub people: Vec<PersonFile>,
    pub expanded_people: [bool; 2],
    hidden_photos: FxHashSet<PathBuf>,
    /// Detected faces waved away — not a face, or not worth naming —
    /// so they stop being offered. Persisted.
    pub ignored_faces: Vec<TaggedFace>,
    /// Faces the user said are not the person the recogniser (or an
    /// earlier tag) made them, so they are not put back. Persisted.
    pub denied_faces: Vec<DeniedFace>,
    /// Showing one person's photos (or the unnamed faces) instead of
    /// the folders.
    pub person_filter: Option<PersonFilter>,
    /// The photo on show instead of the grid, if any.
    pub viewer: Option<Viewer>,
    pub(super) versions: Option<super::versions::VersionBrowser>,
    /// Face avatars for the sidebar and the people panel, by face key;
    /// `None` while one is being cut, or after the cut failed.
    avatars: FxHashMap<String, Option<Arc<RenderImage>>>,
    /// Avatars waiting to be cut out of thumbnails.
    avatar_queue: Vec<(String, PathBuf, FaceRect)>,
    avatar_ticker: bool,
    /// The people the current query named, for the results header.
    pub search_people: Vec<String>,
    /// Every scanned entry by path — `entry_of` is asked per tagged
    /// photo per frame, and a walk of the sections for each was a
    /// visible stutter on a big library.
    by_path: FxHashMap<PathBuf, Entry>,
    /// Bumped by every save (people, buckets, denials), so the sidebar's
    /// people summary knows to recount.
    people_rev: u64,
    /// The sidebar's counts, computed once per change rather than once
    /// per frame, with the key they were computed for.
    people_summary: Option<(SummaryKey, PeopleSummary)>,
    /// Fingerprint of the current scan, used only to validate cached counts.
    people_scan: u64,
    /// Last launch's whole-library counts, shown until the index
    /// snapshot has been read back — otherwise the numbers creep up
    /// batch by batch as the caches are re-read, which reads as a leak.
    summary_seed: Option<(u64, PeopleSummary)>,
    /// What was last written to the summary file, so it is rewritten
    /// only when the numbers moved.
    summary_written: Option<PeopleSummary>,
    /// The index snapshot has been read back (or found missing): the
    /// idle indexer waits for this, so it never re-reads per-photo
    /// caches for what the snapshot is about to hand over in one go.
    index_restored: bool,
    /// The indexer has gone idle since the snapshot came back: every
    /// photo has been looked at, and the live counts are the truth.
    /// Until then the sidebar shows last launch's numbers — a snapshot
    /// written before the last photos were indexed (the app was quit
    /// mid-way) would otherwise leave the tally creeping up from a
    /// fraction as the caches are re-read.
    index_caught_up: bool,
    /// How the grid is grouped, persisted. Date by default: a camera
    /// roll is a diary before it is a directory tree.
    pub group_by: GroupBy,
    /// The map filter: when set, the grid shows only photos whose EXIF
    /// position falls inside it. Session-only — a fresh launch starts
    /// unfiltered — and loudly bannered while it is on.
    pub map_filter: Option<GeoBounds>,
    pub map_filter_name: Option<String>,
    /// The search box: its text, whether it is taking keystrokes, and
    /// the current query's ranked results (`None` = not searching).
    pub search: crate::ui::LineEdit,
    pub search_results: Option<Vec<(PathBuf, f32)>>,
    /// The place the current query named, when it named one — shown on
    /// the results header.
    pub search_place: Option<String>,
    /// The bucket the current results — or the query in flight — were
    /// ranked within: a search made while viewing a bucket is scoped
    /// to it. Compared against `bucket_filter` each frame, so the
    /// search follows when the viewed bucket changes.
    pub search_scoped: Option<usize>,
    /// Bumped per query so a slow embedding cannot land on a newer one.
    search_seq: u64,
    /// Answered queries, so the engine is only asked once per string.
    query_cache: FxHashMap<String, CachedQuery>,
    /// Bumped whenever the index gains entries; the snapshot below is
    /// rebuilt only when this moved.
    index_gen: u64,
    /// Whether this session already loaded the persisted index file,
    /// and the generation it last wrote — so the file is read once and
    /// written only when something new was learned.
    index_loaded: bool,
    /// Try automatic People model installation once per session, with manual retry.
    people_models_started: bool,
    index_saves: Arc<std::sync::Mutex<IndexSaves>>,
    /// When the loader last repainted for index-only work: those
    /// batches finish in milliseconds off warm caches, and notifying
    /// per batch rebuilt the grid hundreds of times per second.
    last_loader_notify: Option<std::time::Instant>,
    index_snapshot: Option<(u64, SearchSnapshot)>,
    /// The towers were pre-loaded this session (parsing and optimizing
    /// the text model is the slow part of a first search).
    engine_warmed: bool,
    /// The grid's scroll handle, plus the viewport and selected-cell
    /// rectangles recorded each paint — what keyboard navigation needs
    /// to keep the selection on screen in a wrap layout that has no
    /// notion of rows to ask about.
    pub grid: GridScroll,
    /// The photos a gpui drag is currently carrying. Kept so that a
    /// drag which wanders out of the window can be handed to the
    /// platform's own drag-and-drop, and dropped on a file manager.
    pub dragging: Option<Vec<PathBuf>>,
    /// A thumbnail failed for want of the HEIC support download; the
    /// gallery offers it once.
    heif_needed: Option<PathBuf>,
    heif_prompted: bool,
}

/// The loader, metadata refresh and gallery exit can request saves in
/// quick succession. Only one worker writes at a time. While it writes,
/// keep just the newest pending snapshot, so an older save cannot win.
#[derive(Default)]
struct IndexSaves {
    generation: u64,
    writing: bool,
    pending: Option<Vec<IndexRow>>,
}

impl IndexSaves {
    fn request(&mut self, generation: u64, rows: Vec<IndexRow>) -> Option<Vec<IndexRow>> {
        self.generation = generation;
        if rows.is_empty() {
            return None;
        }
        if self.writing {
            self.pending = Some(rows);
            None
        } else {
            self.writing = true;
            Some(rows)
        }
    }

    fn finish(&mut self, success: bool) -> Option<Vec<IndexRow>> {
        if let Some(next) = self.pending.take() {
            return Some(next);
        }
        self.writing = false;
        if !success {
            // Allow the next idle/exit event to retry this generation.
            self.generation = 0;
        }
        None
    }
}

pub use super::gallery_chrome::GroupBy;

impl Library {
    /// Load the persisted folder list and recents.
    pub fn load() -> Library {
        let file = LibraryFile::load();
        let people = file.people;
        // Last launch's counts, lined up with this launch's people by name.
        let summary_seed = PeopleSummaryFile::load().and_then(|saved| {
            Some((
                saved.scan?,
                PeopleSummary {
                    photo_counts: people
                        .iter()
                        .map(|p| {
                            saved
                                .photo_counts
                                .iter()
                                .find(|(name, _)| name.eq_ignore_ascii_case(&p.name))
                                .map(|(_, n)| *n)
                                .unwrap_or(0)
                        })
                        .collect(),
                    unnamed_faces: saved.unnamed_faces,
                },
            ))
        });
        // An iOS folder that is gone is gone for good (there are no
        // volumes to remount), and one saved by an older install under
        // an absolute path has moved with the container.
        #[cfg(target_os = "ios")]
        let folders: Vec<PathBuf> = {
            // Two saved names for one container both come back as the
            // current one; keep the first.
            let mut seen = Vec::new();
            for folder in file.folders.into_iter().filter(|f| f.is_dir()) {
                if !seen.contains(&folder) {
                    seen.push(folder);
                }
            }
            seen
        };
        #[cfg(not(target_os = "ios"))]
        let folders = file.folders;
        Library {
            similar: Default::default(),
            geotag: Default::default(),
            digests: FxHashMap::default(),

            tethered: Default::default(),
            open: false,
            folders,
            cloud_home: file.cloud_home,
            recents: file.recents,
            video_editor: file.video_editor,
            #[cfg(not(target_arch = "wasm32"))]
            video: None,
            #[cfg(not(target_arch = "wasm32"))]
            video_retired: Arc::default(),
            sections: Vec::new(),
            layout_count: 0,
            variant_names: FxHashMap::default(),
            folder_filter: None,
            selected: Vec::new(),
            culling: file.culling,
            culling_filter: Default::default(),
            comparison: None,
            culling_error: None,
            select_anchor: None,
            buckets: file
                .buckets
                .into_iter()
                .map(|b| match b {
                    BucketFile::Rich {
                        name,
                        photos,
                        query,
                        exclude_query,
                        area,
                        exclude_nsfw,
                        filter,
                    } => Bucket {
                        name,
                        photos,
                        query,
                        exclude_query,
                        area,
                        exclude_nsfw,
                        filter,
                        matches: Vec::new(),
                    },
                    BucketFile::Plain(name, photos) => Bucket {
                        name,
                        photos,
                        query: None,
                        exclude_query: None,
                        area: None,
                        exclude_nsfw: false,
                        filter: None,
                        matches: Vec::new(),
                    },
                })
                .collect(),
            rule_rev: 0,
            smart_synced: None,
            smart_running: false,
            bucket_filter: None,
            context: None,
            thumb_px: file.thumb_px.unwrap_or(144.0).clamp(80.0, 240.0),
            scanning: false,
            rescan_pending: false,
            importing: false,
            import_cloud: None,
            #[cfg(target_os = "android")]
            media_import_destination: None,
            thumbs: FxHashMap::default(),
            thumb_used: FxHashMap::default(),
            thumb_frame: 0,
            queue: Vec::new(),
            ticker: false,
            pending_backing: FxHashMap::default(),
            edit_backings: FxHashMap::default(),
            map: library_geo::MapState::default(),
            world_map: library_geo::MapState::world(),
            map_view: false,
            map_photos: Vec::new(),
            flagged: FxHashMap::default(),
            embeddings: FxHashMap::default(),
            positions: FxHashMap::default(),
            metadata_generation: 0,
            metadata_edit_generation: 0,
            metadata_text: FxHashMap::default(),
            metadata_ready: FxHashSet::default(),
            details: FxHashMap::default(),
            slideshow_settings: file.slideshow.unwrap_or_default().sanitized(),
            slideshow: None,
            fullscreen_restore: false,
            taken: FxHashMap::default(),
            places: FxHashMap::default(),
            faces: FxHashMap::default(),
            hidden_photos: Self::hidden_paths(&people),
            expanded_people: [false; 2],
            people,
            ignored_faces: file.ignored_faces,
            denied_faces: file.denied_faces,
            person_filter: None,
            viewer: None,
            versions: None,
            avatars: FxHashMap::default(),
            avatar_queue: Vec::new(),
            avatar_ticker: false,
            search_people: Vec::new(),
            by_path: FxHashMap::default(),
            people_rev: 0,
            people_summary: None,
            people_scan: 0,
            summary_seed,
            summary_written: None,
            index_restored: false,
            index_caught_up: false,
            group_by: file
                .group_by
                .as_deref()
                .and_then(GroupBy::from_key)
                .unwrap_or(GroupBy::Date),
            map_filter: None,
            map_filter_name: None,
            search: Default::default(),
            search_results: None,
            search_place: None,
            search_scoped: None,
            search_seq: 0,
            query_cache: FxHashMap::default(),
            index_gen: 0,
            index_loaded: false,
            people_models_started: false,
            index_saves: Default::default(),
            last_loader_notify: None,
            index_snapshot: None,
            engine_warmed: false,
            grid: GridScroll::default(),
            dragging: None,
            heif_needed: None,
            heif_prompted: false,
        }
    }

    pub(super) fn save(&mut self) {
        self.hidden_photos = Self::hidden_paths(&self.people);
        // Whatever was saved, the sidebar's counts may have moved.
        self.people_rev += 1;
        // Unit tests build libraries from thin air; writing them over
        // the developer's own library.json would be a surprise.
        if cfg!(test) {
            return;
        }
        if let Err(err) = self.save_checked() {
            log::warn!("gallery: library.json not saved: {err:#}");
        }
    }

    pub(super) fn save_checked(&self) -> anyhow::Result<()> {
        let file = LibraryFile {
            culling: self.culling.clone(),
            folders: self.folders.clone(),
            cloud_home: self.cloud_home.clone(),
            recents: self.recents.clone(),
            video_editor: self.video_editor.clone(),
            thumb_px: Some(self.thumb_px),
            group_by: Some(self.group_by.key().to_string()),
            buckets: self
                .buckets
                .iter()
                .map(|b| BucketFile::Rich {
                    name: b.name.clone(),
                    photos: b.photos.clone(),
                    query: b.query.clone(),
                    exclude_query: b.exclude_query.clone(),
                    area: b.area.clone(),
                    exclude_nsfw: b.exclude_nsfw,
                    filter: b.filter.clone(),
                })
                .collect(),
            people: self.people.clone(),
            ignored_faces: self.ignored_faces.clone(),
            denied_faces: self.denied_faces.clone(),
            slideshow: Some(self.slideshow_settings.clone()),
        };
        if cfg!(test) {
            return Ok(());
        }
        file.save()
    }

    /// The decoded thumbnail for `entry`, if one is in memory. A pure
    /// read: the whole grid builds an element per photo every frame
    /// while only a screenful is on screen, so building must not queue
    /// work or count as use — `note_visible`, called from each cell's
    /// paint-time probe, is what does both.
    pub fn thumb(&self, entry: &Entry) -> Option<Arc<RenderImage>> {
        match self.thumbs.get(&entry.path) {
            Some((mtime, Thumb::Ready(img))) if *mtime == entry.mtime => Some(img.clone()),
            _ => None,
        }
    }

    /// A cell reported itself inside (or near) the viewport: stamp its
    /// thumbnail as in use — what the eviction pass keeps — and queue
    /// a decode when none is ready or in flight. Returns whether new
    /// work was queued, so the caller knows to kick the loader.
    pub(super) fn note_visible(&mut self, entry: &Entry) -> bool {
        self.thumb_used.insert(entry.path.clone(), self.thumb_frame);
        match self.thumbs.get(&entry.path) {
            // Ready, in flight, or given up — leave it be. A different
            // mtime falls through and queues a fresh decode.
            Some((mtime, _)) if *mtime == entry.mtime => return false,
            _ => {}
        }
        self.thumbs
            .insert(entry.path.clone(), (entry.mtime, Thumb::Pending));
        self.queue.push(ThumbJob {
            key: entry.path.clone(),
            source: thumb_source(&entry.path, entry.edited),
            mtime: entry.mtime,
            for_index: false,
        });
        true
    }

    /// Keep at most `keep` decoded thumbnails, dropping the least
    /// recently shown back to the disk cache they reload from. Pending
    /// and failed states stay — they hold no pixels, and a Failed that
    /// went away would retry forever.
    fn evict_thumbs(&mut self, keep: usize) {
        let ready = |t: &(u64, Thumb)| matches!(t.1, Thumb::Ready(_));
        let over = self
            .thumbs
            .values()
            .filter(|t| ready(t))
            .count()
            .saturating_sub(keep);
        if over == 0 {
            return;
        }
        // Anything stamped with the current frame is on (or near) the
        // screen right now and is never a candidate, even if that
        // leaves the map over budget — a giant window at the smallest
        // thumb size beats the budget, never the other way round.
        let mut by_age: Vec<(u64, PathBuf)> = self
            .thumbs
            .iter()
            .filter(|(_, t)| ready(t))
            .filter_map(|(p, _)| {
                let stamp = self.thumb_used.get(p).copied().unwrap_or(0);
                (stamp < self.thumb_frame).then(|| (stamp, p.clone()))
            })
            .collect();
        by_age.sort_unstable();
        for (_, path) in by_age.into_iter().take(over) {
            self.thumbs.remove(&path);
            self.thumb_used.remove(&path);
        }
    }

    /// A new gallery frame is rendering: visibility stamps from here
    /// on are "current", the one age eviction refuses to touch.
    pub(super) fn begin_thumb_frame(&mut self) {
        self.thumb_frame += 1;
    }

    /// The gallery left the screen: give back what only it was using.
    /// The scorer and the two search towers are hundreds of resident
    /// megabytes; they reload lazily, and a fully indexed library
    /// never asks for them again until a new photo or a new search.
    /// Thumbnails shrink to a parked handful — the PNGs are on disk,
    /// so reopening costs a moment of decode, not a rebuild.
    pub(super) fn shed_memory(&mut self) {
        for id in ["nsfw", "embed-image", "embed-text", "face", "face-embed"] {
            schist_neural::release(id);
        }
        self.engine_warmed = false;
        // The viewer's decode is the biggest single picture in memory,
        // and a photo on show in a gallery that has closed is nobody's.
        self.viewer = None;
        self.comparison = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.video = None;
        }
        self.evict_thumbs(THUMB_KEEP_PARKED);
        // Leaving the gallery is also a fine moment to persist what
        // indexing learned, in case the loader never went idle.
        self.save_index_snapshot();
    }

    /// Feed the loader the next photos missing index work — a search
    /// embedding (when the model to make one is here) or an EXIF
    /// position probe. Returns whether anything queued.
    fn refill_index_queue(&mut self) -> bool {
        // Not before the snapshot is back: it hands over in one read
        // what this would re-derive photo by photo from the caches.
        if !self.index_restored {
            return false;
        }
        let embeds = schist_neural::installed("embed-image");
        let scores = nsfw_installed();
        let detector = schist_neural::installed("face");
        let recogniser = recogniser_ready();
        let jobs: Vec<ThumbJob> = self
            .sections
            .iter()
            .flat_map(|s| s.entries.iter())
            .filter(|e| schist_gallery::scan::layout_extension(&e.path).is_none())
            .filter(|e| {
                (embeds && !self.embeddings.contains_key(&e.path))
                    || !self.positions.contains_key(&e.path)
                    // A scorer installed after the position pass ran
                    // still has every photo to see.
                    || (scores && !self.flagged.contains_key(&e.path))
                    || (detector && !self.faces.contains_key(&e.path))
                    // Faces found before the recogniser arrived are
                    // still owed their vectors.
                    || (recogniser
                        && self
                            .faces
                            .get(&e.path)
                            .is_some_and(|f| f.iter().any(|x| !x.embedded())))
            })
            .take(THUMB_BATCH)
            .map(|e| ThumbJob {
                key: e.path.clone(),
                source: thumb_source(&e.path, e.edited),
                mtime: e.mtime,
                for_index: true,
            })
            .collect();
        self.queue.extend(jobs);
        !self.queue.is_empty()
    }

    /// The gallery as the AI panel's MCP tools describe it: what the
    /// sidebar and tray show, as JSON.
    // Only the AI panel's MCP tools ask; they are compiled out with it.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn state_json(&self) -> serde_json::Value {
        use serde_json::json;
        let (indexed, total) = self.index_progress();
        json!({
            "folders": self.folders.iter().map(|f| f.display().to_string()).collect::<Vec<_>>(),
            "photos": self.photo_count(),
            "group_by": self.group_by.key(),
            "groups": self.grouped().iter().map(|(title, subtitle, entries)| json!({
                "title": title, "detail": subtitle, "photos": entries.len(),
            })).collect::<Vec<_>>(),
            "selected": self.selected.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "buckets": self.buckets.iter().enumerate().map(|(i, b)| json!({
                "index": i, "name": b.name, "photos": b.contents(|p| self.is_flagged(p)).len(),
                "exclude_nsfw": b.exclude_nsfw,
                "rule": b.is_smart().then(|| b.rule_label()),
                "smart_album_rules": b.filter.as_ref(),
                "viewing": self.bucket_filter == Some(i),
            })).collect::<Vec<_>>(),
            "search": (!self.search.text.is_empty()).then_some(&self.search.text),
            "search_results": self.search_results.as_ref().map(|r| r.len()),
            "search_bucket": self
                .search_scoped
                .and_then(|i| self.buckets.get(i))
                .map(|b| b.name.clone()),
            "map_filter": self.map_filter_label(),
            "index": {"embedded": indexed, "total": total,
                      "search_models_installed": schist_neural::embed::ready()},
            "people": self.people_json(),
            "viewing": self.viewer.as_ref().map(|v| v.path.display().to_string()),
        })
    }

    /// The People album as JSON: each name with its counts, the
    /// unnamed tally, which models are here, and what is on show.
    // Only the AI panel's MCP tools ask; they are compiled out with it.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn people_json(&self) -> serde_json::Value {
        use serde_json::json;
        let (looked, total) = self.faces_progress();
        json!({
            "people": self.people.iter().enumerate().map(|(i, p)| json!({
                "index": i, "name": p.name, "photos": p.photos().len(), "faces": p.faces.len(),
                "auto_faces": p.faces.iter().filter(|f| f.auto).count(),
                "viewing": self.person_filter == Some(PersonFilter::Person(i)),
            })).collect::<Vec<_>>(),
            "unnamed_faces": self.unnamed_face_count(),
            "viewing_unnamed": self.person_filter == Some(PersonFilter::Unnamed),
            "detector_installed": schist_neural::installed("face"),
            "recogniser_installed": schist_neural::installed("face-embed"),
            "photos_looked_at": looked, "photos_total": total,
        })
    }

    /// Photos as JSON rows: path, when taken, where, whether edited,
    /// and the content filter's verdict — `null` while unscored.
    // Only the AI panel's MCP tools ask; they are compiled out with it.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn entry_json(&self, entry: &Entry) -> serde_json::Value {
        serde_json::json!({
            "path": entry.path.display().to_string(),
            "original": schist_gallery::capture_original(&entry.path).display().to_string(),
            "variant_name": self.variant_names.get(&entry.path),
            "taken": self.taken_of(entry),
            "place": self.places.get(&entry.path).cloned().flatten(),
            "edited": entry.edited,
            "selected": self.is_selected(&entry.path),
            "flagged": self.flagged.get(&entry.path).copied(),
            "people": self.names_in(&entry.path),
            "unnamed_faces": self.faces_in(&entry.path).iter().filter(|f| f.person.is_none()).count(),
        })
    }

    /// The content filter's verdict on a photo, as a word: `flagged`,
    /// `clean`, or `unscored` (not looked at yet, or no model to look
    /// with).
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn verdict(&self, path: &Path) -> &'static str {
        match self.flagged.get(path) {
            Some(true) => "flagged",
            Some(false) => "clean",
            None => "unscored",
        }
    }

    /// Every photo the grid could show (folder and map filters
    /// applied, the content filter *not* applied) with the given
    /// verdict, in display order.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn entries_by_verdict(&self, verdict: &str) -> Vec<Entry> {
        self.grouped()
            .into_iter()
            .flat_map(|(_, _, entries)| entries)
            .filter(|e| self.verdict(&e.path) == verdict)
            .collect()
    }

    /// The content filter's state, for the AI panel's tools and the
    /// gallery's own reporting: model, switch, and how many photos
    /// have been scored each way.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn content_filter_json(&self, enabled: bool) -> serde_json::Value {
        let all: Vec<&Entry> = self
            .sections
            .iter()
            .flat_map(|s| s.entries.iter())
            .collect();
        let count = |v: &str| all.iter().filter(|e| self.verdict(&e.path) == v).count();
        serde_json::json!({
            "enabled": enabled,
            "model_installed": nsfw_installed(),
            "photos": all.len(),
            "flagged": count("flagged"),
            "clean": count("clean"),
            "unscored": count("unscored"),
            "hidden_now": if enabled { self.flagged_count() } else { 0 },
        })
    }

    /// The photos of one group (by title), one bucket (by name), or
    /// the whole grid, in display order.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn list_entries(&self, group: Option<&str>, bucket: Option<&str>) -> Vec<Entry> {
        if let Some(name) = bucket {
            let Some(bucket) = self
                .buckets
                .iter()
                .find(|b| b.name.eq_ignore_ascii_case(name))
            else {
                return Vec::new();
            };
            let all: Vec<&Entry> = self
                .sections
                .iter()
                .flat_map(|s| s.entries.iter())
                .collect();
            return bucket
                .contents(|p| self.is_flagged(p))
                .iter()
                .filter_map(|p| all.iter().find(|e| &e.path == p).map(|e| (*e).clone()))
                .collect();
        }
        self.grouped()
            .into_iter()
            .filter(|(title, _, _)| group.is_none_or(|g| title.eq_ignore_ascii_case(g)))
            .flat_map(|(_, _, entries)| entries)
            .collect()
    }

    /// The cached thumbnail PNG for a photo, if one has been rendered.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn thumb_png(&self, path: &Path) -> Option<Vec<u8>> {
        let entry = self
            .sections
            .iter()
            .flat_map(|s| s.entries.iter())
            .find(|e| e.path == path)?;
        let cache = thumb_cache_path(&thumb_source(&entry.path, entry.edited), entry.mtime)?;
        std::fs::read(cache).ok()
    }

    fn indexable_count(&self) -> usize {
        self.sections
            .iter()
            .map(|s| s.entries.len())
            .sum::<usize>()
            .saturating_sub(self.layout_count)
    }

    /// How much of the gallery the search index covers: (embedded, all).
    pub fn index_progress(&self) -> (usize, usize) {
        let total = self.indexable_count();
        (self.embeddings.len().min(total), total)
    }

    /// Everything the index knows, one row per photo that has any of
    /// it — what the snapshot file persists between runs.
    fn collect_index_rows(&self) -> Vec<IndexRow> {
        self.sections
            .iter()
            .flat_map(|s| s.entries.iter())
            .filter_map(|e| {
                let row = IndexRow {
                    path: e.path.clone(),
                    mtime: e.mtime,
                    embed: self.embeddings.get(&e.path).cloned(),
                    gps: self.positions.get(&e.path).copied(),
                    taken: self.taken.get(&e.path).cloned(),
                    place: self.places.get(&e.path).cloned(),
                    flagged: self.flagged.get(&e.path).copied(),
                    faces: self.faces.get(&e.path).cloned(),
                    digest: self.digests.get(&e.path).copied(),
                };
                (!row.is_empty()).then_some(row)
            })
            .collect()
    }

    /// Take a loaded snapshot into the live index. Rows only count for
    /// photos the scan still knows with the same mtime — an edited
    /// photo re-indexes — and never overwrite what this session
    /// already learned.
    fn apply_index_rows(&mut self, mut rows: Vec<IndexRow>) {
        {
            let current: FxHashMap<&Path, u64> = self
                .sections
                .iter()
                .flat_map(|s| s.entries.iter())
                .map(|e| (e.path.as_path(), e.mtime))
                .collect();
            rows.retain(|r| current.get(r.path.as_path()) == Some(&r.mtime));
        }
        if rows.is_empty() {
            return;
        }
        log::info!("gallery: index snapshot restored {} photos", rows.len());
        for row in rows {
            if let Some(embed) = row.embed {
                self.embeddings.entry(row.path.clone()).or_insert(embed);
            }
            if let Some(gps) = row.gps {
                self.positions.entry(row.path.clone()).or_insert(gps);
            }
            if let Some(taken) = row.taken {
                self.taken.entry(row.path.clone()).or_insert(taken);
            }
            if let Some(place) = row.place {
                self.places.entry(row.path.clone()).or_insert(place);
            }
            if let Some(flagged) = row.flagged {
                self.flagged.entry(row.path.clone()).or_insert(flagged);
            }
            if let Some(digest) = row.digest {
                self.digests.entry(row.path.clone()).or_insert(digest);
            }
            if let Some(faces) = row.faces {
                self.faces.entry(row.path).or_insert(faces);
            }
        }
        self.index_gen += 1;
        // Restored detections may match people named since.
        self.auto_tag_and_save();
    }

    /// Keep the duplicate finder's fresh hashes in the index, so the next
    /// scan only reads files that changed.
    pub(super) fn record_digests(&mut self, fresh: Vec<(PathBuf, schist_gallery::FileDigest)>) {
        if fresh.is_empty() {
            return;
        }
        self.digests.extend(fresh);
        self.index_gen += 1;
        self.save_index_snapshot();
    }

    /// Write the index to its snapshot file (on a plain thread — pure
    /// file work, and some callers have no async context), if anything
    /// changed since the last write. ~2 KB per photo, one read at the
    /// next launch instead of thousands of per-photo cache probes.
    pub(super) fn save_index_snapshot(&mut self) {
        let saves = self.index_saves.clone();
        if self.index_gen == saves.lock().unwrap().generation {
            return;
        }
        let rows = self.collect_index_rows();
        let Some(mut rows) = saves.lock().unwrap().request(self.index_gen, rows) else {
            return;
        };
        std::thread::spawn(move || loop {
            let result = write_index_snapshot(&rows);
            if let Err(err) = &result {
                log::warn!("gallery: index snapshot not saved: {err:#}");
            }
            let Some(next) = saves.lock().unwrap().finish(result.is_ok()) else {
                break;
            };
            rows = next;
        });
    }

    /// Whether any queued decode is waiting for a loader task.
    pub fn wants_thumbs(&self) -> bool {
        !self.queue.is_empty() && !self.ticker
    }

    /// Whether a thumbnail decode gave up, so the cell can say so.
    pub fn thumb_failed(&self, path: &Path) -> bool {
        matches!(self.thumbs.get(path), Some((_, Thumb::Failed)))
    }

    /// What may leave in an archive: with the content filter on, the
    /// flagged photos stay behind whatever asked for them — a bucket,
    /// a selection, an agent. Returns what may go and how many stayed.
    pub(super) fn zip_candidates(&self, paths: Vec<PathBuf>, hide: bool) -> (Vec<PathBuf>, usize) {
        if !hide {
            return (paths, 0);
        }
        let before = paths.len();
        let kept: Vec<PathBuf> = paths.into_iter().filter(|p| !self.is_flagged(p)).collect();
        let held = before - kept.len();
        (kept, held)
    }

    /// Whether the content filter flagged a photo as explicit.
    pub fn is_flagged(&self, path: &Path) -> bool {
        self.flagged.get(path).copied().unwrap_or(false)
    }

    /// Flagged photos among the visible sections — what the filter is
    /// currently keeping out of the grid.
    pub fn flagged_count(&self) -> usize {
        self.visible_sections()
            .flat_map(|s| s.entries.iter())
            .filter(|e| self.passes_map(&e.path) && self.is_flagged(&e.path))
            .count()
    }

    /// Forget failed thumbnails so they load again — what the HEIC
    /// support download makes worth retrying.
    pub fn retry_failed_thumbs(&mut self) {
        self.thumbs.retain(|_, (_, t)| !matches!(t, Thumb::Failed));
    }

    /// Sections after the sidebar filter.
    pub fn visible_sections(&self) -> impl Iterator<Item = &Section> {
        let filter = self.folder_filter.clone();
        self.sections
            .iter()
            .filter(move |s| match &filter {
                Some(root) => s.dir.starts_with(root),
                None => true,
            })
            .filter(|s| !s.entries.is_empty())
    }

    pub fn photo_count(&self) -> usize {
        self.visible_sections()
            .flat_map(|s| s.entries.iter())
            .filter(|e| self.passes_map(&e.path))
            .count()
    }

    /// Never navigate over a document, an album or work in progress.
    pub(super) fn browsing_library(&self) -> bool {
        self.open
            && self.bucket_filter.is_none()
            && self.person_filter.is_none()
            && self.viewer.is_none()
            && self.video.is_none()
            && self.comparison.is_none()
            && self.slideshow.is_none()
            && !self.tethered.open
            && !self.similar.open
            && !self.importing
            && !self.map_view
            && self.map_filter.is_none()
            && self.culling_filter == Default::default()
            && !self.search.active
            && self.search.text.is_empty()
    }

    fn defaults_to_cloud(&self, account: Option<&str>) -> bool {
        self.browsing_library()
            && self.folder_filter.is_none()
            && (self.folders.is_empty()
                || (self.selected.is_empty()
                    && account.is_some()
                    && self.cloud_home.as_deref() == account))
    }

    /// Whether the gallery's spatial and culling filters let a photo through.
    pub fn passes_map(&self, path: &Path) -> bool {
        !self.hidden_photos.contains(path) && self.passes_location_and_culling(path)
    }

    fn passes_location_and_culling(&self, path: &Path) -> bool {
        if !self.culling_filter.matches(self.culling_of(path)) {
            return false;
        }
        let Some(bounds) = self.map_filter else {
            return true;
        };
        matches!(
            self.positions.get(path),
            Some(Some((lat, lon))) if bounds.contains(*lat, *lon)
        )
    }

    pub(super) fn culling_changed(&mut self) {
        self.people_rev += 1;
    }

    /// What the active map filter is called, for the banner.
    pub fn map_filter_label(&self) -> Option<String> {
        self.map_filter.as_ref()?;
        Some(
            self.map_filter_name
                .clone()
                .unwrap_or_else(|| t("library.map_filter.drawn_area").to_string()),
        )
    }

    /// A photo's capture time as sortable text: EXIF when probed, the
    /// file's own clock until then.
    pub(super) fn taken_of(&self, entry: &Entry) -> String {
        let capture = schist_gallery::variants::capture(&entry.path);
        self.taken
            .get(&capture)
            .or_else(|| self.taken.get(&entry.path))
            .cloned()
            .unwrap_or_else(|| {
                taken_from_unix(
                    self.by_path
                        .get(&capture)
                        .map(|e| e.mtime)
                        .unwrap_or(entry.mtime),
                )
            })
    }

    /// The city a photo groups under, when it has a position.
    pub(super) fn place_of(&self, path: &Path) -> Option<String> {
        let capture = schist_gallery::variants::capture(path);
        self.places
            .get(path)
            .or_else(|| self.places.get(&capture))
            .cloned()
            .flatten()
    }

    /// The visible photos grouped the way `group_by` asks:
    /// (title, subtitle, entries) per group.
    pub fn grouped(&self) -> Vec<(String, String, Vec<Entry>)> {
        // A person on show replaces the grouping too: their photos in
        // the order the faces were named.
        // Inside the bucket or folder on show, when there is one: the
        // People rows narrow what is already there, and say so.
        if let Some(filter) = self.person_filter {
            let scope = self.scope_label();
            return match filter {
                PersonFilter::Person(i) => match self.people.get(i) {
                    Some(person) => vec![(
                        match &scope {
                            Some(scope) => {
                                tf!(
                                    "library.group.person_in",
                                    name = Self::person_label(person),
                                    scope = scope
                                )
                            }
                            None => tf!("library.group.person", name = Self::person_label(person)),
                        },
                        String::new(),
                        self.person_photos(i),
                    )],
                    None => Vec::new(),
                },
                PersonFilter::Unnamed => vec![(
                    match &scope {
                        Some(scope) => tf!("library.group.unnamed_in", scope = scope),
                        None => t("library.group.unnamed").to_string(),
                    },
                    String::new(),
                    self.unnamed_photos(),
                )],
            };
        }
        // A bucket on show replaces the grouping: the hand-picked
        // photos in the order they were dropped in, then whatever its
        // rule matched, best first.
        if let Some(bucket) = self.bucket_filter.and_then(|i| self.buckets.get(i)) {
            let entries: Vec<Entry> = bucket
                .contents(|p| self.is_flagged(p))
                .iter()
                .filter_map(|path| {
                    self.sections
                        .iter()
                        .flat_map(|s| s.entries.iter())
                        .find(|e| &e.path == path)
                        .cloned()
                })
                .filter(|e| self.passes_map(&e.path))
                .collect();
            return vec![(
                tf!("library.group.bucket", name = bucket.name),
                bucket.rule_label(),
                entries,
            )];
        }
        match self.group_by {
            GroupBy::Folder => self
                .visible_sections()
                .map(|s| {
                    let title = s
                        .dir
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| s.dir.display().to_string());
                    let entries = s
                        .entries
                        .iter()
                        .filter(|e| self.passes_map(&e.path))
                        .cloned()
                        .collect();
                    (title, crate::ui::shown_path(&s.dir), entries)
                })
                .collect(),
            GroupBy::Date => {
                // Month buckets keyed "YYYY-MM", newest first, photos
                // newest first inside each.
                let mut buckets: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
                for entry in self
                    .visible_sections()
                    .flat_map(|s| s.entries.iter())
                    .filter(|e| self.passes_map(&e.path))
                {
                    let taken = self.taken_of(entry);
                    let key = taken.get(..7).unwrap_or("0000-00").to_string();
                    buckets.entry(key).or_default().push(entry.clone());
                }
                buckets
                    .into_iter()
                    .rev()
                    .map(|(key, mut entries)| {
                        entries.sort_by_key(|e| std::cmp::Reverse(self.taken_of(e)));
                        let title = super::gallery_chrome::month_title(&key);
                        (title, String::new(), entries)
                    })
                    .collect()
            }
            GroupBy::Place => {
                // City buckets, biggest first; the unprobed and the
                // positionless gather at the end.
                let mut buckets: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
                for entry in self
                    .visible_sections()
                    .flat_map(|s| s.entries.iter())
                    .filter(|e| self.passes_map(&e.path))
                {
                    let key = match self.places.get(&entry.path) {
                        Some(Some(city)) => city.clone(),
                        Some(None) => t("library.group.no_location").to_string(),
                        None => t("library.group.not_indexed").to_string(),
                    };
                    buckets.entry(key).or_default().push(entry.clone());
                }
                let mut groups: Vec<(String, String, Vec<Entry>)> = buckets
                    .into_iter()
                    .map(|(city, mut entries)| {
                        entries.sort_by_key(|e| std::cmp::Reverse(self.taken_of(e)));
                        (city, String::new(), entries)
                    })
                    .collect();
                groups.sort_by(|a, b| {
                    let tail = |title: &str| {
                        title == t("library.group.no_location")
                            || title == t("library.group.not_indexed")
                    };
                    (tail(&a.0), std::cmp::Reverse(a.2.len()))
                        .cmp(&(tail(&b.0), std::cmp::Reverse(b.2.len())))
                });
                groups
            }
        }
    }

    /// A fresh bucket; an empty name falls back to "Bucket N".
    pub fn add_bucket(&mut self, name: String) -> usize {
        let name = match name.trim() {
            "" => tf!("library.bucket.default_name", n = self.buckets.len() + 1),
            typed => typed.to_string(),
        };
        self.buckets.push(Bucket {
            name,
            photos: Vec::new(),
            query: None,
            exclude_query: None,
            area: None,
            exclude_nsfw: false,
            filter: None,
            matches: Vec::new(),
        });
        self.save();
        self.buckets.len() - 1
    }

    /// Set (or clear) a bucket's smart-album rules. The matches are
    /// recomputed on the next pass.
    pub fn set_bucket_filter(&mut self, index: usize, filter: Option<smart::RuleGroup>) {
        let Some(bucket) = self.buckets.get_mut(index) else {
            return;
        };
        if bucket.filter != filter {
            bucket.filter = filter;
            bucket.matches.clear();
            self.rule_rev += 1;
        }
        self.save();
    }

    /// Rename a bucket and set (or clear) its smart rule. An empty
    /// name keeps the one it has.
    pub fn configure_bucket(
        &mut self,
        index: usize,
        name: String,
        query: Option<String>,
        exclude_query: Option<String>,
        area: Option<(GeoBounds, String)>,
        exclude_nsfw: bool,
    ) {
        let Some(bucket) = self.buckets.get_mut(index) else {
            return;
        };
        if bucket.exclude_nsfw != exclude_nsfw {
            bucket.exclude_nsfw = exclude_nsfw;
            self.index_gen += 1;
            self.selected.clear();
            self.select_anchor = None;
        }
        if !name.trim().is_empty() {
            bucket.name = name.trim().to_string();
        }
        if bucket.query != query || bucket.exclude_query != exclude_query || bucket.area != area {
            bucket.query = query;
            bucket.exclude_query = exclude_query;
            bucket.area = area;
            bucket.matches.clear();
            self.rule_rev += 1;
        }
        self.save();
    }

    /// Drop photos into a bucket, keeping each once.
    pub fn add_to_bucket(&mut self, index: usize, paths: &[PathBuf]) {
        let Some(bucket) = self.buckets.get_mut(index) else {
            return;
        };
        for path in paths {
            if !bucket.photos.contains(path) {
                bucket.photos.push(path.clone());
            }
        }
        self.save();
    }

    pub fn remove_from_bucket(&mut self, index: usize, path: &Path) {
        if let Some(bucket) = self.buckets.get_mut(index) {
            bucket.photos.retain(|p| p != path);
            self.save();
        }
    }

    pub fn clear_bucket(&mut self, index: usize) {
        if let Some(bucket) = self.buckets.get_mut(index) {
            bucket.photos.clear();
            self.save();
        }
    }

    pub fn delete_bucket(&mut self, index: usize) {
        if index < self.buckets.len() {
            self.buckets.remove(index);
            // Later buckets just shifted down a slot; an in-flight
            // smart-bucket pass is keyed by the old indices.
            self.rule_rev += 1;
            if self.bucket_filter == Some(index) {
                self.bucket_filter = None;
            } else if let Some(f) = self.bucket_filter {
                if f > index {
                    self.bucket_filter = Some(f - 1);
                }
            }
            self.save();
        }
    }

    /// What a search is confined to: the viewed bucket's contents
    /// (hand-picked photos and the rule's matches), so the bucket
    /// filters first and the query ranks what is left. `None` while
    /// no bucket is on show — the whole index.
    pub fn search_scope(&self) -> Option<FxHashSet<PathBuf>> {
        self.bucket_filter
            .and_then(|i| self.buckets.get(i))
            .map(|b| b.contents(|p| self.is_flagged(p)).into_iter().collect())
    }

    /// The index as the ranking task sees it, rebuilt only when the
    /// index actually changed.
    fn search_snapshot(&mut self) -> SearchSnapshot {
        if let Some((gen, snapshot)) = &self.index_snapshot {
            if *gen == self.index_gen {
                return snapshot.clone();
            }
        }
        let paths: FxHashSet<PathBuf> = self
            .metadata_ready
            .iter()
            .chain(self.positions.keys())
            .chain(self.embeddings.keys())
            .cloned()
            .collect();
        let snapshot = SearchSnapshot {
            paths: Arc::new(paths.into_iter().collect()),
            metadata_text: Arc::new(
                // The filename is available even before the photo's
                // metadata and model probes run.
                self.by_path
                    .keys()
                    .map(|path| {
                        let mut text = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_lowercase();
                        for source in [&self.metadata_text, &self.variant_names] {
                            if let Some(value) = source.get(path) {
                                text.push('\n');
                                text.push_str(&value.to_lowercase());
                            }
                        }
                        (path.clone(), text)
                    })
                    .collect(),
            ),
            vectors: Arc::new(
                self.embeddings
                    .iter()
                    .map(|(p, v)| (p.clone(), v.clone()))
                    .collect(),
            ),
            positions: Arc::new(
                self.positions
                    .iter()
                    .filter_map(|(p, pos)| pos.map(|pos| (p.clone(), pos)))
                    .collect(),
            ),
        };
        self.index_snapshot = Some((self.index_gen, snapshot.clone()));
        snapshot
    }

    pub(super) fn apply_metadata_rows(&mut self, rows: Vec<(PathBuf, PhotoMeta, String)>) {
        self.metadata_text.clear();
        self.metadata_ready.clear();
        for (path, meta, text) in rows {
            if !self.by_path.contains_key(&path) {
                continue;
            }
            self.metadata_ready.insert(path.clone());
            self.details.insert(path.clone(), PhotoDetails::of(&meta));
            self.positions.insert(path.clone(), meta.gps);
            if let Some(taken) = meta.taken {
                self.taken.insert(path.clone(), taken);
            } else {
                self.taken.remove(&path);
            }
            self.places.insert(path.clone(), meta.place);
            if !text.trim().is_empty() {
                self.metadata_text.insert(path, text);
            }
        }
        self.index_gen += 1;
    }

    /// A thumbnail started before an XMP save must not overwrite the newer
    /// metadata refresh, especially a deliberately cleared capture time.
    fn apply_loader_metadata(&mut self, path: &Path, meta: PhotoMeta) {
        if self.metadata_ready.contains(path) {
            return;
        }
        self.details
            .insert(path.to_path_buf(), PhotoDetails::of(&meta));
        self.positions.insert(path.to_path_buf(), meta.gps);
        if let Some(taken) = meta.taken {
            self.taken.insert(path.to_path_buf(), taken);
        }
        self.places.insert(path.to_path_buf(), meta.place);
    }

    /// What the smart-album rules are asked about every scanned photo,
    /// gathered from the in-memory index in one walk. Called only when a
    /// rule changed or the library moved, never per frame.
    pub(super) fn smart_facts(&self) -> Vec<smart::PhotoFacts> {
        let mut people: FxHashMap<&Path, Vec<String>> = FxHashMap::default();
        for person in &self.people {
            for face in &person.faces {
                let names = people.entry(face.photo.as_path()).or_default();
                if !names.contains(&person.name) {
                    names.push(person.name.clone());
                }
            }
        }
        self.sections
            .iter()
            .flat_map(|s| s.entries.iter())
            .map(|entry| {
                let capture = schist_gallery::variants::capture(&entry.path);
                let details = self
                    .details
                    .get(&entry.path)
                    .or_else(|| self.details.get(&capture));
                let position = self
                    .positions
                    .get(&entry.path)
                    .or_else(|| self.positions.get(&capture));
                let place = self
                    .places
                    .get(&entry.path)
                    .or_else(|| self.places.get(&capture));
                smart::PhotoFacts {
                    path: entry.path.clone(),
                    culling: self.culling_of(&entry.path),
                    keywords: details.map(|d| d.keywords.clone()).unwrap_or_default(),
                    taken: Some(self.taken_of(entry)),
                    camera: details.and_then(|d| d.camera.clone()),
                    lens: details.and_then(|d| d.lens.clone()),
                    has_location: matches!(position, Some(Some(_))),
                    place: place.cloned().flatten(),
                    people: people
                        .get(entry.path.as_path())
                        .cloned()
                        .unwrap_or_default(),
                    edited: entry.edited,
                    has_versions: false,
                }
            })
            .collect()
    }

    /// A filename word can resemble a place name. Only describe a
    /// location in the results if a returned photo actually matches it.
    fn matched_place(
        &self,
        place: Option<&library_geo::GeoMatch>,
        results: &[(PathBuf, f32)],
    ) -> Option<String> {
        let place = place?;
        results
            .iter()
            .any(|(path, _)| {
                self.positions
                    .get(path)
                    .copied()
                    .flatten()
                    .is_some_and(|(lat, lon)| library_geo::geo_affinity(place, lat, lon) > 0.)
            })
            .then(|| place.name.clone())
    }

    /// The lead of the selection — what arrows move and Enter opens.
    pub fn lead_selected(&self) -> Option<&PathBuf> {
        self.selected.last()
    }

    /// Whether a photo is in the selection.
    pub fn is_selected(&self, path: &Path) -> bool {
        self.selected.iter().any(|p| p == path)
    }

    /// The lead selection's entry, if it still exists in a section.
    pub fn selected_entry(&self) -> Option<&Entry> {
        self.entry_of(self.lead_selected()?)
    }

    fn retain_selection(&mut self, visible: &FxHashSet<PathBuf>) {
        self.selected.retain(|p| visible.contains(p));
        if self
            .select_anchor
            .as_ref()
            .is_some_and(|p| !visible.contains(p))
        {
            self.select_anchor = self.lead_selected().cloned();
        }
    }

    /// A plain click: this photo alone, and the range anchor moves.
    pub fn select_single(&mut self, path: PathBuf) {
        self.select_anchor = Some(path.clone());
        self.selected = vec![path];
    }

    /// ⌘-click: in or out of the selection, keeping the rest.
    pub fn toggle_selected(&mut self, path: PathBuf) {
        if let Some(at) = self.selected.iter().position(|p| p == &path) {
            self.selected.remove(at);
        } else {
            self.select_anchor.get_or_insert_with(|| path.clone());
            self.selected.push(path);
        }
    }
}

/// How far above the towers' cosines a named person's photos sit: a
/// name is not a hint but an answer.
pub(super) const PERSON_BOOST: f32 = 1.0;

impl SearchSnapshot {
    /// Keep the live field, Spotlight and synchronous gallery search in
    /// the same order, including ties between equally good filename hits.
    fn rank(
        &self,
        query: &str,
        answer: &CachedQuery,
        people_hits: &[(String, Vec<PathBuf>)],
        scope: Option<&FxHashSet<PathBuf>>,
    ) -> Vec<(PathBuf, f32)> {
        let scores = self.scores(query, answer, people_hits, scope);
        Self::ordered(scores)
            .into_iter()
            .take(SEARCH_KEPT)
            .map(|(path, score)| (path.clone(), score))
            .collect()
    }

    fn ordered(scores: FxHashMap<&PathBuf, f32>) -> Vec<(&PathBuf, f32)> {
        let mut ordered: Vec<_> = scores.into_iter().collect();
        ordered.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        ordered
    }

    // A bucket keeps all matches. An unevaluable negative query is
    // different from one that was evaluated and excluded nothing.
    fn bucket_scores(&self, query: &str, answer: &CachedQuery) -> Option<FxHashMap<&PathBuf, f32>> {
        let scores = self.scores(query, answer, &[], None);
        (answer.text.is_some() || answer.place.is_some() || !scores.is_empty()).then_some(scores)
    }

    /// Search, inclusion and exclusion use the same score thresholds and
    /// normalized text. Combining scores by path avoids scanning the whole
    /// result list again for every filename, caption or variant hit.
    fn scores<'a>(
        &'a self,
        query: &str,
        answer: &CachedQuery,
        people_hits: &'a [(String, Vec<PathBuf>)],
        scope: Option<&FxHashSet<PathBuf>>,
    ) -> FxHashMap<&'a PathBuf, f32> {
        // Scores keyed by borrowed path; only what survives
        // the cut gets cloned. The scope applies before the
        // cut, so a bucket's matches are never crowded out
        // of the kept two hundred by the rest of the library.
        let in_scope = |path: &PathBuf| scope.is_none_or(|s| s.contains(path));
        let mut scored: FxHashMap<&PathBuf, f32> = FxHashMap::default();
        for (_, paths) in people_hits {
            for path in paths {
                if in_scope(path) {
                    *scored.entry(path).or_insert(0.0) += PERSON_BOOST;
                }
            }
        }
        if let Some(text) = &answer.text {
            for (path, v) in self.vectors.iter() {
                if !in_scope(path) {
                    continue;
                }
                let s = v.iter().zip(text.iter()).map(|(a, b)| a * b).sum::<f32>();
                *scored.entry(path).or_insert(0.0) += s;
            }
        }
        if let Some(place) = &answer.place {
            for (path, (lat, lon)) in self.positions.iter() {
                if !in_scope(path) {
                    continue;
                }
                let affinity = library_geo::geo_affinity(place, *lat, *lon);
                if affinity > 0.0 {
                    *scored.entry(path).or_insert(0.0) += GEO_BOOST * affinity;
                }
            }
        }
        for path in self.metadata_hits(query) {
            if in_scope(path) {
                // A weak visual resemblance must never erase a literal hit.
                let score = scored.entry(path).or_insert(0.0);
                *score = score.max(0.0) + PERSON_BOOST;
            }
        }
        let floor = if answer.text.is_some() {
            SEARCH_FLOOR
        } else if answer.place.is_some() {
            // Location-only search (no text model): being
            // near the place is the whole of the score.
            GEO_BOOST * 0.3
        } else {
            // Only literal filename, metadata and people matches remain.
            PERSON_BOOST * 0.5
        };
        scored.retain(|_, score| *score >= floor);
        scored
    }

    /// Scan the shared, normalized text in the ranking task. A filename,
    /// variant name and caption can match different words of the query.
    fn metadata_hits(&self, query: &str) -> impl Iterator<Item = &PathBuf> {
        let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        self.metadata_text
            .iter()
            .filter(move |(_, text)| {
                !words.is_empty() && words.iter().all(|w| text.contains(w.as_str()))
            })
            .map(|(path, _)| path)
    }
}

/// The People album: what the detector found, whom the user named.
impl Library {
    /// The entry for a photo, if the scan knows it.
    pub fn entry_of(&self, path: &Path) -> Option<&Entry> {
        self.by_path.get(path)
    }

    /// Take a fresh scan on board, and rebuild the by-path index the
    /// per-frame lookups lean on. The only way `sections` should be set.
    pub fn set_sections(&mut self, sections: Vec<Section>) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        // A saved count for a removed folder can otherwise survive forever
        // when there is nothing left to index. Scan order is deterministic.
        let mut scan = DefaultHasher::new();
        for entry in sections.iter().flat_map(|section| &section.entries) {
            (&entry.path, entry.mtime).hash(&mut scan);
        }
        let scan = scan.finish();
        if self.people_scan != scan {
            self.people_scan = scan;
            self.summary_written = None;
        }
        self.by_path = sections
            .iter()
            .flat_map(|s| s.entries.iter())
            .map(|e| (e.path.clone(), e.clone()))
            .collect();
        self.variant_names
            .retain(|path, _| self.by_path.contains_key(path));
        self.layout_count = sections
            .iter()
            .flat_map(|s| &s.entries)
            .filter(|entry| schist_gallery::scan::layout_extension(&entry.path).is_some())
            .count();
        self.sections = sections;
        self.index_gen += 1;
        self.people_rev += 1;
    }

    /// The detector's faces in a photo, if it has been looked at.
    pub fn detected_faces(&self, path: &Path) -> Option<&[DetectedFace]> {
        self.faces.get(path).map(Vec::as_slice)
    }

    /// How many photos the detector has looked at, of how many.
    pub fn faces_progress(&self) -> (usize, usize) {
        let total = self.indexable_count();
        let looked = self
            .sections
            .iter()
            .flat_map(|s| s.entries.iter())
            .filter(|e| self.faces.contains_key(&e.path))
            .count();
        (looked, total)
    }

    pub(super) fn is_ignored(&self, path: &Path, rect: &FaceRect) -> bool {
        self.ignored_faces
            .iter()
            .any(|f| f.photo == path && f.rect.same_face(rect))
    }

    /// Who a face in a photo is tagged as, if anyone.
    pub fn person_of(&self, path: &Path, rect: &FaceRect) -> Option<usize> {
        self.people.iter().position(|p| p.tagged(path, rect))
    }

    /// The recogniser's vector for a face: that of the detection it
    /// sits on, when there is one.
    fn face_embedding(&self, path: &Path, rect: &FaceRect) -> Option<&[f32]> {
        self.faces
            .get(path)?
            .iter()
            .find(|f| f.rect.same_face(rect))?
            .vector()
    }

    /// One vector per person with any recognised face: the unit mean
    /// of their tagged faces' vectors.
    fn person_centroids(&self) -> Vec<(usize, Vec<f32>)> {
        self.people
            .iter()
            .enumerate()
            .filter_map(|(i, person)| {
                // Hand-named faces only: an automatic tag that is
                // wrong must not steer the next guess.
                let vectors = person
                    .faces
                    .iter()
                    .filter(|f| !f.auto)
                    .filter_map(|f| self.face_embedding(&f.photo, &f.rect));
                Some((i, centroid(vectors)?))
            })
            .collect()
    }

    /// Every face in a photo as the viewer shows it: the tagged ones
    /// first (the user's word), then the detections nobody has claimed
    /// or dismissed, each with the recogniser's guess. Left to right.
    pub fn faces_in(&self, path: &Path) -> Vec<FaceView> {
        let detected = self.faces.get(path).map(Vec::as_slice).unwrap_or(&[]);
        let mut views: Vec<FaceView> = Vec::new();
        for (i, person) in self.people.iter().enumerate() {
            for face in person.faces.iter().filter(|f| f.photo == path) {
                if views.iter().any(|v| v.rect.same_face(&face.rect)) {
                    continue;
                }
                views.push(FaceView {
                    rect: face.rect,
                    person: Some(i),
                    auto: face.auto,
                    suggestion: None,
                    detected: detected.iter().any(|d| d.rect.same_face(&face.rect)),
                });
            }
        }
        let centroids = self.person_centroids();
        for face in detected {
            if views.iter().any(|v| v.rect.same_face(&face.rect))
                || self.is_ignored(path, &face.rect)
            {
                continue;
            }
            let suggestion = face.vector().and_then(|embed| {
                best_match(embed, centroids.iter().map(|(i, c)| (*i, c.as_slice())))
            });
            views.push(FaceView {
                rect: face.rect,
                person: None,
                auto: false,
                suggestion: suggestion.filter(|(index, _)| !self.people[*index].name.is_empty()),
                detected: true,
            });
        }
        views.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
        views
    }

    /// The names tagged in a photo, in tag order.
    // Only the AI panel's MCP tools ask; they are compiled out with it.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub fn names_in(&self, path: &Path) -> Vec<String> {
        self.people
            .iter()
            .filter(|p| !p.name.is_empty() && p.faces.iter().any(|f| f.photo == path))
            .map(|p| p.name.clone())
            .collect()
    }

    fn hidden_paths(people: &[PersonFile]) -> FxHashSet<PathBuf> {
        people
            .iter()
            .filter(|p| p.hidden)
            .flat_map(|p| p.faces.iter().map(|f| f.photo.clone()))
            .collect()
    }

    pub(super) fn set_hidden(&mut self, index: usize, hidden: bool) {
        let Some(person) = self.people.get_mut(index) else {
            return;
        };
        person.hidden = hidden;
        if self.person_filter == Some(PersonFilter::Person(index)) {
            self.person_filter = None;
        }
        self.save();
    }

    // An empty display name represents a deliberate choice. Each such person
    // has their own tags and centroid, never a shared "unknown" identity.
    pub(super) fn leave_unnamed(&mut self, path: &Path, rect: FaceRect, hidden: bool) {
        if let Some(index) = self.person_of(path, &rect) {
            if hidden {
                self.set_hidden(index, true);
            }
            return;
        }
        self.people.push(PersonFile {
            name: String::new(),
            hidden,
            faces: vec![TaggedFace {
                photo: path.to_path_buf(),
                rect,
                auto: false,
            }],
        });
        self.auto_tag_all();
        self.save();
    }

    pub(super) fn person_label(person: &PersonFile) -> String {
        if person.name.is_empty() {
            t("cloud.people.skipped").into()
        } else {
            person.name.clone()
        }
    }

    /// Name a face by hand: it joins the person called `name` — created
    /// when nobody is — leaving whoever had it before, and any dismissal
    /// or denial of this name. Then the recogniser learns from it: every
    /// unnamed face in the library that now matches the person closely
    /// enough is put with them too, as an automatic tag. Returns the
    /// person's index and how many faces followed; `None` for an empty
    /// name.
    pub fn tag_face(&mut self, path: &Path, rect: FaceRect, name: &str) -> Option<(usize, usize)> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        if let Some(index) = self.person_of(path, &rect) {
            if self.people[index].name.is_empty()
                && self.people[index]
                    .faces
                    .iter()
                    .any(|f| f.photo == path && f.rect.same_face(&rect) && !f.auto)
            {
                self.rename_person(index, name);
                return Some((self.person_of(path, &rect)?, 0));
            }
        }
        self.untag_face_quietly(path, &rect, false);
        self.ignored_faces
            .retain(|f| !(f.photo == path && f.rect.same_face(&rect)));
        self.denied_faces.retain(|d| {
            !(d.photo == path && d.rect.same_face(&rect) && d.name.eq_ignore_ascii_case(name))
        });
        let index = match self
            .people
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
        {
            Some(index) => index,
            None => {
                self.people.push(PersonFile {
                    hidden: false,
                    name: name.to_string(),
                    faces: Vec::new(),
                });
                self.people.len() - 1
            }
        };
        self.people[index].faces.push(TaggedFace {
            photo: path.to_path_buf(),
            rect,
            auto: false,
        });
        let followed = self.auto_tag_all();
        self.save();
        Some((index, followed))
    }

    /// Put every unnamed face that closely matches a named person with
    /// them, as automatic tags — skipping faces the user has dismissed
    /// or denied that name. Returns how many were added. Called after a
    /// hand-made tag (the whole library: the person's mean moved) and
    /// when a snapshot is restored.
    pub fn auto_tag_all(&mut self) -> usize {
        let paths: Vec<PathBuf> = self.faces.keys().cloned().collect();
        self.auto_tag_paths(&paths)
    }

    /// The auto-tag pass over some photos only — the ones a loader batch
    /// just found faces in. Nothing else changed, so nothing else can
    /// have started matching.
    pub fn auto_tag_paths(&mut self, paths: &[PathBuf]) -> usize {
        let centroids = self.person_centroids();
        if centroids.is_empty() || paths.is_empty() {
            return 0;
        }
        let claimed = self.claimed_by_photo();
        let mut additions: Vec<(usize, TaggedFace)> = Vec::new();
        for path in paths {
            let Some(faces) = self.faces.get(path) else {
                continue;
            };
            let taken = claimed.get(path.as_path());
            for face in faces {
                let Some(embed) = face.vector() else {
                    continue;
                };
                if taken.is_some_and(|t| t.iter().any(|r| r.same_face(&face.rect))) {
                    continue;
                }
                let Some((index, cosine)) =
                    best_match(embed, centroids.iter().map(|(i, c)| (*i, c.as_slice())))
                else {
                    continue;
                };
                if cosine < AUTO_COSINE
                    || self.is_denied(path, &face.rect, &self.people[index].name)
                {
                    continue;
                }
                additions.push((
                    index,
                    TaggedFace {
                        photo: path.clone(),
                        rect: face.rect,
                        auto: true,
                    },
                ));
            }
        }
        let count = additions.len();
        for (index, tag) in additions {
            self.people[index].faces.push(tag);
        }
        count
    }

    /// The auto-tag pass, persisted when it changed anything.
    pub(super) fn auto_tag_and_save(&mut self) {
        if self.auto_tag_all() > 0 {
            self.save();
        }
    }

    /// The auto-tag pass over a batch's photos, persisted when it
    /// changed anything.
    pub(super) fn auto_tag_paths_and_save(&mut self, paths: &[PathBuf]) {
        if self.auto_tag_paths(paths) > 0 {
            self.save();
        }
    }

    fn is_denied(&self, path: &Path, rect: &FaceRect, name: &str) -> bool {
        self.denied_faces
            .iter()
            .any(|d| d.photo == path && d.rect.same_face(rect) && d.name.eq_ignore_ascii_case(name))
    }

    /// Take the name off a face, and remember that it is not that
    /// person, so the recogniser does not put it straight back. A
    /// person left with no faces goes too.
    pub fn untag_face(&mut self, path: &Path, rect: &FaceRect) {
        if self.untag_face_quietly(path, rect, true) {
            self.save();
        }
    }

    fn untag_face_quietly(&mut self, path: &Path, rect: &FaceRect, deny: bool) -> bool {
        let mut changed = false;
        let mut denied: Vec<DeniedFace> = Vec::new();
        for person in &mut self.people {
            let before = person.faces.len();
            person.faces.retain(|f| {
                let hit = f.photo == path && f.rect.same_face(rect);
                if hit && deny {
                    denied.push(DeniedFace {
                        photo: path.to_path_buf(),
                        rect: *rect,
                        name: person.name.clone(),
                    });
                }
                !hit
            });
            changed |= person.faces.len() != before;
        }
        for d in denied {
            if !self.is_denied(&d.photo, &d.rect, &d.name) {
                self.denied_faces.push(d);
            }
        }
        if changed {
            let mut i = 0;
            while i < self.people.len() {
                if self.people[i].faces.is_empty() {
                    self.remove_person_at(i);
                } else {
                    i += 1;
                }
            }
        }
        changed
    }

    /// Dismiss a detected face: not a face, or nobody worth naming.
    pub fn ignore_face(&mut self, path: &Path, rect: FaceRect) {
        self.untag_face_quietly(path, &rect, false);
        if !self.is_ignored(path, &rect) {
            self.ignored_faces.push(TaggedFace {
                photo: path.to_path_buf(),
                rect,
                auto: false,
            });
        }
        self.save();
    }

    /// Rename a person. Renaming to a name somebody else already has
    /// merges the two — the usual way "Ann" and "Ann Example" become
    /// one album.
    pub fn rename_person(&mut self, index: usize, name: &str) {
        let name = name.trim();
        if name.is_empty() || index >= self.people.len() {
            return;
        }
        if let Some(other) = self
            .people
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
            .filter(|&other| other != index)
        {
            self.people[other].hidden |= self.people[index].hidden;
            let faces = std::mem::take(&mut self.people[index].faces);
            self.people[other].faces.extend(faces);
            // Denials of the old name now mean the merged one.
            let (old, new) = (
                self.people[index].name.clone(),
                self.people[other].name.clone(),
            );
            for d in &mut self.denied_faces {
                if !old.is_empty() && d.name.eq_ignore_ascii_case(&old) {
                    d.name = new.clone();
                }
            }
            let target = if other > index { other - 1 } else { other };
            let viewing = self.person_filter == Some(PersonFilter::Person(index));
            self.remove_person_at(index);
            if viewing {
                // The sidebar was on the person who just merged away:
                // follow them into the merged album.
                self.person_filter = Some(PersonFilter::Person(target));
            }
        } else {
            let old = std::mem::replace(&mut self.people[index].name, name.to_string());
            for d in &mut self.denied_faces {
                if !old.is_empty() && d.name.eq_ignore_ascii_case(&old) {
                    d.name = name.to_string();
                }
            }
        }
        self.save();
    }

    /// Forget a person: every face they were tagged in goes back to
    /// being unnamed.
    pub fn delete_person(&mut self, index: usize) {
        if index < self.people.len() {
            self.remove_person_at(index);
            self.save();
        }
    }

    /// Drop a person and keep the sidebar's choice pointing at the
    /// same person (or nobody) as the indices shift.
    fn remove_person_at(&mut self, index: usize) {
        self.people.remove(index);
        match self.person_filter {
            Some(PersonFilter::Person(f)) if f == index => self.person_filter = None,
            Some(PersonFilter::Person(f)) if f > index => {
                self.person_filter = Some(PersonFilter::Person(f - 1));
            }
            _ => {}
        }
    }

    /// What the sidebar has narrowed the gallery to — the bucket on
    /// show, else the folder, else anything — built once per pass so a
    /// bucket's membership is a set lookup, not a scan per photo.
    fn scope(&self) -> Scope {
        if let Some(bucket) = self.bucket_filter.and_then(|i| self.buckets.get(i)) {
            return Scope::Bucket(
                bucket
                    .contents(|p| self.is_flagged(p))
                    .into_iter()
                    .collect(),
            );
        }
        match &self.folder_filter {
            Some(root) => Scope::Folder(root.clone()),
            None => Scope::All,
        }
    }

    fn scope_allows(&self, scope: &Scope, path: &Path) -> bool {
        !self.hidden_photos.contains(path) && self.in_location(scope, path)
    }
    fn in_location(&self, scope: &Scope, path: &Path) -> bool {
        self.passes_location_and_culling(path)
            && match scope {
                Scope::All => true,
                Scope::Folder(root) => path.starts_with(root),
                Scope::Bucket(set) => set.contains(path),
            }
    }

    /// What the scope is called, for the People headers: the bucket's
    /// name or the folder's, `None` for the whole library.
    pub fn scope_label(&self) -> Option<String> {
        if let Some(bucket) = self.bucket_filter.and_then(|i| self.buckets.get(i)) {
            return Some(bucket.name.clone());
        }
        self.folder_filter.as_ref().map(|root| {
            root.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string())
        })
    }

    /// One person's photos, in the order their faces were named, that
    /// the scan still knows and the scope (bucket, folder, map) lets
    /// through.
    pub fn person_photos(&self, index: usize) -> Vec<Entry> {
        let scope = self.scope();
        self.person_photos_in(index, &scope)
    }

    fn person_photos_in(&self, index: usize, scope: &Scope) -> Vec<Entry> {
        let Some(person) = self.people.get(index) else {
            return Vec::new();
        };
        person
            .photos()
            .iter()
            .filter_map(|p| self.entry_of(p).cloned())
            .filter(|e| {
                (person.hidden || !self.hidden_photos.contains(&e.path))
                    && self.in_location(scope, &e.path)
            })
            .collect()
    }

    /// Every claimed face by photo — the tags and the dismissals — so a
    /// pass over the detections asks "is this one spoken for" against
    /// the handful in its own photo rather than every tag in the library.
    fn claimed_by_photo(&self) -> FxHashMap<&Path, Vec<FaceRect>> {
        let mut claimed: FxHashMap<&Path, Vec<FaceRect>> = FxHashMap::default();
        for face in self
            .people
            .iter()
            .flat_map(|p| p.faces.iter())
            .chain(self.ignored_faces.iter())
        {
            claimed
                .entry(face.photo.as_path())
                .or_default()
                .push(face.rect);
        }
        claimed
    }

    /// Photos with a detected face nobody has named or dismissed, in
    /// scan order, within the scope.
    pub fn unnamed_photos(&self) -> Vec<Entry> {
        let scope = self.scope();
        let claimed = self.claimed_by_photo();
        self.sections
            .iter()
            .flat_map(|s| s.entries.iter())
            .filter(|e| self.scope_allows(&scope, &e.path))
            .filter(|e| {
                self.faces.get(&e.path).is_some_and(|faces| {
                    let taken = claimed.get(e.path.as_path());
                    faces
                        .iter()
                        .any(|f| !taken.is_some_and(|t| t.iter().any(|r| r.same_face(&f.rect))))
                })
            })
            .cloned()
            .collect()
    }

    /// How many detected faces are still unnamed, within the scope.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub fn unnamed_face_count(&self) -> usize {
        let scope = self.scope();
        self.unnamed_face_count_in(&scope, &self.claimed_by_photo())
    }

    fn unnamed_face_count_in(
        &self,
        scope: &Scope,
        claimed: &FxHashMap<&Path, Vec<FaceRect>>,
    ) -> usize {
        self.faces
            .iter()
            .filter(|(path, _)| self.by_path.contains_key(*path) && self.scope_allows(scope, path))
            .map(|(path, faces)| {
                let taken = claimed.get(path.as_path());
                faces
                    .iter()
                    .filter(|f| !taken.is_some_and(|t| t.iter().any(|r| r.same_face(&f.rect))))
                    .count()
            })
            .sum()
    }

    /// The sidebar's People numbers — each person's photos in scope and
    /// the unnamed tally — recounted only when something they depend on
    /// moved, and otherwise handed back from the last count. The sidebar
    /// asks every frame; a library of thousands cannot be walked every
    /// frame.
    pub(super) fn people_summary(&mut self) -> PeopleSummary {
        let key = SummaryKey {
            index_gen: self.index_gen,
            people_rev: self.people_rev,
            bucket_filter: self.bucket_filter,
            folder_filter: self.folder_filter.clone(),
            map_filter: self.map_filter,
            culling_filter: self.culling_filter,
            smart_synced: self.smart_synced,
        };
        if let Some((cached_key, summary)) = &self.people_summary {
            if *cached_key == key {
                return summary.clone();
            }
        }
        let unscoped = self.bucket_filter.is_none()
            && self.folder_filter.is_none()
            && self.map_filter.is_none()
            && self.culling_filter == Default::default();
        // Until the indexer has caught up, the live count would be a
        // fraction of the truth climbing towards it: show last time's.
        if !self.index_caught_up
            && unscoped
            && !self.by_path.is_empty()
            && !self.people.iter().any(|p| p.name.is_empty() || p.hidden)
        {
            if let Some((scan, seed)) = &self.summary_seed {
                if *scan == self.people_scan {
                    return seed.clone();
                }
            }
        }
        let scope = self.scope();
        let claimed = self.claimed_by_photo();
        let summary = PeopleSummary {
            photo_counts: (0..self.people.len())
                .map(|i| self.person_photos_in(i, &scope).len())
                .collect(),
            unnamed_faces: self.unnamed_face_count_in(&scope, &claimed),
        };
        self.people_summary = Some((key, summary.clone()));
        if unscoped && self.index_caught_up && self.summary_written.as_ref() != Some(&summary) {
            let file = PeopleSummaryFile {
                scan: Some(self.people_scan),
                unnamed_faces: summary.unnamed_faces,
                photo_counts: self
                    .people
                    .iter()
                    .zip(&summary.photo_counts)
                    .map(|(p, n)| (p.name.clone(), *n))
                    .collect(),
            };
            if cfg!(test) || file.save().is_ok() {
                self.summary_written = Some(summary.clone());
            }
        }
        summary
    }

    /// The snapshot has been read back (or there was none): the idle
    /// indexer may start.
    pub(super) fn mark_index_restored(&mut self) {
        self.index_restored = true;
        self.people_rev += 1;
    }

    /// The indexer went idle with the snapshot in: the live counts are
    /// complete, and the sidebar switches to them.
    pub(super) fn mark_index_caught_up(&mut self) {
        if self.index_restored && !self.index_caught_up {
            self.index_caught_up = true;
            self.people_rev += 1;
        }
    }

    /// The people a search query names, each with their photos.
    pub fn people_hits(&self, query: &str) -> Vec<(String, Vec<PathBuf>)> {
        self.people
            .iter()
            .filter(|p| name_matches_query(&p.name, query))
            .map(|p| (p.name.clone(), p.photos()))
            .collect()
    }

    /// Names beginning with what has been typed, for the name field's
    /// completions — everyone, when nothing has.
    pub fn names_starting(&self, prefix: &str) -> Vec<(usize, String)> {
        let prefix = prefix.trim().to_lowercase();
        self.people
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.name.is_empty())
            .filter(|(_, p)| prefix.is_empty() || p.name.to_lowercase().starts_with(&prefix))
            .map(|(i, p)| (i, p.name.clone()))
            .collect()
    }

    /// Where the sidebar's face avatars stand: `Some(Some)` ready,
    /// `Some(None)` cutting or failed, `None` never asked for.
    pub(super) fn avatar_state(&self, key: &str) -> Option<Option<Arc<RenderImage>>> {
        self.avatars.get(key).cloned()
    }

    /// Ask for an avatar to be cut from a photo's thumbnail. Returns
    /// whether it was newly queued.
    pub(super) fn request_avatar(&mut self, key: String, path: PathBuf, rect: FaceRect) -> bool {
        if self.avatars.contains_key(&key) {
            return false;
        }
        self.avatars.insert(key.clone(), None);
        self.avatar_queue.push((key, path, rect));
        true
    }

    pub(super) fn forget_avatar(&mut self, key: &str) {
        self.avatars.remove(key);
    }

    pub(super) fn take_avatar_jobs(&mut self) -> Vec<(String, PathBuf, FaceRect)> {
        std::mem::take(&mut self.avatar_queue)
    }

    pub(super) fn avatar_ticking(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.avatar_ticker, on)
    }

    pub(super) fn store_avatar(&mut self, key: String, image: Option<Arc<RenderImage>>) {
        self.avatars.insert(key, image);
    }

    /// Learn a face's vector from the viewer's own decode: a face drawn
    /// by hand has no detection to carry one, and without it the
    /// recogniser cannot suggest the person elsewhere. Appended to the
    /// photo's detections and cached with them.
    pub(super) fn learn_face(&mut self, path: &Path, rect: FaceRect, embed: Vec<f32>) {
        let faces = self.faces.entry(path.to_path_buf()).or_default();
        match faces.iter_mut().find(|f| f.rect.same_face(&rect)) {
            Some(face) => face.embed = Some(embed),
            None => faces.push(DetectedFace {
                rect,
                embed: Some(embed),
            }),
        }
        if let Some(entry) = self.entry_of(path).cloned() {
            let cache = thumb_cache_path(&thumb_source(&entry.path, entry.edited), entry.mtime);
            write_faces_cache(
                &cache,
                self.faces.get(path).map(Vec::as_slice).unwrap_or(&[]),
            );
        }
        self.index_gen += 1;
    }

    /// Put a photo at the front of the index queue: the viewer wants
    /// its faces now, not when the loader gets round to it. Returns
    /// whether anything was queued.
    pub(super) fn prioritize_index(&mut self, path: &Path) -> bool {
        if schist_gallery::scan::layout_extension(path).is_some()
            || self.faces.contains_key(path)
            || !schist_neural::installed("face")
        {
            return false;
        }
        if self.queue.iter().any(|j| j.key == path) {
            return false;
        }
        let Some(entry) = self.entry_of(path).cloned() else {
            return false;
        };
        self.queue.insert(
            0,
            ThumbJob {
                key: entry.path.clone(),
                source: thumb_source(&entry.path, entry.edited),
                mtime: entry.mtime,
                for_index: true,
            },
        );
        true
    }
}

/// RGBA straight bytes as the BGRA frame `RenderImage` wants.
pub(super) fn rgba_to_render_image(
    width: u32,
    height: u32,
    mut rgba: Vec<u8>,
) -> Option<Arc<RenderImage>> {
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(width, height, rgba)?;
    Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(
        buffer
    )])))
}

/// What loading one thumbnail produced.
struct ThumbOutcome {
    img: Option<Arc<RenderImage>>,
    /// The photo's content scores, when the model is installed.
    score: Option<ExplicitScore>,
    /// The photo's search embedding, when that model is installed. An
    /// empty vector marks "tried and cannot" — an undecodable file —
    /// so the indexer does not queue it forever.
    embedding: Option<Vec<f32>>,
    /// Position, capture time and grouping city, from the EXIF.
    meta: PhotoMeta,
    /// The faces the detector found, when the detector is installed
    /// (or a cached look from when it was).
    faces: Option<Vec<DetectedFace>>,
    /// The decode failed for want of the HEIC support download.
    needs_heif: bool,
}

/// Decode one thumbnail, through the disk cache when it can, scoring it
/// for the content filter and embedding it for search on the way past.
/// Blocking.
fn load_thumb(job: &ThumbJob) -> ThumbOutcome {
    let cache = thumb_cache_path(&job.source, job.mtime);
    // An index pass whose answers are all cached needs no pixels at all:
    // this is what makes re-indexing a warm library a file-read sweep
    // rather than a decode of everything.
    if job.for_index {
        let cached_embed = read_embed_cache(&cache);
        let cached_score = read_score_cache(&cache);
        let cached_faces = read_faces_cache(&cache);
        let embeds_wanted = schist_neural::installed("embed-image");
        if (cached_embed.is_some() || !embeds_wanted)
            && (cached_score.is_some() || !nsfw_installed())
            && (faces_settled(cached_faces.as_deref()) || !schist_neural::installed("face"))
        {
            return ThumbOutcome {
                img: None,
                score: cached_score,
                embedding: cached_embed,
                meta: photo_meta(&cache, &job.key),
                faces: cached_faces,
                needs_heif: false,
            };
        }
    }
    let layout = scan::layout_extension(&job.source).is_some();
    let mut needs_heif = false;
    // A larger decode kept from a thumbnail render, for the recogniser's
    // crops: one decode of the original serves both, where a second one
    // per photo with faces was the cost of a fresh library.
    let mut big: Option<(u32, u32, Vec<u8>)> = None;
    let recogniser_wanted =
        !layout && schist_neural::installed("face") && schist_neural::installed("face-embed");
    let rgba: Option<(u32, u32, Vec<u8>)> = if let Some(cached) = cache
        .as_ref()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|bytes| image::load_from_memory(&bytes).ok())
    {
        let img = cached.into_rgba8();
        Some((img.width(), img.height(), img.into_raw()))
    } else {
        let edge = if recogniser_wanted {
            EMBED_EDGE
        } else {
            THUMB_EDGE
        };
        match media_preview(&job.source, edge) {
            Ok(preview) => {
                let thumb = if edge == THUMB_EDGE {
                    preview
                } else {
                    let scaled = thumbnail_of(&preview);
                    big = Some((preview.width, preview.height, preview.rgba));
                    scaled
                };
                if let (Some(path), Ok(png)) = (&cache, thumb.to_png()) {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(path, png);
                }
                Some((thumb.width, thumb.height, thumb.rgba))
            }
            Err(err) => {
                needs_heif = schist_codecs_common::heif::download_would_help(&err);
                log::warn!("thumbnail failed for {}: {err:#}", job.source.display());
                None
            }
        }
    };
    if layout {
        // Layouts use the same cache and visibility queue, never the photo index.
        return ThumbOutcome {
            img: rgba.and_then(|(w, h, rgba)| rgba_to_render_image(w, h, rgba)),
            score: None,
            embedding: None,
            faces: None,
            meta: PhotoMeta::default(),
            needs_heif: false,
        };
    }
    let score = rgba
        .as_ref()
        .and_then(|(w, h, rgba)| explicit_score(&cache, *w, *h, rgba));
    let embedding = match &rgba {
        Some((w, h, rgba)) => photo_embedding(&cache, *w, *h, rgba),
        // Undecodable: leave the "tried and cannot" marker so the
        // indexer moves on, but only when a model was here to try.
        None if schist_neural::installed("embed-image") => Some(Vec::new()),
        None => None,
    };
    let faces = match &rgba {
        Some((w, h, rgba)) => detect_faces(&cache, &job.source, *w, *h, rgba, big.as_ref()),
        // Undecodable: nobody in it, as far as anyone can tell.
        None if schist_neural::installed("face") => Some(Vec::new()),
        None => None,
    };
    ThumbOutcome {
        img: if job.for_index {
            None
        } else {
            rgba.and_then(|(w, h, rgba)| rgba_to_render_image(w, h, rgba))
        },
        score,
        embedding,
        meta: photo_meta(&cache, &job.key),
        faces,
        needs_heif,
    }
}

/// Whether a cached look at a photo's faces is all it is going to be:
/// there is one, and either the recogniser is absent or every face
/// already has its vector. Otherwise the photo is looked at again.
fn faces_settled(cached: Option<&[DetectedFace]>) -> bool {
    match cached {
        Some(faces) => !recogniser_ready() || faces.iter().all(|f| f.embedded()),
        None => false,
    }
}

/// The recogniser is installed but would not load this session (a
/// damaged file, say). Without this every face would stay "owed a
/// vector" and the indexer would ask for it on every pass, forever;
/// with it the recogniser counts as absent until the next launch, when
/// a repaired file gets its turn. Set by the loader thread that found
/// out, read wherever "is the recogniser here" is asked — cheaply,
/// with no model load on the UI thread.
static RECOGNISER_BROKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the recogniser is installed and not known to be broken.
fn recogniser_ready() -> bool {
    schist_neural::installed("face-embed")
        && !RECOGNISER_BROKEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// The recogniser, loaded — or the note that it will not be.
fn recogniser() -> Option<Arc<schist_neural::Model>> {
    if !recogniser_ready() {
        return None;
    }
    let model = schist_neural::get("face-embed");
    if model.is_none() {
        log::warn!("face recogniser is installed but did not load; faces go unrecognised");
        RECOGNISER_BROKEN.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    model
}

/// The thumbnail-sized version of a larger preview.
fn thumbnail_of(preview: &schist_preview::Preview) -> schist_preview::Preview {
    let scale = THUMB_EDGE as f32 / preview.width.max(preview.height).max(1) as f32;
    let (w, h) = (
        ((preview.width as f32 * scale).round() as u32).max(1),
        ((preview.height as f32 * scale).round() as u32).max(1),
    );
    let rgba = image::RgbaImage::from_raw(preview.width, preview.height, preview.rgba.clone())
        .map(|img| {
            image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle).into_raw()
        })
        .unwrap_or_else(|| preview.rgba.clone());
    schist_preview::Preview {
        width: w,
        height: h,
        rgba,
        source: preview.source,
    }
}

/// The faces in a photo, cached beside its thumbnail (`.faces`).
/// `None` when the detector is not installed and nothing was cached.
///
/// Detection runs on the thumbnail — the detector's own frame is
/// 320x240, so a thumbnail is already more than it looks at. The
/// recogniser, when installed, gets its crops from a larger decode of
/// the source instead, since a face in a 256 px thumbnail is a smudge.
fn detect_faces(
    cache: &Option<PathBuf>,
    source: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
    big: Option<&(u32, u32, Vec<u8>)>,
) -> Option<Vec<DetectedFace>> {
    let cached = read_faces_cache(cache);
    if faces_settled(cached.as_deref()) {
        return cached;
    }
    let had_cache = cached.is_some();
    let detector = match schist_neural::get("face") {
        Some(model) => model,
        // Installed but not loading (a damaged file, say): count the
        // photo as looked at for this session, so the indexer moves on
        // instead of asking again every pass — but cache nothing, so
        // a repaired model gets its turn next launch.
        None => return cached.or_else(|| Some(Vec::new())),
    };
    let mut faces: Vec<DetectedFace> = match cached {
        // The boxes stand; only the vectors are owed.
        Some(cached) => cached,
        None => {
            let rgb: Vec<f32> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|px| {
                    [
                        px[0] as f32 / 255.0,
                        px[1] as f32 / 255.0,
                        px[2] as f32 / 255.0,
                    ]
                })
                .collect();
            let found = match schist_neural::faces(&detector, &rgb, width as usize, height as usize)
            {
                Ok(found) => found,
                Err(err) => {
                    log::warn!("face detection failed for {}: {err:#}", source.display());
                    return None;
                }
            };
            found
                .iter()
                .filter(|f| f.width >= MIN_FACE_PX && f.height >= MIN_FACE_PX)
                .map(|f| DetectedFace {
                    rect: FaceRect::from_pixels(
                        f.x,
                        f.y,
                        f.width,
                        f.height,
                        width as f32,
                        height as f32,
                    ),
                    embed: None,
                })
                .collect()
        }
    };
    let owed = faces.iter().any(|f| !f.embedded());
    if owed {
        if let Some(model) = recogniser() {
            let (side, _) = model.spec.input.dims();
            // Big faces crop fine from the thumbnail. Small ones want a
            // larger decode: the one kept from rendering the thumbnail
            // when there is one, else one made now — the only time a
            // photo is decoded twice — and the thumbnail if that fails.
            let needs_big = faces
                .iter()
                .any(|f| !f.embedded() && (f.rect.w * width as f32) < EMBED_FROM_THUMB_PX);
            let decoded;
            let (bw, bh, big_rgba): (u32, u32, &[u8]) = match big {
                Some((w, h, px)) => (*w, *h, px),
                None if needs_big => {
                    decoded = schist_preview::render_file(source, EMBED_EDGE).ok();
                    match &decoded {
                        Some(p) => (p.width, p.height, &p.rgba),
                        None => (width, height, rgba),
                    }
                }
                None => (width, height, rgba),
            };
            for face in faces.iter_mut().filter(|f| !f.embedded()) {
                // A failure is recorded as an empty vector: tried, could
                // not, and not to be asked again every pass.
                face.embed = Some(
                    face_crop_rgb(big_rgba, bw, bh, &face.rect, EMBED_GROW, side as u32)
                        .and_then(|crop| schist_neural::embed_face(&model, &crop).ok())
                        .unwrap_or_default(),
                );
            }
        }
    }
    // Written when something was learned; a cached look that only
    // waited on a recogniser that is not here is left as it was.
    if !had_cache || faces.iter().any(|f| f.embedded()) {
        write_faces_cache(cache, &faces);
    }
    Some(faces)
}

/// The photo's search embedding, cached beside the thumbnail. `None`
/// when the model is not installed.
fn photo_embedding(
    cache: &Option<PathBuf>,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Option<Vec<f32>> {
    if let Some(cached) = read_embed_cache(cache) {
        return Some(cached);
    }
    let spec = schist_neural::spec("embed-image")?;
    if !schist_neural::installed("embed-image") {
        return None;
    }
    let (mw, mh) = spec.input.dims();
    let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let img = image::imageops::resize(
        &img,
        mw as u32,
        mh as u32,
        image::imageops::FilterType::Triangle,
    );
    let mut rgb = Vec::with_capacity(mw * mh * 3);
    for px in img.pixels() {
        rgb.extend([
            px.0[0] as f32 / 255.0,
            px.0[1] as f32 / 255.0,
            px.0[2] as f32 / 255.0,
        ]);
    }
    let vector = schist_neural::embed::embed_image(&rgb)?;
    if let Some(path) = cache {
        let bytes: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();
        let _ = std::fs::write(path.with_extension("embed"), bytes);
    }
    Some(vector)
}

/// The model's judgement of a photo, cached beside the thumbnail so
/// each photo is judged once. `None` when the model is not installed —
/// nothing is flagged without it.
fn explicit_score(
    cache: &Option<PathBuf>,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Option<ExplicitScore> {
    // "score2": the first format cached one blended number that mixed
    // "sexy" in; those verdicts were wrong and are left to rot.
    if let Some(cached) = read_score_cache(cache) {
        return Some(cached);
    }
    let score_cache = cache.as_ref().map(|p| p.with_extension("score2"));
    let model = schist_neural::get("nsfw")?;
    let (mw, mh) = model.spec.input.dims();
    let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let img = image::imageops::resize(
        &img,
        mw as u32,
        mh as u32,
        image::imageops::FilterType::Triangle,
    );
    let mut rgb = Vec::with_capacity(mw * mh * 3);
    for px in img.pixels() {
        rgb.extend([
            px.0[0] as f32 / 255.0,
            px.0[1] as f32 / 255.0,
            px.0[2] as f32 / 255.0,
        ]);
    }
    let scores = model.run_scores(&rgb).ok()?;
    // The five softmax classes are drawing, hentai, neutral, porn, sexy.
    if scores.len() != 5 {
        return None;
    }
    let score = ExplicitScore {
        explicit: scores[1] + scores[3],
        sexy: scores[4],
    };
    if let Some(path) = score_cache {
        let _ = std::fs::write(path, format!("{} {}", score.explicit, score.sexy));
    }
    Some(score)
}

/// Where a volume keeps its photos: `DCIM` at the root (cards, cameras,
/// iPhones over AFC), or one level down inside a storage directory, the
/// way MTP phones present "Internal storage/DCIM".
pub(super) fn dcim_dir(root: &Path) -> Option<PathBuf> {
    let direct = root.join("DCIM");
    if direct.is_dir() {
        return Some(direct);
    }
    for child in std::fs::read_dir(root).ok()?.flatten() {
        let nested = child.path().join("DCIM");
        if nested.is_dir() {
            return Some(nested);
        }
    }
    None
}

/// What to call a camera volume. GVFS mounts are named by their URL
/// (`afc:host=<udid>`), which says nothing to a person; say what kind of
/// device it is instead.
pub(super) fn volume_label(root: &Path) -> String {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    if name.starts_with("afc:") {
        t("library.volume.iphone").into()
    } else if name.starts_with("gphoto2:") {
        t("library.volume.camera").into()
    } else if name.starts_with("mtp:") {
        t("library.volume.phone").into()
    } else {
        name
    }
}

/// A human name as a folder name: path separators and control
/// characters out, and never empty.
fn sanitize_folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c == ':' || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        t("library.import.selected_area").into()
    } else {
        trimmed.to_string()
    }
}

/// What to call an import source in dialogs and status lines.
pub(super) fn source_label(source: &ImportSource) -> String {
    match source {
        ImportSource::Volume(path) => volume_label(path),
        ImportSource::Device { name, .. } => name.clone(),
    }
}

/// Mounted volumes that look like cameras or cards: anything under the
/// removable-media roots with a `DCIM` directory, which is what the
/// design rule every camera follows requires them to create. GVFS
/// mounts count too — that is how an unlocked iPhone (`afc:`), a PTP
/// camera (`gphoto2:`) or an Android phone (`mtp:`) appears as files on
/// a Linux desktop.
pub(crate) fn camera_sources() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/Volumes"),
        PathBuf::from("/media"),
        PathBuf::from("/mnt"),
    ];
    if let Ok(user) = std::env::var("USER") {
        roots.push(PathBuf::from(format!("/media/{user}")));
        roots.push(PathBuf::from(format!("/run/media/{user}")));
    }
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        roots.push(PathBuf::from(runtime).join("gvfs"));
    }
    if let Ok(home) = std::env::var("HOME") {
        // Where GVFS mounted before it moved to the runtime dir.
        roots.push(PathBuf::from(home).join(".gvfs"));
    }
    let mut out = Vec::new();
    for root in roots {
        let Ok(read) = std::fs::read_dir(root) else {
            continue;
        };
        for item in read.flatten() {
            let path = item.path();
            if dcim_dir(&path).is_some() {
                out.push(path);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The GPS position a camera wrote into a file, if any. Blocking.
fn photo_gps(path: &Path) -> Option<(f64, f64)> {
    gps_from(&exif_of(path)?)
}

/// Copy every image under the volume's DCIM into `dest`, skipping files
/// that already arrived (same name, same size). With a boundary, only
/// photos whose EXIF position falls inside it are taken — "taken in New
/// York", by the camera's own record — and photos without a position
/// are left behind rather than guessed about. Blocking; returns
/// (copied, left behind by the boundary).
fn copy_dcim(
    source: &Path,
    dest: &Path,
    exts: &[String],
    area: Option<library_geo::GeoBounds>,
    ready: Option<&dyn Fn(PathBuf) -> anyhow::Result<()>>,
) -> anyhow::Result<(usize, usize)> {
    let dcim = dcim_dir(source).ok_or_else(|| {
        anyhow::anyhow!(
            "{}",
            tf!("library.import.no_dcim", source = source.display())
        )
    })?;
    std::fs::create_dir_all(dest)?;
    let mut copied = 0;
    let mut filtered = 0;
    let mut stack = vec![dcim];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let path = item.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let known = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .is_some_and(|e| exts.iter().any(|x| x == &e));
            let Some(name) = path.file_name() else {
                continue;
            };
            if !known {
                continue;
            }
            if let Some(area) = area {
                let inside = photo_gps(&path).is_some_and(|(lat, lon)| area.contains(lat, lon));
                if !inside {
                    filtered += 1;
                    continue;
                }
            }
            let mut target = dest.join(name);
            // A cloud upload may still be reading the previous file. Never
            // overwrite a staged original when camera folders reuse names.
            if ready.is_some() {
                let mut n = 1;
                while target.exists() {
                    n += 1;
                    target = dest.join(format!("{n}-{}", name.to_string_lossy()));
                }
            }
            let same = match (std::fs::metadata(&path), std::fs::metadata(&target)) {
                (Ok(a), Ok(b)) => a.len() == b.len(),
                _ => false,
            };
            if same {
                continue;
            }
            std::fs::copy(&path, &target)?;
            if let Some(ready) = ready {
                ready(target)?;
            }
            copied += 1;
        }
    }
    Ok((copied, filtered))
}

impl Workspace {
    pub(super) fn prefer_cloud_gallery(&mut self) {
        if self.cloud.account.is_some()
            && self
                .library
                .defaults_to_cloud(self.cloud.account_key().as_deref())
        {
            self.cloud.show = true;
        }
    }

    /// A change of source is remembered independently of the photo data.
    /// Anonymous or older providers cannot supply a stable account key.
    pub(super) fn remember_gallery_source(&mut self, cloud: bool) {
        self.cloud.follow_upload = None;
        let home = if cloud {
            if self.library.folders.is_empty() {
                return;
            }
            let Some(key) = self.cloud.account_key() else {
                return;
            };
            Some(key)
        } else {
            None
        };
        if self.library.cloud_home != home {
            self.library.cloud_home = home;
            self.library.save();
        }
    }

    /// Show or hide the gallery. Opening rescans the watched folders, so
    /// files added outside Schist appear without a manual refresh.
    pub fn toggle_gallery(&mut self, cx: &mut Context<Self>) {
        self.cloud.follow_upload = None;
        self.library.open = !self.library.open;
        self.open_popup = None;
        self.open_submenu.clear();
        if self.library.open {
            self.prefer_cloud_gallery();
            self.library_rescan(cx);
            // Warm up device discovery, so an iPhone plugged in before
            // the Import click is already on the list. The search
            // towers are NOT warmed here — they are ~300 MB resident,
            // so they wait for the search box to be focused.
            #[cfg(target_os = "macos")]
            super::library_icc::start_browsing();
        } else {
            self.drop_slideshow();
            self.library.shed_memory();
        }
        cx.notify();
    }

    /// Re-walk the watched folders on a background thread.
    pub fn library_rescan(&mut self, cx: &mut Context<Self>) {
        if self.library.scanning {
            self.library.rescan_pending = true;
            return;
        }
        if self.library.folders.is_empty() {
            self.library.set_sections(Vec::new());
            return;
        }
        self.library.scanning = true;
        let folders = self.library.folders.clone();
        let exts = self.gallery_extensions();
        cx.spawn(async move |this, cx| {
            let (sections, names) = cx
                .background_executor()
                .spawn(async move {
                    let sections = scan_folders(&folders, &exts);
                    let names: FxHashMap<PathBuf, String> = sections
                        .iter()
                        .flat_map(|s| &s.entries)
                        .filter_map(|e| {
                            schist_gallery::variants::name(&e.path).map(|n| (e.path.clone(), n))
                        })
                        .collect();
                    (sections, names)
                })
                .await;
            this.update(cx, |ws, cx| {
                ws.library.scanning = false;
                ws.library.set_sections(sections);
                if !ws.library.people_models_started && ws.library.indexable_count() > 0 {
                    ws.library.people_models_started = true;
                    ws.download_people_models(cx);
                }
                ws.library.variant_names = names;
                if std::mem::take(&mut ws.library.rescan_pending) {
                    ws.library_rescan(cx);
                }
                ws.maybe_load_index_snapshot(cx);
                if ws.library.index_restored {
                    ws.refresh_gallery_metadata(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Restore the persisted index once per session, now that a scan
    /// knows which photos (and mtimes) it may vouch for. This is what
    /// makes a relaunch open already indexed instead of re-reading
    /// thousands of per-photo cache files through the loader.
    fn maybe_load_index_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.library.index_loaded {
            return;
        }
        self.library.index_loaded = true;
        cx.spawn(async move |this, cx| {
            let rows = cx
                .background_executor()
                .spawn(async move { read_index_snapshot() })
                .await;
            this.update(cx, |ws, cx| {
                if let Some(rows) = rows {
                    ws.library.apply_index_rows(rows);
                    // Nothing new to learn is nothing new to write back.
                    ws.library.index_saves.lock().unwrap().generation = ws.library.index_gen;
                }
                ws.library.mark_index_restored();
                ws.refresh_gallery_metadata(cx);
                // The indexer was waiting on this.
                ws.kick_thumb_loader(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Every extension a registered codec can decode, lowercased.
    pub(super) fn codec_extensions(&self) -> Vec<String> {
        self.registry
            .codecs()
            .flat_map(|c| c.extensions())
            .map(|e| e.to_string())
            .collect()
    }

    /// Local browsing and import always include video, regardless of camera backup settings.
    pub(super) fn gallery_extensions(&self) -> Vec<String> {
        let exts = self.codec_extensions();
        #[cfg(not(target_arch = "wasm32"))]
        let exts = exts
            .into_iter()
            .chain(
                self.registry
                    .layout_codecs()
                    .flat_map(|c| c.extensions())
                    .map(|ext| ext.to_string()),
            )
            .chain(
                schist_gallery::VIDEO_EXTENSIONS
                    .iter()
                    .map(|e| e.to_string()),
            )
            .collect();
        exts
    }

    /// Start the thumbnail loader if decodes are queued and none is
    /// running. Called from the gallery render, the same way the canvas
    /// kicks tile prefetch from paint.
    pub(super) fn kick_thumb_loader(&mut self, cx: &mut Context<Self>) {
        // The map can open before any grid cell has queued a thumbnail,
        // and the snapshot can land after the loader last went idle.
        if !self.library.ticker && self.library.queue.is_empty() {
            self.library.refill_index_queue();
        }
        if !self.library.wants_thumbs() {
            return;
        }
        self.library.ticker = true;
        cx.spawn(async move |this, cx| loop {
            let batch: Vec<ThumbJob> = match this.update(cx, |ws, _| {
                let queue = &mut ws.library.queue;
                let n = queue.len().min(THUMB_BATCH);
                queue.drain(..n).collect()
            }) {
                Ok(batch) => batch,
                Err(_) => return,
            };
            if batch.is_empty() {
                // Nothing on screen wants a thumbnail; spend the idle
                // time indexing the rest of the library for search.
                let refilled = this
                    .update(cx, |ws, _| ws.library.refill_index_queue())
                    .unwrap_or(false);
                if refilled {
                    continue;
                }
                this.update(cx, |ws, cx| {
                    ws.library.ticker = false;
                    // The loader going idle is "indexing caught up":
                    // the sidebar's counts become live, the moment to
                    // persist what it learned, and to let the face
                    // models go — a hundred megabytes
                    // between them, reloaded in a third of a second
                    // when the next photo or named face needs them.
                    ws.library.save_index_snapshot();
                    if ws.library.open && !ws.library.search.text.trim().is_empty() {
                        ws.gallery_search_changed(cx);
                    }
                    schist_neural::release("face");
                    schist_neural::release("face-embed");
                    if ws.library.index_restored && !ws.library.index_caught_up {
                        ws.library.mark_index_caught_up();
                        cx.notify();
                    }
                })
                .ok();
                return;
            }
            // One task per decode: the executor runs them across its
            // threads, so a batch costs its slowest member — a full
            // HEIC decode plus a classifier pass each, which in single
            // file was slow enough to look stuck on a camera roll.
            let tasks: Vec<_> = batch
                .into_iter()
                .map(|job| {
                    cx.background_executor().spawn(async move {
                        let outcome = load_thumb(&job);
                        (job.key, job.mtime, job.for_index, outcome)
                    })
                })
                .collect();
            let mut results = Vec::with_capacity(tasks.len());
            for task in tasks {
                results.push(task.await);
            }
            let keep = this.update(cx, |ws, cx| {
                ws.library.index_gen += 1;
                let visible_work = results.iter().any(|(_, _, for_index, _)| !for_index);
                let mut new_faces: Vec<PathBuf> = Vec::new();
                for (key, mtime, for_index, outcome) in results {
                    if let Some(score) = outcome.score {
                        ws.library.flagged.insert(key.clone(), is_explicit(score));
                    }
                    if let Some(vector) = outcome.embedding {
                        ws.library.embeddings.insert(key.clone(), Arc::new(vector));
                    }
                    if scan::layout_extension(&key).is_none() {
                        ws.library.apply_loader_metadata(&key, outcome.meta);
                    }
                    if let Some(faces) = outcome.faces {
                        if !faces.is_empty() {
                            new_faces.push(key.clone());
                        }
                        ws.library.faces.insert(key.clone(), faces);
                    }
                    if outcome.needs_heif && ws.library.heif_needed.is_none() {
                        ws.library.heif_needed = Some(key.clone());
                    }
                    // Index passes keep no pixels; the map slot stays
                    // free for a real cell to claim later.
                    if !for_index {
                        let state = match outcome.img {
                            Some(img) => Thumb::Ready(img),
                            None => Thumb::Failed,
                        };
                        ws.library.thumbs.insert(key, (mtime, state));
                    }
                }
                // Faces just found may belong to people already named:
                // put them there, as Picasa filled its albums.
                if !new_faces.is_empty() {
                    ws.library.auto_tag_paths_and_save(&new_faces);
                }
                // The batch may have pushed the map over budget; shed
                // whatever scrolled away longest ago.
                ws.library.evict_thumbs(THUMB_KEEP);
                // A thumbnail someone can see always repaints; pure
                // index batches — milliseconds each off warm caches —
                // repaint at most a few times a second, or the counter
                // in the search box would rebuild the grid per batch.
                let now = std::time::Instant::now();
                let due = ws
                    .library
                    .last_loader_notify
                    .is_none_or(|last| now.duration_since(last).as_millis() >= 250);
                if visible_work || due || ws.library.queue.is_empty() {
                    ws.library.last_loader_notify = Some(now);
                    cx.notify();
                }
            });
            if keep.is_err() {
                return;
            }
        })
        .detach();
    }

    /// Whether the gallery's search box is taking keystrokes — what
    /// flips the key context to text entry so letters reach the box
    /// instead of the tool shortcuts.
    pub fn gallery_search_active(&self) -> bool {
        self.library.open && self.library.search.active
    }

    /// Ask what to call a new bucket — and, optionally, its smart rule
    /// (a query, an area drawn on the dialog's map); it is created on
    /// the dialog's Create, born holding `photos`.
    pub(super) fn gallery_new_bucket(&mut self, photos: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.open_modal(
            Modal::BucketName {
                name: String::new(),
                query: String::new(),
                exclude_query: String::new(),
                photos,
                editing: None,
                cloud: false,
                exclude_nsfw: false,
            },
            cx,
        );
        // The name is what everyone types first; put the keyboard in it.
        self.focus_field("bucket-name", "");
    }

    /// Reopen the bucket dialog on an existing bucket: rename it, give
    /// it a rule, change or remove the one it has.
    pub(super) fn gallery_edit_bucket(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(bucket) = self.library.buckets.get(index) else {
            return;
        };
        let name = bucket.name.clone();
        let query = bucket.query.clone().unwrap_or_default();
        let exclude_query = bucket.exclude_query.clone().unwrap_or_default();
        let area = bucket.area.clone();
        let exclude_nsfw = bucket.exclude_nsfw;
        self.open_modal(
            Modal::BucketName {
                name,
                query,
                exclude_query,
                photos: Vec::new(),
                editing: Some(index),
                cloud: false,
                exclude_nsfw,
            },
            cx,
        );
        // Show the rule being edited: the shared map takes the
        // bucket's boundary (and jumps to it), or clears so a leftover
        // selection from the import dialog cannot pass as this
        // bucket's.
        match area {
            Some((bounds, place)) => self.library.map.jump_to(&place, bounds),
            None => {
                self.library.map.selection = None;
                self.library.map.selection_name = None;
            }
        }
    }

    /// Keep the smart buckets current: whenever the index moved — or a
    /// rule changed — since the last pass, re-score every rule against
    /// the index snapshot in the background. Called from the gallery's
    /// render, so a bucket keeps filling itself as photos are indexed,
    /// imported, or edited.
    pub(super) fn refresh_smart_buckets(&mut self, cx: &mut Context<Self>) {
        if self.library.smart_running || !self.library.buckets.iter().any(|b| b.is_smart()) {
            return;
        }
        // Smart albums read the culling decisions and the People tags
        // too, which move without the index moving: every library save
        // bumps `people_rev`, so it joins the key while an album exists.
        let albums = self.library.buckets.iter().any(|b| b.filter.is_some());
        let facts_rev = if albums { self.library.people_rev } else { 0 };
        let target = (self.library.index_gen, self.library.rule_rev, facts_rev);
        if self.library.smart_synced == Some(target) {
            return;
        }
        self.library.smart_running = true;
        // One job per smart bucket: its slot, the query (with the
        // engine's cached answer when it has one), the area, and the
        // smart album's rules.
        struct SmartRule {
            index: usize,
            query: Option<String>,
            cached: Option<CachedQuery>,
            exclude_query: Option<String>,
            cached_exclude: Option<CachedQuery>,
            area: Option<GeoBounds>,
            filter: Option<smart::RuleGroup>,
        }
        let rules: Vec<SmartRule> = self
            .library
            .buckets
            .iter()
            .enumerate()
            .filter(|(_, b)| b.is_smart())
            .map(|(index, b)| {
                let query = b
                    .query
                    .as_deref()
                    .map(str::trim)
                    .filter(|q| !q.is_empty())
                    .map(|e| e.to_string());
                let cached = query
                    .as_ref()
                    .and_then(|q| self.library.query_cache.get(q).cloned());
                let exclude_query = b
                    .exclude_query
                    .as_deref()
                    .map(str::trim)
                    .filter(|q| !q.is_empty())
                    .map(str::to_string);
                let cached_exclude = exclude_query
                    .as_ref()
                    .and_then(|q| self.library.query_cache.get(q).cloned());
                SmartRule {
                    index,
                    query,
                    cached,
                    exclude_query,
                    cached_exclude,
                    area: b.area.as_ref().map(|(bounds, _)| *bounds),
                    filter: b.filter.clone(),
                }
            })
            .collect();
        let snapshot = self.library.search_snapshot();
        let facts = albums.then(|| self.library.smart_facts());
        let wants_versions = rules.iter().any(|r| {
            r.filter
                .as_ref()
                .is_some_and(|f| f.uses(smart::RuleKind::HasVersions))
        });
        cx.spawn(async move |this, cx| {
            let computed = cx
                .background_executor()
                .spawn(async move {
                    let mut fresh: Vec<(String, CachedQuery)> = Vec::new();
                    let mut out: Vec<(usize, Vec<PathBuf>, bool)> = Vec::new();
                    let facts = facts.map(|mut facts| {
                        if wants_versions {
                            super::library_smart::fill_versions(&mut facts);
                        }
                        facts
                    });
                    let facts_by_path: FxHashMap<&PathBuf, &smart::PhotoFacts> =
                        facts.iter().flatten().map(|f| (&f.path, f)).collect();
                    for SmartRule {
                        index,
                        query,
                        cached,
                        exclude_query,
                        cached_exclude,
                        area,
                        filter,
                    } in rules
                    {
                        let mut resolve = |q: &str, cached: Option<CachedQuery>| {
                            cached.unwrap_or_else(|| {
                                let answer = CachedQuery::for_text(q);
                                fresh.push((q.to_owned(), answer.clone()));
                                answer
                            })
                        };
                        let (mut matched, by_score) = if let Some(query) = &query {
                            let answer = resolve(query, cached);
                            let scores = snapshot.bucket_scores(query, &answer).unwrap_or_default();
                            let ranked = answer.text.is_some() || answer.place.is_some();
                            let paths: Vec<PathBuf> = if ranked {
                                SearchSnapshot::ordered(scores)
                                    .into_iter()
                                    .map(|(p, _)| p.clone())
                                    .collect()
                            } else {
                                scores.into_keys().cloned().collect()
                            };
                            (paths, ranked)
                        } else if filter.is_some() {
                            // A smart album: every photo is a candidate,
                            // and its rules are the clip below.
                            (facts_by_path.keys().map(|p| (*p).clone()).collect(), false)
                        } else {
                            // With no positive query, every indexed photo is a
                            // candidate. An area or negative query clips this set below.
                            (snapshot.paths.as_ref().clone(), false)
                        };
                        if let Some(area) = area {
                            let at: FxHashMap<&PathBuf, (f64, f64)> = snapshot
                                .positions
                                .iter()
                                .map(|(p, pos)| (p, *pos))
                                .collect();
                            matched.retain(|p| {
                                at.get(p)
                                    .is_some_and(|(lat, lon)| area.contains(*lat, *lon))
                            });
                        }
                        if let Some(exclude) = &exclude_query {
                            let answer = resolve(exclude, cached_exclude);
                            if let Some(excluded) = snapshot.bucket_scores(exclude, &answer) {
                                matched.retain(|path| !excluded.contains_key(path));
                            } else {
                                // A negative rule that cannot be evaluated must not leak the
                                // very photos it was created to withhold.
                                matched.clear();
                            }
                        }
                        if let Some(filter) = &filter {
                            matched.retain(|p| {
                                facts_by_path.get(p).is_some_and(|f| filter.matches(f))
                            });
                        }
                        out.push((index, matched, by_score));
                    }
                    (out, fresh)
                })
                .await;
            this.update(cx, |ws, cx| {
                let (out, fresh) = computed;
                for (query, answer) in fresh {
                    if ws.library.query_cache.len() > 512 {
                        ws.library.query_cache.clear();
                    }
                    ws.library.query_cache.insert(query, answer);
                }
                // The rules (or the bucket list) changed underneath
                // the pass: throw it away, the next render re-runs it.
                let mut viewed_refilled = false;
                if ws.library.rule_rev == target.1 {
                    for (index, mut matched, by_score) in out {
                        if !by_score {
                            // Unscored matches show newest first, like
                            // the grid.
                            matched.sort_by(|a, b| {
                                ws.library
                                    .taken
                                    .get(b)
                                    .cmp(&ws.library.taken.get(a))
                                    .then_with(|| a.cmp(b))
                            });
                        }
                        if let Some(bucket) = ws.library.buckets.get_mut(index) {
                            if bucket.matches != matched {
                                bucket.matches = matched;
                                viewed_refilled |= ws.library.bucket_filter == Some(index);
                            }
                        }
                    }
                    ws.library.smart_synced = Some(target);
                }
                ws.library.smart_running = false;
                // A search scoped to this bucket was ranked over what
                // it held before the pass; rank it over what it holds now.
                if viewed_refilled && !ws.library.search.text.trim().is_empty() {
                    ws.gallery_search_changed(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A keystroke for the search box. Returns whether it was taken.
    pub(super) fn gallery_search_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::ui::LineEditKey;
        match self.library.search.key(ev, cx) {
            LineEditKey::Ignored => return false,
            LineEditKey::Changed => self.gallery_search_changed(cx),
            // Enter: the results are already live; it just puts the
            // keyboard back on the shortcuts.
            LineEditKey::Moved | LineEditKey::Submitted => cx.notify(),
        }
        // A key landed in the box: show the caret solid from here.
        self.reset_caret_phase();
        true
    }

    /// An arrow key while the gallery has the keyboard: move the
    /// selection through the photos in display order — left/right by
    /// one, up/down by a visual row, worked out from the grid's real
    /// width since a wrap layout has no rows to ask about.
    pub(super) fn gallery_nav_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.library.search.active {
            return false;
        }
        let columns = {
            let width = f32::from(self.library.grid.bounds.size.width);
            let cell = self.library.thumb_px;
            // p_2 padding both sides, gap_2 between cells.
            (((width - 16.0 + 8.0) / (cell + 8.0)).floor() as isize).max(1)
        };
        if ev.keystroke.key == "space" {
            // Space is the quick look: the lead photo, big, with its
            // faces to name.
            let Some(lead) = self.library.lead_selected().cloned() else {
                return false;
            };
            self.open_viewer(lead, cx);
            return true;
        }
        let step: isize = match ev.keystroke.key.as_str() {
            "left" => -1,
            "right" => 1,
            "up" => -columns,
            "down" => columns,
            _ => return false,
        };
        let flat = self.gallery_flat_order();
        if flat.is_empty() {
            return false;
        }
        let next = match self
            .library
            .lead_selected()
            .and_then(|lead| flat.iter().position(|p| p == lead))
        {
            Some(at) => (at as isize + step).clamp(0, flat.len() as isize - 1) as usize,
            // Nothing selected yet: any arrow lands on the first photo.
            None => 0,
        };
        let lead = flat[next].clone();
        if ev.keystroke.modifiers.shift {
            // Shift+arrow: the range from the anchor to wherever the
            // lead moved, in display order.
            let anchor = self
                .library
                .select_anchor
                .clone()
                .unwrap_or_else(|| lead.clone());
            let a = flat.iter().position(|p| p == &anchor).unwrap_or(next);
            let (lo, hi) = (a.min(next), a.max(next));
            let mut range: Vec<PathBuf> = flat[lo..=hi].to_vec();
            if a > next {
                // The lead must stay last, so arrows keep moving it.
                range.reverse();
            }
            self.library.select_anchor = Some(anchor);
            self.library.selected = range;
        } else {
            self.library.select_single(lead);
        }
        self.library.grid.reveal = true;
        cx.notify();
        true
    }

    /// Every photo the grid is currently showing, in display order —
    /// what arrows walk and Shift-clicks span.
    pub(super) fn gallery_flat_order(&self) -> Vec<PathBuf> {
        super::library_view::gallery_sections(self)
            .into_iter()
            .flat_map(|(_, _, entries)| entries)
            .map(|e| e.path)
            .collect()
    }

    /// Edit, quick look, range selection and batch actions must refer to
    /// the photos still present after the grid's filters change.
    pub(super) fn retain_gallery_selection(&mut self) {
        if self.library.comparison.is_some()
            || self.library.viewer.is_some()
            || self.library.slideshow.is_some()
            || (self.library.selected.is_empty() && self.library.select_anchor.is_none())
        {
            return;
        }
        let visible = self.gallery_flat_order().into_iter().collect();
        self.library.retain_selection(&visible);
    }

    /// Shift-click: select the display-order range from the anchor to
    /// this photo, which becomes the lead.
    pub(super) fn gallery_select_range_to(&mut self, path: PathBuf) {
        let flat = self.gallery_flat_order();
        let anchor = self
            .library
            .select_anchor
            .clone()
            .unwrap_or_else(|| path.clone());
        let (Some(a), Some(b)) = (
            flat.iter().position(|p| p == &anchor),
            flat.iter().position(|p| p == &path),
        ) else {
            self.library.select_single(path);
            return;
        };
        let (lo, hi) = (a.min(b), a.max(b));
        let mut range: Vec<PathBuf> = flat[lo..=hi].to_vec();
        if a > b {
            range.reverse();
        }
        self.library.select_anchor = Some(anchor);
        self.library.selected = range;
    }

    /// Nudge the grid until the keyboard-moved selection is on screen.
    /// Runs per render off the bounds the previous paint recorded, so
    /// it converges a frame after the selection moves.
    pub(super) fn gallery_reveal_tick(&mut self, cx: &mut Context<Self>) {
        if self.library.grid.reveal_tick() {
            cx.notify();
        }
    }

    /// Leave the search: clear the box and show the folders again.
    /// Wired into the always-on Escape path.
    pub(super) fn gallery_search_clear(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.library.open
            || (!self.library.search.active && self.library.search_results.is_none())
        {
            return false;
        }
        self.library.search.clear();
        self.library.search_results = None;
        self.library.search_place = None;
        self.library.search_people.clear();
        self.library.search_scoped = None;
        self.library.search_seq += 1;
        self.retain_gallery_selection();
        cx.notify();
        true
    }

    /// Installation can turn a filename-only query into a visual search
    /// while the gallery is open. Discard answers from the previous mode.
    pub(super) fn search_models_changed(&mut self, cx: &mut Context<Self>) {
        self.library.query_cache.clear();
        self.library.engine_warmed = false;
        self.library.smart_synced = None;
        if self.library.open {
            if schist_neural::embed::ready() {
                self.kick_thumb_loader(cx);
            }
            if !self.library.search.text.trim().is_empty() {
                self.gallery_search_changed(cx);
            }
        }
    }

    /// Re-rank for the current query. The engine is consulted at most
    /// once per string — answered queries come from the cache — and the
    /// index rides into the task as a shared snapshot instead of a
    /// per-keystroke copy of every path and vector. Made while viewing
    /// a bucket, the search is scoped to it: the bucket filters, then
    /// the query ranks what is left.
    pub(super) fn gallery_search_changed(&mut self, cx: &mut Context<Self>) {
        self.library.search_seq += 1;
        let seq = self.library.search_seq;
        let query = self.library.search.text.trim().to_string();
        self.library.search_scoped = self.library.bucket_filter;
        if query.is_empty() {
            self.library.search_results = None;
            self.library.search_place = None;
            self.library.search_people.clear();
            self.retain_gallery_selection();
            cx.notify();
            return;
        }
        self.search_photo_query(query, seq, false, cx);
    }

    /// Shared ranking engine, with independent result ownership for Spotlight.
    pub(super) fn search_photo_query(
        &mut self,
        query: String,
        seq: u64,
        spotlight: bool,
        cx: &mut Context<Self>,
    ) {
        let cached = self.library.query_cache.get(&query).cloned();
        let scope = if spotlight {
            None
        } else {
            self.library.search_scope()
        };
        let snapshot = self.library.search_snapshot();
        // The third reading of the query: who it names. A person's
        // photos are pulled in whole, above anything the towers rank.
        let people_hits = self.library.people_hits(&query);
        cx.spawn(async move |this, cx| {
            let ranked = cx
                .background_executor()
                .spawn(async move {
                    // Two readings of the query, blended: what the
                    // photos look like, and — when it names somewhere
                    // the gazetteer knows — where they were taken.
                    let (fresh, answer) = match cached {
                        Some(answer) => (false, answer),
                        None => (true, CachedQuery::for_text(&query)),
                    };
                    let ranked = snapshot.rank(&query, &answer, &people_hits, scope.as_ref());
                    let place = answer.place.clone();
                    let names: Vec<String> = people_hits.into_iter().map(|(n, _)| n).collect();
                    (ranked, place, names, fresh.then_some((query, answer)))
                })
                .await;
            this.update(cx, |ws, cx| {
                let (ranked, place, names, fresh) = ranked;
                if let Some((query, answer)) = fresh {
                    // Session cache; a typo-storm cannot grow it forever.
                    if ws.library.query_cache.len() > 512 {
                        ws.library.query_cache.clear();
                    }
                    ws.library.query_cache.insert(query, answer);
                }
                // A newer keystroke owns the results now.
                if spotlight {
                    ws.spotlight_photos_ready(seq, ranked, cx);
                } else if ws.library.search_seq == seq {
                    ws.library.search_place = ws.library.matched_place(place.as_ref(), &ranked);
                    ws.library.search_results = Some(ranked);
                    ws.library.search_people = names;
                    ws.retain_gallery_selection();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The search box's ranking, answered on the spot: what the AI
    /// panel's `gallery_search` tool needs, since a tool call is a
    /// question that wants its answer in the reply. Sets the box and
    /// its results too, so the user sees what the agent saw. Blocking
    /// on the text tower — milliseconds once warm, a few seconds the
    /// first time — which a tool call can afford and a keystroke
    /// cannot.
    // Only the AI panel's MCP tools ask; they are compiled out with it.
    #[cfg_attr(sandboxed, allow(dead_code))]
    pub(super) fn gallery_search_now(
        &mut self,
        query: &str,
        cx: &mut Context<Self>,
    ) -> Vec<(PathBuf, f32)> {
        let query = query.trim().to_string();
        self.library.search.text = query.clone();
        self.library.search.cursor = query.len();
        self.library.search_seq += 1;
        self.library.search_scoped = self.library.bucket_filter;
        let scope = self.library.search_scope();
        let answer = match self.library.query_cache.get(&query) {
            Some(answer) => answer.clone(),
            None => {
                let answer = CachedQuery::for_text(&query);
                if self.library.query_cache.len() > 512 {
                    self.library.query_cache.clear();
                }
                self.library
                    .query_cache
                    .insert(query.clone(), answer.clone());
                answer
            }
        };
        let snapshot = self.library.search_snapshot();
        let people_hits = self.library.people_hits(&query);
        let ranked = snapshot.rank(&query, &answer, &people_hits, scope.as_ref());
        self.library.search_place = self.library.matched_place(answer.place.as_ref(), &ranked);
        self.library.search_people = people_hits.into_iter().map(|(n, _)| n).collect();
        self.library.search_results = Some(ranked.clone());
        self.retain_gallery_selection();
        cx.notify();
        ranked
    }

    /// Keep a live search scoped to the bucket on show: when the
    /// viewed bucket changes under a query — a click in the sidebar,
    /// a bucket deleted — re-rank within the new one (or the whole
    /// library). Called from the gallery's render, like the smart
    /// buckets' refresh, so nothing that moves `bucket_filter` has to
    /// remember to.
    pub(super) fn gallery_search_rescope(&mut self, cx: &mut Context<Self>) {
        if self.library.search.text.trim().is_empty()
            || self.library.search_scoped == self.library.bucket_filter
        {
            return;
        }
        self.gallery_search_changed(cx);
    }

    /// Load both towers off the UI thread before the first keystroke
    /// needs them: parsing and optimizing the text model is the slow
    /// part of a first search, and it memoizes.
    pub(super) fn warm_search_engine(&mut self, cx: &mut Context<Self>) {
        if self.library.engine_warmed || !schist_neural::embed::ready() {
            return;
        }
        self.library.engine_warmed = true;
        cx.background_executor()
            .spawn(async move {
                let started = std::time::Instant::now();
                let text = schist_neural::get("embed-text").is_some();
                let image = schist_neural::get("embed-image").is_some();
                log::info!(
                    "gallery: search engine warmed in {:?} (text: {text}, image: {image})",
                    started.elapsed()
                );
            })
            .detach();
    }

    /// Offer the HEIC support download once, when thumbnails have been
    /// failing for want of it. Called from the gallery render, where a
    /// modal can be raised.
    pub(super) fn maybe_offer_heif(&mut self, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.heif_download || self.library.heif_prompted {
            return;
        }
        let Some(path) = self.library.heif_needed.take() else {
            return;
        };
        if schist_codecs_common::heif::managed_library().is_none() {
            return;
        }
        self.library.heif_prompted = true;
        self.open_modal(
            Modal::HeifSupport {
                path,
                original: None,
            },
            cx,
        );
    }

    /// Ask for folders and watch them. Multiple selection: adding a
    /// year's worth of albums should not take a dialog each.
    pub fn gallery_add_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = self.prompt_for_paths(
            gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: true,
                prompt: Some(t("library.import.add_to_gallery").into()),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update_in(cx, |ws, _window, cx| ws.add_gallery_folders(paths, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Watch these folders, and show the gallery with them in it. The
    /// path both the picker and a folder dropped on the window take.
    pub fn add_gallery_folders(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.cloud.follow_upload = None;
        let mut added = 0;
        for path in paths {
            if !self.library.folders.contains(&path) {
                self.library.folders.push(path);
                added += 1;
            }
        }
        if added > 0 || self.library.cloud_home.is_some() {
            self.library.folders.sort();
            self.library.cloud_home = None;
            self.library.save();
        }
        if self.cloud.show {
            self.cloud.show = false;
            self.library.folder_filter = None;
            self.library.bucket_filter = None;
            self.library.person_filter = None;
            self.library.map_view = false;
        }
        self.library.open = true;
        self.library_rescan(cx);
        cx.notify();
    }

    /// Open every image the folders hold as its own tab, up to
    /// [`DROP_OPEN_CAP`] — a dropped camera roll must not become five
    /// thousand tabs. The gallery is the other answer, and the dialog
    /// that offers this offers that first.
    pub fn open_folder_images(&mut self, dirs: Vec<PathBuf>, cx: &mut Context<Self>) {
        let images: Vec<PathBuf> = scan_folders(&dirs, &self.gallery_extensions())
            .into_iter()
            .flat_map(|s| s.entries.into_iter().map(|e| e.path))
            .collect();
        let total = images.len();
        let opening = total.min(DROP_OPEN_CAP);
        for path in images.into_iter().take(DROP_OPEN_CAP) {
            self.load_file(path, cx);
        }
        self.status = if total > opening {
            tf!(
                "library.open_folder.opened_first",
                n = opening,
                total = total
            )
            .into()
        } else {
            tn("library.open_folder.opened", opening as u64).into()
        };
        cx.notify();
    }

    /// Stop watching a folder. The photos and any `.schist` sidecars stay
    /// on disk untouched — this only forgets the folder.
    pub fn gallery_remove_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        self.cloud.follow_upload = None;
        self.library.folders.retain(|f| f != folder);
        if self.library.folder_filter.as_deref() == Some(folder) {
            self.library.folder_filter = None;
        }
        if self.library.folders.is_empty() {
            self.library.cloud_home = None;
            self.library.person_filter = None;
            self.prefer_cloud_gallery();
        }
        self.library.save();
        self.library_rescan(cx);
        cx.notify();
    }

    /// Import from a camera. One source goes straight to the options;
    /// none or several open the picker — "none" gets a dialog too, since
    /// a button that answers with nothing visible reads as broken.
    pub fn gallery_import_camera(&mut self, cx: &mut Context<Self>) {
        if self.library.importing {
            return;
        }

        if self.library.tethered.busy {
            return;
        }
        self.library.import_cloud = self.cloud.show.then(|| CloudImportTarget {
            epoch: self.cloud.epoch,
            scope: self.cloud.query.scope.clone(),
        });
        self.gallery_rescan_cameras(cx);
    }

    /// Rescanning the picker keeps the destination chosen by the Import click.
    pub(super) fn gallery_rescan_cameras(&mut self, cx: &mut Context<Self>) {
        // On iOS the camera is the camera roll, and the system picker is
        // the way to it.
        #[cfg(target_os = "ios")]
        {
            self.import_photos(cx);
            return;
        }
        #[cfg(target_os = "android")]
        {
            self.import_mobile_media(cx);
            return;
        }
        #[allow(unreachable_code)]
        let mut sources: Vec<ImportSource> = camera_sources()
            .into_iter()
            .map(ImportSource::Volume)
            .collect();
        // iPhones and PTP cameras don't mount on macOS; ask
        // ImageCaptureCore what is plugged in.
        #[cfg(target_os = "macos")]
        {
            super::library_icc::start_browsing();
            sources.extend(
                super::library_icc::devices()
                    .into_iter()
                    .map(|(id, name)| ImportSource::Device { id, name }),
            );
        }
        if sources.len() == 1 {
            // Straight to the options (place filter, destination) rather
            // than importing on the spot: the filter is part of the ask.
            self.open_modal(
                Modal::CameraImportOptions {
                    source: sources.remove(0),
                },
                cx,
            );
        } else {
            self.open_modal(Modal::CameraImport { sources }, cx);
        }
    }

    /// Import from a camera to the local gallery or cloud, optionally bounded.
    /// `area` is the drawn (or preset) box and its human name. Only photos whose
    /// EXIF position falls inside it come over.
    pub fn import_camera(
        &mut self,
        source: ImportSource,
        area: Option<(library_geo::GeoBounds, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.library.importing {
            return;
        }
        let label = source_label(&source);
        // A boundary is a sorting instruction, so it names the
        // destination: photos taken in New York land in a New York
        // folder, whatever camera they came off.
        let dest_name = area
            .as_ref()
            .map(|(_, name)| sanitize_folder_name(name))
            .unwrap_or_else(|| label.clone());
        let dest = match self.import_destination(|| {
            let home = std::env::var("HOME")
                .map(PathBuf::from)
                .map_err(|_| anyhow::anyhow!(t("library.import.needs_home")))?;
            Ok(home.join("Pictures/Schist Imports").join(&dest_name))
        }) {
            Ok(dest) => dest,
            Err(error) => {
                self.status = error.to_string().into();
                cx.notify();
                return;
            }
        };
        let local = dest.is_local();
        self.library.importing = true;
        self.status = match &area {
            Some((_, name)) => tf!(
                "library.import.importing_in_place",
                place = name,
                source = label
            )
            .into(),
            None => tf!("library.import.importing_from", source = label).into(),
        };
        // Local imports join the gallery as files arrive. Cloud imports stay
        // in staging until the uploader takes ownership of the originals.
        self.watch_import_destination(&dest);
        cx.notify();
        match source {
            ImportSource::Volume(volume) => self.import_volume(volume, dest, area, cx),
            #[cfg(target_os = "macos")]
            ImportSource::Device { id, name } => self.import_device(id, name, dest, area, cx),
            #[cfg(not(target_os = "macos"))]
            ImportSource::Device { .. } => {
                // Never constructed off macOS; the arm exists for the
                // exhaustiveness check.
                self.library.importing = false;
                self.status = t("library.import.device_macos_only").into();
            }
        }
        // While the import runs, keep rescanning the watched folders so
        // each arriving photo shows up within a moment of landing.
        if local && self.library.importing {
            cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1500))
                    .await;
                let live = this.update(cx, |ws, cx| {
                    if !ws.library.importing {
                        return false;
                    }
                    ws.library_rescan(cx);
                    true
                });
                if !live.unwrap_or(false) {
                    break;
                }
            })
            .detach();
        }
    }

    /// A mounted DCIM volume: plain file copies on a background thread.
    fn import_volume(
        &mut self,
        source: PathBuf,
        dest: ImportDestination,
        area: Option<(library_geo::GeoBounds, String)>,
        cx: &mut Context<Self>,
    ) {
        let exts = self.gallery_extensions();
        let copy_dest = dest.clone();
        let bounds = area.as_ref().map(|(b, _)| *b);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let ready = |path| copy_dest.ready(path);
                    copy_dcim(
                        &source,
                        copy_dest.path(),
                        &exts,
                        bounds,
                        (!copy_dest.is_local()).then_some(&ready),
                    )
                })
                .await;
            this.update(cx, |ws, cx| {
                ws.library.importing = false;
                match result {
                    Ok((copied, filtered)) => {
                        ws.finish_camera_import(dest, copied, filtered, 0, area, cx)
                    }
                    Err(err) => {
                        log::error!("camera import failed: {err:#}");
                        dest.abort(err.to_string());
                        ws.status = tf!("library.import.failed", error = err).into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// An ImageCaptureCore device (an iPhone, a PTP camera): downloads
    /// run through the main-thread delegate; this side polls for
    /// progress and finishes the bookkeeping when the delegate is done.
    #[cfg(target_os = "macos")]
    fn import_device(
        &mut self,
        id: u64,
        name: String,
        dest: ImportDestination,
        area: Option<(library_geo::GeoBounds, String)>,
        cx: &mut Context<Self>,
    ) {
        use super::library_icc;
        // The filter runs per downloaded file, on the file itself: a
        // device gives no way to read EXIF without downloading, so a
        // declined photo is downloaded, inspected and removed.
        let keep = area.as_ref().map(|(bounds, _)| {
            let bounds = *bounds;
            Box::new(move |path: &Path| {
                photo_gps(path).is_some_and(|(lat, lon)| bounds.contains(lat, lon))
            }) as library_icc::KeepFilter
        });
        if let Err(err) = library_icc::begin_import(id, dest.clone(), keep) {
            self.library.importing = false;
            dest.abort(err.clone());
            self.report_device_failure(id, name, area, err, cx);
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(400))
                .await;
            let finished = this.update(cx, |ws, cx| {
                let Some(status) = library_icc::poll_import() else {
                    ws.library.importing = false;
                    return true;
                };
                if let Some(result) = status.finished {
                    library_icc::finish_import();
                    ws.library.importing = false;
                    match result {
                        Ok((copied, filtered, failed)) => {
                            ws.finish_camera_import(
                                dest.clone(),
                                copied,
                                filtered,
                                failed,
                                area.clone(),
                                cx,
                            );
                        }
                        Err(err) => {
                            dest.abort(err.clone());
                            ws.report_device_failure(id, name.clone(), area.clone(), err, cx);
                        }
                    }
                    cx.notify();
                    return true;
                }
                ws.status = if status.locked {
                    tf!("library.import.locked", name = name).into()
                } else {
                    match status.total {
                        None => tf!("library.import.reading_catalog", name = name).into(),
                        Some(total) => tf!(
                            "library.import.progress_from",
                            n = (status.done + 1).min(total.max(1)),
                            total = total,
                            name = name
                        )
                        .into(),
                    }
                };
                cx.notify();
                false
            });
            if finished.unwrap_or(true) {
                break;
            }
        })
        .detach();
    }

    /// Import from the photo library through the system picker: what the
    /// user picks is copied, as the original files, into the app's own
    /// Photos folder, which joins the gallery. iOS only; there is no
    /// path into the camera roll but this.
    #[cfg(target_os = "ios")]
    fn import_photos(&mut self, cx: &mut Context<Self>) {
        use super::library_photos;
        let dest = match self.import_destination(|| {
            let home = std::env::var("HOME")
                .map(PathBuf::from)
                .map_err(|_| anyhow::anyhow!(t("library.import.needs_home")))?;
            Ok(home.join("Documents/Photos"))
        }) {
            Ok(dest) => dest,
            Err(error) => {
                self.status = error.to_string().into();
                cx.notify();
                return;
            }
        };
        if let Err(err) = library_photos::begin_import(dest.clone()) {
            dest.abort(err.clone());
            self.status = tf!("library.import.photos_open_failed", error = err).into();
            cx.notify();
            return;
        }
        self.library.importing = true;
        self.status = t("library.import.choose_photos").into();
        self.watch_import_destination(&dest);
        cx.notify();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
            let finished = this.update(cx, |ws, cx| {
                let Some(status) = library_photos::poll_import() else {
                    ws.library.importing = false;
                    return true;
                };
                if let Some((copied, failed)) = status.finished {
                    library_photos::finish_import();
                    ws.library.importing = false;
                    ws.finish_camera_import(dest.clone(), copied, 0, failed, None, cx);
                    cx.notify();
                    return true;
                }
                if let Some(total) = status.total {
                    ws.status = tf!(
                        "library.import.progress",
                        n = (status.done + 1).min(total.max(1)),
                        total = total
                    )
                    .into();
                    if dest.is_local() {
                        ws.library_rescan(cx);
                    }
                }
                cx.notify();
                false
            });
            if finished.unwrap_or(true) {
                break;
            }
        })
        .detach();
    }

    /// A device import that could not finish gets a dialog, not a line
    /// of tray text — "Please unlock the iPhone" read as furniture down
    /// there — and the dialog can retry with the same boundary.
    #[cfg(target_os = "macos")]
    fn report_device_failure(
        &mut self,
        id: u64,
        name: String,
        area: Option<(library_geo::GeoBounds, String)>,
        message: String,
        cx: &mut Context<Self>,
    ) {
        log::error!("camera import failed: {message}");
        self.status = tf!("library.import.from_failed", name = name).into();
        self.open_modal(
            Modal::CameraImportFailed {
                source: ImportSource::Device { id, name },
                area,
                message,
            },
            cx,
        );
    }

    /// Shared tail of every camera import: watch the destination, tell
    /// the user what happened, show the result.
    pub(super) fn finish_camera_import(
        &mut self,
        dest: ImportDestination,
        copied: usize,
        filtered: usize,
        failed: usize,
        area: Option<(library_geo::GeoBounds, String)>,
        cx: &mut Context<Self>,
    ) {
        if !dest.is_local() {
            dest.finish(failed);
            return;
        }
        let dest = dest.path().to_path_buf();
        if !self.library.folders.contains(&dest) {
            self.library.folders.push(dest.clone());
            self.library.folders.sort();
            self.library.save();
        }
        let mut message = match area {
            Some((_, name)) => schist_i18n::tn!(
                "library.import.done_in_place",
                copied as u64,
                place = name,
                dest = dest.display(),
                filtered = filtered
            ),
            None => schist_i18n::tn!(
                "library.import.done",
                copied as u64,
                dest = crate::ui::shown_path(&dest)
            ),
        };
        if failed > 0 {
            message.push_str(" — ");
            message.push_str(&tn("library.import.n_failed", failed as u64));
        }
        self.status = message.into();
        self.library.open = true;
        self.library_rescan(cx);
    }

    /// Open a gallery photo for editing. The PSD sidecar is what opens
    /// when one exists — that is where the layers of the last edit live —
    /// and either way the document saves to the sidecar, never over the
    /// original.
    pub fn open_from_gallery(&mut self, original: PathBuf, cx: &mut Context<Self>) {
        self.open_gallery_photo(original, GalleryTarget::Photo, cx);
    }

    pub(super) fn open_gallery_photo(
        &mut self,
        original: PathBuf,
        target: GalleryTarget,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        if schist_gallery::scan::layout_extension(&original).is_some() {
            self.load_file(original, cx);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if schist_gallery::is_video(&original) {
            self.open_video(original, cx);
            return;
        }
        if let Some(id) = self
            .library
            .edit_backings
            .iter()
            .find_map(|(id, path)| (path == &original).then_some(*id))
        {
            if self.reopen_gallery_document(id, target, cx) {
                return;
            }
        }
        let Some(psd) = backing_psd(&original) else {
            return;
        };
        let file = if psd.exists() { psd } else { original.clone() };
        self.load_asset(file, Some(GalleryOpen { original, target }), cx);
    }

    /// The original travels with the async request. A failed load, or a
    /// concurrent File > Open of the same bytes, cannot claim its sidecar.
    pub(super) fn finish_load_bookkeeping(
        &mut self,
        loaded: &Path,
        original: Option<GalleryOpen>,
        cx: &mut Context<Self>,
    ) {
        let Some(GalleryOpen { original, target }) = original else {
            self.note_recent(loaded);
            return;
        };
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        // ⌘S goes to the sidecar from the first save, and the title stays
        // the photo's own name rather than the sidecar's.
        doc.path = backing_psd(&original);
        doc.title = schist_gallery::variants::display_name(&original);
        self.library.edit_backings.insert(doc.id, original);
        self.enter_gallery_editor(target, true, cx);
    }

    /// Before a save lands on a gallery sidecar: make sure its hidden
    /// directory exists, and copy the previous sidecar into `versions/`
    /// so every save is a version, automatically.
    pub(super) fn pre_save_backing(&mut self, path: &Path) -> std::io::Result<()> {
        let backed = self
            .doc
            .as_ref()
            .and_then(|d| self.library.edit_backings.get(&d.id))
            .and_then(|original| backing_psd(original))
            .is_some_and(|psd| psd == path);
        if !backed {
            return Ok(());
        }
        if schist_gallery::variants::original(path).is_some()
            && !schist_gallery::variants::active(path)
        {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        super::library_ops::keep_sidecar_version(path)
    }

    /// After a save landed on a gallery sidecar: drop the photo's cached
    /// thumbnail so the gallery shows the edit, and mark it edited.
    /// Returns whether the path was a sidecar (which stays out of the
    /// recents — the original is what the user thinks of as the file).
    pub(super) fn post_save_backing(&mut self, path: &Path) -> bool {
        let original = self
            .doc
            .as_ref()
            .and_then(|d| self.library.edit_backings.get(&d.id))
            .filter(|original| backing_psd(original).as_deref() == Some(path))
            .cloned();
        let Some(original) = original else {
            return false;
        };
        self.library.thumbs.remove(&original);
        let mtime = if schist_gallery::variants::original(path).is_some() {
            schist_gallery::variants::revision(path)
        } else {
            mtime_secs(path)
        };
        for section in &mut self.library.sections {
            for entry in &mut section.entries {
                if entry.path == original {
                    entry.edited = true;
                    entry.mtime = mtime;
                }
            }
        }
        if let Some(entry) = self.library.by_path.get_mut(&original) {
            entry.edited = true;
            entry.mtime = mtime;
        }
        self.library.index_gen += 1;
        true
    }

    /// Forget the gallery backing of a closed document.
    pub(super) fn forget_backing(&mut self, id: schist_core::DocumentId) {
        self.library.edit_backings.remove(&id);
    }

    /// Record a file in the recents list, newest first.
    pub(super) fn note_recent(&mut self, path: &Path) {
        self.library.recents.retain(|p| p != path);
        self.library.recents.insert(0, path.to_path_buf());
        self.library.recents.truncate(RECENTS_KEPT);
        self.library.save();
    }

    /// Open the map-filter dialog, seeded with the active filter so
    /// editing starts from what is on.
    pub fn open_map_filter(&mut self, cx: &mut Context<Self>) {
        if self.cloud.show {
            let bounds = self.cloud.query.filters.bounds.as_ref().map(|b| GeoBounds {
                south: b.south,
                north: b.north,
                west: b.west,
                east: b.east,
            });
            self.library.map.selection = bounds;
            self.library.map.selection_name = None;
            if let Some(bounds) = bounds {
                self.library.map.center = bounds.center();
            }
            self.open_modal(Modal::MapFilter, cx);
            return;
        }
        self.library.map.selection = self.library.map_filter;
        self.library.map.selection_name = self.library.map_filter_name.clone();
        if let Some(bounds) = self.library.map_filter {
            self.library.map.center = bounds.center();
        }
        self.open_modal(Modal::MapFilter, cx);
    }

    /// Make the drawn boundary the gallery's filter (or clear it, when
    /// nothing is drawn), and remember it.
    pub fn apply_map_filter(&mut self, cx: &mut Context<Self>) {
        if self.cloud.show {
            self.cloud.query.filters.bounds =
                self.library.map.selection.map(|b| schist_cloud::Bounds {
                    south: b.south,
                    north: b.north,
                    west: b.west,
                    east: b.east,
                });
            self.cloud.query.offset = 0;
            self.cloud_watch_assets(true);
            self.close_modal(cx);
            cx.notify();
            return;
        }
        self.library.map_filter = self.library.map.selection;
        self.library.map_filter_name = self
            .library
            .map_filter
            .and(self.library.map.selection_name.clone());
        self.retain_gallery_selection();
        self.close_modal(cx);
        cx.notify();
    }

    /// Turn the map filter off. The boundary stays drawn on the map, so
    /// turning it back on is one Apply away.
    pub fn clear_map_filter(&mut self, cx: &mut Context<Self>) {
        if self.cloud.show {
            self.cloud.query.filters.bounds = None;
            self.cloud.query.offset = 0;
            self.cloud_watch_assets(true);
            cx.notify();
            return;
        }
        self.library.map_filter = None;
        self.library.map_filter_name = None;
        cx.notify();
    }

    /// Regroup the grid and remember the choice.
    pub fn set_gallery_group(&mut self, group: GroupBy, cx: &mut Context<Self>) {
        self.library.group_by = group;
        self.library.save();
        if self.cloud.show {
            self.cloud.query.offset = 0;
            self.cloud.query.sort = self.cloud_sort();
            self.cloud_watch_assets(true);
        }
        cx.notify();
    }

    /// Grow or shrink the cells by a wheel's travel: a fifth of a
    /// pixel of cell per pixel of wheel, so a mouse notch (three lines
    /// on X11) is a visible 24 px step — seven notches span the range —
    /// and a trackpad flick a smooth glide. Up is bigger, as on the map.
    pub fn nudge_gallery_thumb_px(&mut self, wheel_dy: f32) {
        let value = self.library.thumb_px + wheel_dy * 0.2;
        self.set_gallery_thumb_px(value);
    }

    /// Set the tray slider's cell size.
    pub fn set_gallery_thumb_px(&mut self, value: f32) {
        self.library.thumb_px = value.clamp(80.0, 240.0);
        self.library.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_index_saves_keep_the_latest_metadata_and_retry_failures() {
        let mut library = library_with(&["/p/a.jpg"]);
        let rows = |library: &mut Library, city: &str| {
            library
                .places
                .insert(PathBuf::from("/p/a.jpg"), Some(city.into()));
            library.collect_index_rows()
        };
        let mut saves = IndexSaves::default();
        assert!(saves.request(1, rows(&mut library, "Berlin")).is_some());
        assert!(saves.request(2, rows(&mut library, "London")).is_none());
        assert!(saves.request(3, rows(&mut library, "Paris")).is_none());
        let newest = saves.finish(false).unwrap();
        assert_eq!(newest[0].place.as_ref().unwrap().as_deref(), Some("Paris"));
        assert_eq!(saves.generation, 3);
        assert!(saves.finish(false).is_none());
        assert_eq!(saves.generation, 0);
        assert!(saves.request(3, newest).is_some());
        assert!(saves.finish(true).is_none());
        assert_eq!(saves.generation, 3);
    }

    #[test]
    fn the_index_snapshot_round_trips_every_field_shape() {
        // Each Option layer matters: gps Some(None) is "probed, no
        // position", which saves a re-probe on every future launch.
        let rows = vec![
            IndexRow {
                path: PathBuf::from("/p/full.jpg"),
                mtime: 7,
                embed: Some(Arc::new(vec![0.25f32, -1.0, 3.5])),
                gps: Some(Some((40.7, -74.0))),
                taken: Some("2026-09-01 12:00:00".into()),
                place: Some(Some("New York City".into())),
                flagged: Some(true),
                faces: None,
                digest: None,
            },
            IndexRow {
                path: PathBuf::from("/p/bare.jpg"),
                mtime: 9,
                embed: None,
                gps: Some(None),
                taken: None,
                place: Some(None),
                flagged: Some(false),
                faces: None,
                digest: None,
            },
        ];
        let dir = std::env::temp_dir().join(format!("schist-idx-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("index.v1");
        write_index_snapshot_to(&file, &rows).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let back = parse_index_snapshot(&bytes).expect("parses");
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].path, rows[0].path);
        assert_eq!(back[0].mtime, 7);
        assert_eq!(back[0].embed.as_deref(), Some(&vec![0.25f32, -1.0, 3.5]));
        assert_eq!(back[0].gps, Some(Some((40.7, -74.0))));
        assert_eq!(back[0].taken.as_deref(), Some("2026-09-01 12:00:00"));
        assert_eq!(back[0].place, Some(Some("New York City".into())));
        assert_eq!(back[0].flagged, Some(true));
        assert_eq!(back[1].gps, Some(None));
        assert_eq!(back[1].place, Some(None));
        assert_eq!(back[1].flagged, Some(false));
        assert_eq!(back[1].embed, None);
        // A torn file is a miss, not a crash.
        assert!(parse_index_snapshot(&bytes[..bytes.len() - 3]).is_none());
        assert!(parse_index_snapshot(b"not an index").is_none());
    }

    fn library_with(photos: &[&str]) -> Library {
        let mut lib = Library::load();
        lib.people.clear();
        lib.culling.clear();
        lib.ignored_faces.clear();
        lib.buckets.clear();
        lib.denied_faces.clear();
        lib.summary_seed = None;
        lib.index_restored = true;
        lib.index_caught_up = true;
        lib.set_sections(vec![Section {
            dir: PathBuf::from("/p"),
            entries: photos
                .iter()
                .map(|p| Entry {
                    path: PathBuf::from(p),
                    mtime: 1,
                    edited: false,
                })
                .collect(),
        }]);
        lib
    }

    #[test]
    fn gallery_groups_images_designs_and_movies_together() {
        let paths = [
            "/p/sky.jpg",
            "/p/sky.psd",
            "/p/book.INDD",
            "/p/copy.idml",
            "/p/clip.mov",
        ];
        let mut lib = library_with(&paths);
        lib.group_by = GroupBy::Folder;
        let groups = lib.grouped();
        assert_eq!(groups.len(), 1);
        let entries = &groups[0].2;
        assert_eq!(entries.len(), paths.len());
        for path in paths {
            assert!(entries.iter().any(|entry| entry.path == Path::new(path)));
        }
    }

    #[test]
    fn gallery_designs_have_nonempty_page_previews() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        for file in [
            "indd/proof/proof.indd",
            "indd/psu-academic-2/psu-academic-2.indd",
            "indd/psu-literary/psu-literary.indd",
            "idml/multipage.idml",
            "idml/shapes.idml",
        ] {
            let preview = media_preview(&fixtures.join(file), THUMB_EDGE).unwrap();
            assert_eq!(
                matches!(preview.source, schist_preview::Source::Embedded),
                file.ends_with(".indd")
            );
            assert_eq!(preview.width.max(preview.height), THUMB_EDGE, "{file}");
            assert!(
                preview
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[..3].iter().any(|c| *c < 220)),
                "blank cover for {file}"
            );
        }
        assert!(
            crate::design::gallery_cover(std::io::Cursor::new(b"broken"), THUMB_EDGE).is_none()
        );
    }

    #[test]
    fn visible_designs_queue_once_per_revision() {
        let mut lib = library_with(&["/p/article.INDD"]);
        let mut entry = lib.entry_of(Path::new("/p/article.INDD")).unwrap().clone();
        assert!(lib.note_visible(&entry));
        assert!(!lib.note_visible(&entry));
        assert!(!lib.queue.last().unwrap().for_index);
        entry.mtime += 1;
        assert!(lib.note_visible(&entry));
    }

    #[test]
    fn layouts_are_visible_but_do_not_count_toward_photo_indexing() {
        let lib = library_with(&["/p/a.jpg", "/p/article.INDD", "/p/copy.idml"]);
        assert_eq!(lib.photo_count(), 3);
        assert_eq!(lib.index_progress(), (0, 1));
        assert_eq!(lib.faces_progress(), (0, 1));
    }

    #[test]
    fn culling_filters_grouping_counts_and_people_and_survives_a_rescan() {
        use schist_gallery::culling::{self, CullEdit, CullFlag};
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg"]);
        let paths = [PathBuf::from("/p/a.jpg")];
        culling::edit(&mut lib.culling, &paths, CullEdit::Rating(4));
        culling::edit(&mut lib.culling, &paths, CullEdit::Flag(CullFlag::Pick));
        lib.faces
            .insert(paths[0].clone(), vec![found(face_at(0.1), None)]);
        assert_eq!(lib.people_summary().unnamed_faces, 1);
        lib.culling_filter.minimum_rating = 5;
        assert_eq!(lib.people_summary().unnamed_faces, 0);
        assert_eq!(lib.photo_count(), 0);
        for group in [GroupBy::Folder, GroupBy::Date, GroupBy::Place] {
            lib.group_by = group;
            // Folder grouping retains section headers; the view drops empty
            // sections. Every grouping must exclude the filtered photos.
            assert!(lib
                .grouped()
                .iter()
                .all(|(_, _, entries)| entries.is_empty()));
        }
        lib.culling_filter.minimum_rating = 4;
        lib.culling_filter.flag = Some(CullFlag::Pick);
        assert_eq!(lib.photo_count(), 1);
        let sections = lib.sections.clone();
        lib.set_sections(Vec::new());
        lib.set_sections(sections);
        assert_eq!(lib.culling_of(&paths[0]).rating, 4);
        assert_eq!(
            lib.grouped().iter().map(|(_, _, e)| e.len()).sum::<usize>(),
            1
        );
        culling::edit(&mut lib.culling, &paths, CullEdit::Flag(CullFlag::Reject));
        lib.culling_changed();
        assert_eq!(lib.people_summary().unnamed_faces, 0);
        assert_eq!(lib.photo_count(), 0);
    }

    /// What a smart album holds right now, worked out the way the
    /// background pass does it for an album without a query or area.
    fn album_matches(lib: &Library, rules: &smart::RuleGroup) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = lib
            .smart_facts()
            .into_iter()
            .filter(|f| rules.matches(f))
            .map(|f| f.path)
            .collect();
        out.sort();
        out
    }

    #[test]
    fn smart_albums_read_the_index_and_follow_the_library_as_it_changes() {
        use schist_gallery::culling::{self, CullEdit};
        use smart::{Compare, Match, Rule, RuleGroup};
        let (a, b) = (PathBuf::from("/p/a.jpg"), PathBuf::from("/p/b.cr3"));
        let mut lib = library_with(&["/p/a.jpg", "/p/b.cr3"]);
        let best = RuleGroup {
            matching: Match::All,
            rules: vec![Rule::Rating {
                compare: Compare::AtLeast,
                stars: 4,
            }],
        };
        assert!(album_matches(&lib, &best).is_empty());
        // A decision is a library change: the key the pass is keyed by
        // moves, and the album takes the photo in.
        let rev = lib.people_rev;
        culling::edit(
            &mut lib.culling,
            std::slice::from_ref(&a),
            CullEdit::Rating(5),
        );
        lib.culling_changed();
        assert_ne!(lib.people_rev, rev);
        assert_eq!(album_matches(&lib, &best), vec![a.clone()]);
        // The metadata pass brings the camera, lens and keywords.
        lib.apply_metadata_rows(vec![
            (
                a.clone(),
                PhotoMeta {
                    camera: Some("Canon EOS R5".into()),
                    keywords: vec!["Beach".into()],
                    ..Default::default()
                },
                "beach".into(),
            ),
            (
                b.clone(),
                PhotoMeta {
                    gps: Some((51.5, -0.12)),
                    place: Some("London".into()),
                    lens: Some("RF 50mm".into()),
                    ..Default::default()
                },
                String::new(),
            ),
        ]);
        let any = |rules: Vec<Rule>| RuleGroup {
            matching: Match::Any,
            rules,
        };
        assert_eq!(
            album_matches(
                &lib,
                &any(vec![Rule::Camera {
                    text: "canon".into()
                }])
            ),
            vec![a.clone()]
        );
        assert_eq!(
            album_matches(
                &lib,
                &any(vec![Rule::Keyword {
                    text: "beach".into()
                }])
            ),
            vec![a.clone()]
        );
        assert_eq!(
            album_matches(&lib, &any(vec![Rule::HasLocation { yes: true }])),
            vec![b.clone()]
        );
        assert_eq!(
            album_matches(
                &lib,
                &any(vec![Rule::Place {
                    text: "lond".into()
                }])
            ),
            vec![b.clone()]
        );
        assert_eq!(
            album_matches(
                &lib,
                &any(vec![Rule::FileType {
                    file: smart::FileKind::Raw
                }])
            ),
            vec![b.clone()]
        );
        // People: a name given in the viewer is a rule's answer.
        lib.faces.insert(b.clone(), vec![found(face_at(0.2), None)]);
        lib.tag_face(&b, face_at(0.2), "Ann");
        assert_eq!(
            album_matches(&lib, &any(vec![Rule::Person { name: "ann".into() }])),
            vec![b.clone()]
        );
        // A rescan that finds a new photo brings it into a matching album.
        let mut sections = lib.sections.clone();
        sections[0].entries.push(Entry {
            path: PathBuf::from("/p/c.jpg"),
            mtime: 1,
            edited: true,
        });
        lib.set_sections(sections);
        assert_eq!(
            album_matches(&lib, &any(vec![Rule::Edited { yes: true }])),
            vec![PathBuf::from("/p/c.jpg")]
        );
        // Rules persist with the bucket, and changing them invalidates
        // the matches the last pass made.
        let index = lib.add_bucket("Best".into());
        lib.buckets[index].matches = vec![a.clone()];
        let rule_rev = lib.rule_rev;
        lib.set_bucket_filter(index, Some(best.clone()));
        assert!(lib.buckets[index].is_album() && lib.buckets[index].is_smart());
        assert!(lib.buckets[index].matches.is_empty());
        assert_ne!(lib.rule_rev, rule_rev);
        let rule_rev = lib.rule_rev;
        lib.set_bucket_filter(index, Some(best));
        assert_eq!(lib.rule_rev, rule_rev, "the same rules are no change");
    }

    fn face_at(x: f32) -> FaceRect {
        FaceRect {
            x,
            y: 0.2,
            w: 0.2,
            h: 0.2,
        }
    }

    fn found(rect: FaceRect, embed: Option<Vec<f32>>) -> DetectedFace {
        DetectedFace { rect, embed }
    }

    #[test]
    fn skipped_and_hidden_people_are_distinct_and_reversible() {
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg"]);
        let a = Path::new("/p/a.jpg");
        let b = Path::new("/p/b.jpg");
        for path in [a, b] {
            lib.faces
                .insert(path.to_path_buf(), vec![found(face_at(0.1), None)]);
        }
        lib.leave_unnamed(a, face_at(0.1), false);
        assert_eq!(lib.unnamed_face_count(), 1);
        assert!(lib.passes_map(a));
        lib.leave_unnamed(b, face_at(0.1), true);
        assert_eq!(lib.people.len(), 2);
        assert!(lib.passes_map(a) && !lib.passes_map(b));
        assert_eq!(lib.person_photos(1).len(), 1);
        lib.rename_person(1, "Sam");
        assert!(!lib.passes_map(b));
        lib.set_hidden(1, false);
        assert!(lib.passes_map(b));
        lib.delete_person(0);
        assert_eq!(lib.unnamed_face_count(), 1);
    }

    #[test]
    fn naming_a_face_makes_a_person_and_a_face_has_one_name_at_a_time() {
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg"]);
        let a = Path::new("/p/a.jpg");
        lib.faces.insert(
            a.to_path_buf(),
            vec![found(face_at(0.1), None), found(face_at(0.6), None)],
        );
        assert_eq!(lib.unnamed_face_count(), 2);
        let (ann, followed) = lib.tag_face(a, face_at(0.1), "Ann").expect("named");
        assert_eq!(lib.people[ann].name, "Ann");
        assert_eq!(followed, 0, "no vectors, nothing to learn from");
        assert_eq!(lib.unnamed_face_count(), 1);
        assert_eq!(
            lib.tag_face(a, face_at(0.1), "   "),
            None,
            "blank names are nothing"
        );
        // A box drawn a hair off the detection is the same face, and
        // renaming it moves it: Ann is left with no faces and goes.
        let (bob, _) = lib.tag_face(a, face_at(0.11), "bob").expect("named");
        assert_eq!(lib.people.len(), 1);
        assert_eq!(lib.people[bob].name, "bob");
        // The tag comes first, then the unclaimed detection.
        let views = lib.faces_in(a);
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].person, Some(bob));
        assert!(views[0].detected);
        assert_eq!(views[1].person, None);
        assert_eq!(lib.names_in(a), vec!["bob".to_string()]);
        // Waving the other away stops it being offered.
        lib.ignore_face(a, face_at(0.6));
        assert_eq!(lib.faces_in(a).len(), 1);
        assert_eq!(lib.unnamed_face_count(), 0);
        // Naming an ignored face un-ignores it; names match any case.
        lib.tag_face(a, face_at(0.6), "BOB");
        assert!(lib.ignored_faces.is_empty());
        assert_eq!(lib.people.len(), 1);
        assert_eq!(lib.people[0].faces.len(), 2);
        assert_eq!(lib.person_photos(0).len(), 1, "one photo, two faces");
        lib.untag_face(a, &face_at(0.6));
        assert_eq!(lib.people[0].faces.len(), 1);
    }

    #[test]
    fn renaming_to_an_existing_name_merges_and_the_filter_follows() {
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg"]);
        lib.tag_face(Path::new("/p/a.jpg"), face_at(0.1), "Ann");
        lib.tag_face(Path::new("/p/b.jpg"), face_at(0.1), "Annie");
        lib.person_filter = Some(PersonFilter::Person(1));
        lib.rename_person(1, "ann");
        assert_eq!(lib.people.len(), 1);
        assert_eq!(lib.people[0].faces.len(), 2);
        assert_eq!(lib.person_filter, Some(PersonFilter::Person(0)));
        let groups = lib.grouped();
        assert_eq!(groups[0].0, tf!("library.group.person", name = "Ann"));
        assert_eq!(groups[0].2.len(), 2);
        lib.rename_person(0, "Ann Example");
        assert_eq!(lib.people[0].name, "Ann Example");
        lib.delete_person(0);
        assert!(lib.people.is_empty());
        assert_eq!(lib.person_filter, None);
    }

    #[test]
    fn the_unnamed_album_and_a_name_search_read_the_same_tags() {
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg", "/p/c.jpg"]);
        lib.faces
            .insert("/p/a.jpg".into(), vec![found(face_at(0.1), None)]);
        lib.faces
            .insert("/p/b.jpg".into(), vec![found(face_at(0.1), None)]);
        lib.faces.insert("/p/c.jpg".into(), Vec::new());
        lib.person_filter = Some(PersonFilter::Unnamed);
        assert_eq!(lib.grouped()[0].2.len(), 2);
        lib.tag_face(Path::new("/p/a.jpg"), face_at(0.1), "Ann Example");
        assert_eq!(lib.grouped()[0].2.len(), 1);
        let hits = lib.people_hits("ann");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1, vec![PathBuf::from("/p/a.jpg")]);
        assert!(lib.people_hits("beach").is_empty());
        assert_eq!(lib.names_starting("an").len(), 1);
        assert_eq!(lib.names_starting("").len(), 1);
        assert!(lib.names_starting("zed").is_empty());
        assert_eq!(lib.faces_progress(), (3, 3));
    }

    #[test]
    fn a_recognised_face_is_suggested_from_the_named_ones() {
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg"]);
        lib.faces.insert(
            "/p/a.jpg".into(),
            vec![found(face_at(0.1), Some(vec![1.0, 0.0]))],
        );
        lib.faces.insert(
            "/p/b.jpg".into(),
            vec![
                found(face_at(0.1), Some(vec![0.9, 0.436])),
                found(face_at(0.6), Some(vec![0.0, -1.0])),
            ],
        );
        // Nobody named yet: nothing to suggest.
        assert!(lib
            .faces_in(Path::new("/p/b.jpg"))
            .iter()
            .all(|f| f.suggestion.is_none()));
        lib.tag_face(Path::new("/p/a.jpg"), face_at(0.1), "Ann");
        // The close match (cosine 0.9) was taken outright as an automatic
        // tag; the face at 0.6 points the other way and is nobody's.
        let views = lib.faces_in(Path::new("/p/b.jpg"));
        assert_eq!(views[0].person, Some(0));
        assert!(views[0].auto);
        assert_eq!(views[1].person, None);
        assert_eq!(views[1].suggestion, None);
        // A face learned by hand joins the detections and the centroid.
        lib.learn_face(Path::new("/p/b.jpg"), face_at(0.6), vec![0.0, -1.0]);
        lib.tag_face(Path::new("/p/b.jpg"), face_at(0.6), "Bob");
        let views = lib.faces_in(Path::new("/p/b.jpg"));
        assert_eq!(views.iter().filter(|v| v.person.is_some()).count(), 2);
        assert!(lib
            .detected_faces(Path::new("/p/b.jpg"))
            .is_some_and(|f| f.len() == 2));
    }

    #[test]
    fn a_recorded_embedding_failure_is_settled_and_never_a_vector() {
        let tried = found(face_at(0.1), Some(Vec::new()));
        assert!(tried.embedded());
        assert_eq!(tried.vector(), None);
        let owed = found(face_at(0.1), None);
        assert!(!owed.embedded());
        // A photo whose faces all had their turn is never re-queued,
        // whatever the recogniser's state; one still owed is — while a
        // recogniser is here to pay it.
        assert!(faces_settled(Some(std::slice::from_ref(&tried))) || !recogniser_ready());
        assert!(!faces_settled(None));
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg"]);
        lib.faces.insert(
            "/p/a.jpg".into(),
            vec![found(face_at(0.1), Some(vec![1.0, 0.0]))],
        );
        lib.faces.insert("/p/b.jpg".into(), vec![tried]);
        lib.tag_face(Path::new("/p/a.jpg"), face_at(0.1), "Ann");
        // Nothing to compare: no suggestion, no automatic tag.
        let b = lib.faces_in(Path::new("/p/b.jpg"));
        assert_eq!(b[0].person, None);
        assert_eq!(b[0].suggestion, None);
    }

    #[test]
    fn last_launch_counts_hold_until_the_snapshot_is_back() {
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg"]);
        lib.tag_face(Path::new("/p/a.jpg"), face_at(0.1), "Ann");
        // Launch state: nothing indexed yet, last time's numbers on file.
        lib.index_restored = false;
        lib.index_caught_up = false;
        lib.summary_seed = Some((
            lib.people_scan,
            PeopleSummary {
                photo_counts: vec![4],
                unnamed_faces: 9,
            },
        ));
        assert_eq!(lib.people_summary().unnamed_faces, 9);
        assert_eq!(lib.people_summary().photo_counts, vec![4]);
        assert!(
            !lib.refill_index_queue(),
            "the indexer waits for the snapshot"
        );
        // A scope asks a live question even before then.
        lib.folder_filter = Some(PathBuf::from("/p"));
        assert_eq!(lib.people_summary().photo_counts, vec![1]);
        lib.folder_filter = None;
        // The snapshot lands, but the indexer has not finished: still
        // last time's numbers. Once it idles, live ones — written down.
        lib.mark_index_restored();
        assert!(lib.refill_index_queue(), "now it may index");
        assert_eq!(lib.people_summary().unnamed_faces, 9);
        lib.faces
            .insert("/p/b.jpg".into(), vec![found(face_at(0.1), None)]);
        lib.mark_index_caught_up();
        let live = lib.people_summary();
        assert_eq!(live.unnamed_faces, 1);
        assert_eq!(live.photo_counts, vec![1]);
        assert_eq!(lib.summary_written, Some(live));
    }

    #[test]
    fn cloud_home_is_specific_to_an_account_and_respects_local_navigation() {
        let mut lib = library_with(&[]);
        lib.folders.clear();
        lib.cloud_home = None;
        assert!(!lib.defaults_to_cloud(None), "an open document stays open");
        lib.open = true;
        assert!(lib.defaults_to_cloud(None), "no watched folders");
        lib.folders.push("/p".into());
        assert!(!lib.defaults_to_cloud(Some("a")));
        lib.cloud_home = Some("a".into());
        assert!(lib.defaults_to_cloud(Some("a")));
        assert!(!lib.defaults_to_cloud(Some("b")));
        assert!(!lib.defaults_to_cloud(None));
        lib.bucket_filter = Some(0);
        assert!(!lib.defaults_to_cloud(Some("a")));
        lib.bucket_filter = None;
        lib.search.text = "tree".into();
        assert!(!lib.defaults_to_cloud(Some("a")));
    }

    #[test]
    fn only_a_complete_upload_of_the_current_watched_folder_follows_to_cloud() {
        let mut lib = library_with(&["/p/a.jpg"]);
        lib.open = true;
        lib.folders = vec!["/p".into(), "/q".into()];
        lib.folder_filter = Some("/p".into());
        let id = schist_cloud::Uuid::new_v4();
        for other in ["/p/a.jpg", "/other", "/q"] {
            assert!(FolderUpload::start(id, &[other.into()], &lib).is_none());
        }
        let upload = FolderUpload::start(id, &["/p".into()], &lib).unwrap();
        let mut summary = schist_cloud_transfer::UploadSummary {
            uploaded: 0,
            existing: 0,
            skipped: vec![],
        };
        assert!(!upload.should_follow(&lib, &summary));
        summary.existing = 1;
        assert!(upload.should_follow(&lib, &summary));
        summary.existing = 0;
        summary.uploaded = 1;
        assert!(upload.should_follow(&lib, &summary));
        summary.skipped.push("unreadable".into());
        assert!(!upload.should_follow(&lib, &summary));
        summary.skipped.clear();
        lib.open = false;
        assert!(!upload.should_follow(&lib, &summary));
        lib.open = true;
        lib.map_view = true;
        assert!(!upload.should_follow(&lib, &summary));
        lib.map_view = false;
        lib.folder_filter = Some("/q".into());
        assert!(!upload.should_follow(&lib, &summary));
        lib.folder_filter = Some("/p".into());
        lib.selected.push("/p/a.jpg".into());
        assert!(!upload.should_follow(&lib, &summary));
        lib.selected.clear();
        lib.folders.clear();
        assert!(!upload.should_follow(&lib, &summary));
    }

    #[test]
    fn people_counts_ignore_removed_and_replaced_photos_even_before_indexing() {
        let mut lib = library_with(&["/p/a.jpg"]);
        lib.index_caught_up = false;
        lib.summary_seed = Some((
            lib.people_scan,
            PeopleSummary {
                photo_counts: vec![],
                unnamed_faces: 443,
            },
        ));
        lib.faces
            .insert("/p/a.jpg".into(), vec![found(face_at(0.1), None)]);
        assert_eq!(lib.people_summary().unnamed_faces, 443);
        let mut sections = lib.sections.clone();
        sections[0].entries[0].path = "/p/b.jpg".into();
        lib.set_sections(sections);
        assert_eq!(lib.people_summary().unnamed_faces, 0);
        assert!(lib.unnamed_photos().is_empty());
        lib.set_sections(vec![]);
        assert_eq!(lib.people_summary().unnamed_faces, 0);
        assert_eq!(lib.unnamed_face_count(), 0);
    }

    #[test]
    fn a_person_on_show_stays_inside_the_bucket_or_folder() {
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg", "/p/c.jpg"]);
        lib.faces
            .insert("/p/c.jpg".into(), vec![found(face_at(0.1), None)]);
        lib.tag_face(Path::new("/p/a.jpg"), face_at(0.1), "Ann");
        lib.tag_face(Path::new("/p/b.jpg"), face_at(0.1), "Ann");
        lib.person_filter = Some(PersonFilter::Person(0));
        assert_eq!(lib.person_photos(0).len(), 2);
        assert_eq!(lib.unnamed_face_count(), 1);
        // The cached summary agrees, and follows the bucket below.
        let summary = lib.people_summary();
        assert_eq!(summary.photo_counts, vec![2]);
        assert_eq!(summary.unnamed_faces, 1);
        // A bucket holding only b: Ann has one photo in it, and the
        // header says where.
        lib.buckets.push(Bucket {
            name: "Trip".into(),
            photos: vec![PathBuf::from("/p/b.jpg")],
            query: None,
            exclude_query: None,
            area: None,
            exclude_nsfw: false,
            filter: None,
            matches: Vec::new(),
        });
        lib.bucket_filter = Some(0);
        assert_eq!(lib.person_photos(0).len(), 1);
        assert_eq!(
            lib.grouped()[0].0,
            tf!("library.group.person_in", name = "Ann", scope = "Trip")
        );
        assert_eq!(lib.unnamed_face_count(), 0, "c is not in the bucket");
        assert_eq!(lib.people_summary().photo_counts, vec![1]);
        assert_eq!(lib.people_summary().unnamed_faces, 0);
        lib.bucket_filter = None;
        // A folder that holds nothing of hers.
        lib.folder_filter = Some(PathBuf::from("/elsewhere"));
        assert!(lib.person_photos(0).is_empty());
        assert_eq!(lib.scope_label().as_deref(), Some("elsewhere"));
    }

    #[test]
    fn naming_a_face_teaches_the_recogniser_and_denials_stick() {
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg", "/p/c.jpg", "/p/d.jpg"]);
        // a: Ann's face. b: a close match (0.95). c: a weak match (0.47,
        // a question rather than an answer). d: somebody else entirely.
        lib.faces.insert(
            "/p/a.jpg".into(),
            vec![found(face_at(0.1), Some(vec![1.0, 0.0]))],
        );
        lib.faces.insert(
            "/p/b.jpg".into(),
            vec![found(face_at(0.1), Some(vec![0.95, 0.312]))],
        );
        lib.faces.insert(
            "/p/c.jpg".into(),
            vec![found(face_at(0.1), Some(vec![0.47, 0.883]))],
        );
        lib.faces.insert(
            "/p/d.jpg".into(),
            vec![found(face_at(0.1), Some(vec![-1.0, 0.0]))],
        );
        let (ann, followed) = lib
            .tag_face(Path::new("/p/a.jpg"), face_at(0.1), "Ann")
            .unwrap();
        assert_eq!(followed, 1, "b followed, c is only a question, d is nobody");
        assert_eq!(lib.person_photos(ann).len(), 2);
        let b = lib.faces_in(Path::new("/p/b.jpg"));
        assert_eq!(b[0].person, Some(ann));
        assert!(b[0].auto);
        let c = lib.faces_in(Path::new("/p/c.jpg"));
        assert_eq!(c[0].person, None);
        assert_eq!(c[0].suggestion.map(|(i, _)| i), Some(ann));
        // The automatic tag does not steer the mean: still Ann's own vector.
        assert_eq!(lib.person_centroids()[0].1, vec![1.0, 0.0]);
        // "Not them": the face leaves and stays out, even after another
        // pass — but can still be named by hand, which clears the denial.
        lib.untag_face(Path::new("/p/b.jpg"), &face_at(0.1));
        assert_eq!(lib.person_photos(ann).len(), 1);
        assert_eq!(lib.auto_tag_all(), 0);
        assert_eq!(lib.denied_faces.len(), 1);
        lib.tag_face(Path::new("/p/b.jpg"), face_at(0.1), "ann");
        assert!(lib.denied_faces.is_empty());
        let b_tag = lib.people[ann]
            .faces
            .iter()
            .find(|f| f.photo == Path::new("/p/b.jpg"))
            .expect("b is Ann's again");
        assert!(!b_tag.auto, "named by hand this time");
        // With two hand-named faces Ann's mean moved towards c, which
        // now clears the bar and follows automatically.
        assert!(lib.people[ann]
            .faces
            .iter()
            .any(|f| f.auto && f.photo == Path::new("/p/c.jpg")));
        // Renaming carries the denials along.
        lib.untag_face(Path::new("/p/b.jpg"), &face_at(0.1));
        lib.rename_person(ann, "Ann Example");
        assert_eq!(lib.denied_faces[0].name, "Ann Example");
        assert_eq!(lib.auto_tag_all(), 0);
    }

    #[test]
    fn a_search_is_scoped_to_the_bucket_on_show() {
        let mut lib = Library::load();
        lib.buckets.push(Bucket {
            name: "Trip".into(),
            photos: vec![PathBuf::from("/p/a.jpg")],
            query: Some("beach".into()),
            exclude_query: None,
            area: None,
            exclude_nsfw: false,
            filter: None,
            matches: vec![PathBuf::from("/p/b.jpg"), PathBuf::from("/p/a.jpg")],
        });
        // No bucket on show: the whole index.
        assert!(lib.search_scope().is_none());
        // Viewing one: its hand-picked photos and its rule's matches,
        // each once.
        lib.bucket_filter = Some(lib.buckets.len() - 1);
        let scope = lib.search_scope().expect("scoped");
        assert_eq!(scope.len(), 2);
        assert!(scope.contains(&PathBuf::from("/p/a.jpg")));
        assert!(scope.contains(&PathBuf::from("/p/b.jpg")));
        // A slot that no longer exists scopes to nothing in
        // particular — the whole index again, not a crash.
        lib.bucket_filter = Some(99);
        assert!(lib.search_scope().is_none());
    }

    #[test]
    fn the_content_filter_keeps_flagged_photos_out_of_archives() {
        let mut lib = Library::load();
        lib.flagged.insert(PathBuf::from("/p/a.jpg"), true);
        lib.flagged.insert(PathBuf::from("/p/b.jpg"), false);
        let all = || {
            vec![
                PathBuf::from("/p/a.jpg"),
                PathBuf::from("/p/b.jpg"),
                PathBuf::from("/p/c.jpg"),
            ]
        };
        // Filter off: everything goes, nothing is held back.
        assert_eq!(lib.zip_candidates(all(), false), (all(), 0));
        // Filter on: the flagged one stays; clean and unscored go.
        let (kept, held) = lib.zip_candidates(all(), true);
        assert_eq!(
            kept,
            vec![PathBuf::from("/p/b.jpg"), PathBuf::from("/p/c.jpg")]
        );
        assert_eq!(held, 1);
    }

    #[test]
    fn verdicts_come_in_three_words_and_lists_follow_them() {
        let mut lib = Library::load();
        let mk = |n: &str| Entry {
            path: PathBuf::from(format!("/p/{n}.jpg")),
            mtime: 0,
            edited: false,
        };
        lib.set_sections(vec![Section {
            dir: PathBuf::from("/p"),
            entries: vec![mk("a"), mk("b"), mk("c")],
        }]);
        lib.flagged.insert(PathBuf::from("/p/a.jpg"), true);
        lib.flagged.insert(PathBuf::from("/p/b.jpg"), false);
        assert_eq!(lib.verdict(Path::new("/p/a.jpg")), "flagged");
        assert_eq!(lib.verdict(Path::new("/p/b.jpg")), "clean");
        assert_eq!(lib.verdict(Path::new("/p/c.jpg")), "unscored");
        let names = |v: &str| -> Vec<String> {
            lib.entries_by_verdict(v)
                .iter()
                .map(|e| e.path.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names("flagged"), vec!["a.jpg"]);
        assert_eq!(names("clean"), vec!["b.jpg"]);
        assert_eq!(names("unscored"), vec!["c.jpg"]);
        let state = lib.content_filter_json(true);
        assert_eq!(state["flagged"], 1);
        assert_eq!(state["clean"], 1);
        assert_eq!(state["unscored"], 1);
        assert_eq!(state["hidden_now"], 1);
        // A row says its verdict too, null while unscored.
        assert_eq!(lib.entry_json(&mk("a"))["flagged"], true);
        assert!(lib.entry_json(&mk("c"))["flagged"].is_null());
    }

    #[test]
    fn thumbnail_eviction_takes_the_least_recently_shown_and_only_them() {
        let mut lib = Library::load();
        lib.thumb_frame = 100;
        let img = || {
            Thumb::Ready(Arc::new(RenderImage::new(smallvec![image::Frame::new(
                image::RgbaImage::new(2, 2),
            )])))
        };
        for i in 0..4 {
            let path = PathBuf::from(format!("/p/{i}.jpg"));
            lib.thumbs.insert(path.clone(), (0, img()));
            lib.thumb_used.insert(path, i);
        }
        // On screen this very frame: over budget or not, untouchable.
        lib.thumbs
            .insert(PathBuf::from("/p/visible.jpg"), (0, img()));
        lib.thumb_used.insert(PathBuf::from("/p/visible.jpg"), 100);
        // Pending and Failed hold no pixels; they must never be
        // evicted (a Failed that went away would retry forever).
        lib.thumbs
            .insert(PathBuf::from("/p/pending.jpg"), (0, Thumb::Pending));
        lib.thumbs
            .insert(PathBuf::from("/p/failed.jpg"), (0, Thumb::Failed));
        lib.evict_thumbs(2);
        // Three Ready over budget, but only the oldest off-screen pair
        // plus one more go; the current-frame one and both pixel-less
        // states stay.
        assert!(!lib.thumbs.contains_key(Path::new("/p/0.jpg")));
        assert!(!lib.thumbs.contains_key(Path::new("/p/1.jpg")));
        assert!(!lib.thumbs.contains_key(Path::new("/p/2.jpg")));
        assert!(lib.thumbs.contains_key(Path::new("/p/3.jpg")));
        assert!(lib.thumbs.contains_key(Path::new("/p/visible.jpg")));
        assert!(lib.thumbs.contains_key(Path::new("/p/pending.jpg")));
        assert!(lib.thumbs.contains_key(Path::new("/p/failed.jpg")));
        // Nothing more evictable: what's left is the current-frame
        // thumb, the last off-screen one, and the pixel-less states.
        lib.evict_thumbs(2);
        assert_eq!(lib.thumbs.len(), 4);
    }

    #[test]
    fn buckets_saved_before_they_had_rules_still_read() {
        // The pre-rule shape was a bare (name, photos) tuple; the
        // untagged enum must take both it and the named form.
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
        assert!(
            matches!(&rich[0], BucketFile::Rich { name, photos, query, exclude_query, area, .. }
            if name == "NYC dogs"
                && photos.is_empty()
                && query.as_deref() == Some("dog")
                && exclude_query.as_deref() == Some("screenshot")
                && area.as_ref().is_some_and(|(b, place)| place == "New York City" && b.contains(40.7, -74.0)))
        );
    }

    #[test]
    fn negative_bucket_queries_use_content_scores_and_metadata_fallbacks() {
        let screenshot = PathBuf::from("/p/screenshot.jpg");
        let photo = PathBuf::from("/p/photo.jpg");
        let snapshot = SearchSnapshot {
            paths: Arc::new(vec![screenshot.clone(), photo.clone()]),
            metadata_text: Arc::new(vec![
                (screenshot.clone(), "phone screenshot png".into()),
                (photo.clone(), "camera vacation jpeg".into()),
            ]),
            vectors: Arc::new(vec![
                (screenshot.clone(), Arc::new(vec![1.0, 0.0])),
                (photo, Arc::new(vec![0.0, 1.0])),
            ]),
            positions: Arc::new(Vec::new()),
        };
        let visual = CachedQuery {
            text: Some(Arc::new(vec![1.0, 0.0])),
            place: None,
        };
        assert_eq!(
            snapshot
                .bucket_scores("screen", &visual)
                .unwrap()
                .into_keys()
                .cloned()
                .collect::<FxHashSet<_>>(),
            [screenshot.clone()].into_iter().collect()
        );
        let metadata_only = CachedQuery {
            text: None,
            place: None,
        };
        assert_eq!(
            snapshot
                .bucket_scores("screenshot", &metadata_only)
                .unwrap()
                .into_keys()
                .cloned()
                .collect::<FxHashSet<_>>(),
            [screenshot].into_iter().collect()
        );
        assert!(snapshot.bucket_scores("unknown", &metadata_only).is_none());
    }

    #[test]
    fn bucket_rules_keep_every_literal_hit_once_even_when_the_grid_is_limited() {
        let paths: Vec<_> = (0..SEARCH_KEPT + 20)
            .map(|i| PathBuf::from(format!("coast-{i:04}.jpg")))
            .collect();
        let snapshot = SearchSnapshot {
            paths: Arc::new(paths.clone()),
            metadata_text: Arc::new(
                paths
                    .iter()
                    .map(|p| (p.clone(), "coast beach".to_owned()))
                    .collect(),
            ),
            vectors: Arc::new(vec![
                (paths[0].clone(), Arc::new(vec![-1.0])),
                (paths[1].clone(), Arc::new(vec![1.0])),
            ]),
            positions: Arc::new(Vec::new()),
        };
        let answer = CachedQuery {
            text: Some(Arc::new(vec![1.0])),
            place: None,
        };
        let scored = snapshot.bucket_scores("BEACH coast", &answer).unwrap();
        assert_eq!(scored.len(), paths.len());
        assert!(scored.contains_key(&paths[0]));
        let grid = snapshot.rank("BEACH coast", &answer, &[], None);
        assert_eq!(grid.len(), SEARCH_KEPT);
        assert_eq!(grid[0].0, paths[1]);
        assert_eq!(grid[1].0, paths[0]);
        assert_eq!(
            grid,
            SearchSnapshot::ordered(scored)
                .into_iter()
                .take(SEARCH_KEPT)
                .map(|(p, s)| (p.clone(), s))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn bucket_content_filter_applies_to_manual_and_smart_members_and_scopes() {
        let mut lib = library_with(&[
            "/p/manual.jpg",
            "/p/match.jpg",
            "/p/safe.jpg",
            "/p/unscored.jpg",
            "/p/outside.jpg",
        ]);
        let index = lib.add_bucket("Family".into());
        lib.add_to_bucket(
            index,
            &[
                "/p/manual.jpg".into(),
                "/p/safe.jpg".into(),
                "/p/unscored.jpg".into(),
            ],
        );
        lib.configure_bucket(
            index,
            "Family".into(),
            Some("trip".into()),
            None,
            None,
            true,
        );
        lib.buckets[index].matches = vec!["/p/match.jpg".into(), "/p/safe.jpg".into()];
        lib.flagged.insert("/p/manual.jpg".into(), true);
        lib.flagged.insert("/p/match.jpg".into(), true);
        lib.flagged.insert("/p/safe.jpg".into(), false);
        lib.bucket_filter = Some(index);
        let visible = || {
            vec![
                PathBuf::from("/p/safe.jpg"),
                PathBuf::from("/p/unscored.jpg"),
            ]
        };
        assert_eq!(
            lib.buckets[index].contents(|p| lib.is_flagged(p)),
            visible()
        );
        assert_eq!(
            lib.list_entries(None, Some("Family"))
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>(),
            visible()
        );
        assert_eq!(lib.search_scope().unwrap(), visible().into_iter().collect());
        assert_eq!(
            lib.grouped()
                .iter()
                .flat_map(|(_, _, entries)| entries)
                .count(),
            2
        );
        assert_eq!(lib.state_json()["buckets"][index]["photos"], 2);
        // The next classifier result takes effect without changing the bucket rule.
        lib.flagged.insert("/p/unscored.jpg".into(), true);
        assert_eq!(lib.search_scope().unwrap().len(), 1);
        // Turning the option off restores references, including smart matches.
        lib.configure_bucket(
            index,
            "Family".into(),
            Some("trip".into()),
            None,
            None,
            false,
        );
        assert_eq!(lib.buckets[index].contents(|p| lib.is_flagged(p)).len(), 4);
        assert_eq!(lib.buckets[index].photos.len(), 3);
        assert_eq!(lib.photo_count(), 5);
        // An ordinary bucket remains manually filled when only exclusion is enabled.
        lib.configure_bucket(index, "Family".into(), None, None, None, true);
        assert!(!lib.buckets[index].is_smart());
        assert_eq!(
            lib.buckets[index].contents(|p| lib.is_flagged(p)),
            vec![PathBuf::from("/p/safe.jpg")]
        );
    }

    #[test]
    fn bucket_contents_are_the_hand_picked_photos_then_the_matches() {
        let bucket = Bucket {
            name: "b".into(),
            photos: vec![PathBuf::from("/hand.jpg"), PathBuf::from("/both.jpg")],
            query: Some("dog".into()),
            exclude_query: None,
            area: None,
            exclude_nsfw: false,
            filter: None,
            matches: vec![PathBuf::from("/both.jpg"), PathBuf::from("/matched.jpg")],
        };
        // Drop order first, matches after, nothing twice.
        assert_eq!(
            bucket.contents(|_| false),
            vec![
                PathBuf::from("/hand.jpg"),
                PathBuf::from("/both.jpg"),
                PathBuf::from("/matched.jpg"),
            ]
        );
        assert!(bucket.is_smart());

        let negative_only = Bucket {
            name: "not screenshots".into(),
            photos: vec![PathBuf::from("/hand.jpg")],
            query: None,
            exclude_query: Some("screenshot".into()),
            area: None,
            exclude_nsfw: false,
            filter: None,
            matches: vec![PathBuf::from("/photo.jpg")],
        };
        assert!(negative_only.is_smart());
        assert_eq!(
            negative_only.contents(|_| false),
            vec![PathBuf::from("/hand.jpg"), PathBuf::from("/photo.jpg")]
        );
    }

    #[test]
    fn the_sidecar_lives_in_a_hidden_directory_beside_the_photo() {
        // The sidecar carries the extension of the original in its name,
        // so `a.jpg` and `a.png` in one folder never share an edit.
        assert_eq!(
            backing_psd(Path::new("/photos/trip/a.jpg")),
            Some(PathBuf::from("/photos/trip/.schist/a.jpg.psd"))
        );
        assert_eq!(
            backing_psd(Path::new("/photos/trip/a.png")),
            Some(PathBuf::from("/photos/trip/.schist/a.png.psd"))
        );
    }

    #[test]
    fn scanning_skips_hidden_directories_and_unknown_files() {
        let root = std::env::temp_dir().join(format!("schist-lib-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("album/.schist")).unwrap();
        std::fs::write(root.join("album/one.png"), b"x").unwrap();
        std::fs::write(root.join("album/two.txt"), b"x").unwrap();
        // A sidecar PSD must not list as a photo of its own.
        std::fs::write(root.join("album/.schist/one.png.psd"), b"x").unwrap();
        let sections = scan_folders(
            std::slice::from_ref(&root),
            &["png".to_string(), "psd".to_string()],
        );
        let all: Vec<_> = sections
            .iter()
            .flat_map(|s| s.entries.iter().map(|e| e.path.clone()))
            .collect();
        assert_eq!(all, vec![root.join("album/one.png")]);
        // And the photo with a sidecar knows it has been edited.
        assert!(sections[0].entries[0].edited);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ordinary_photos_of_people_are_not_flagged() {
        // The first formula summed "sexy" into the verdict, and on a
        // real camera roll — people, beaches, shoulders — it flagged
        // nearly everything. The rule now needs porn/hentai, or a
        // near-certain sexy.
        let portrait = ExplicitScore {
            explicit: 0.05,
            sexy: 0.55,
        };
        assert!(!is_explicit(portrait));
        let beach = ExplicitScore {
            explicit: 0.10,
            sexy: 0.85,
        };
        assert!(!is_explicit(beach));
        let explicit = ExplicitScore {
            explicit: 0.60,
            sexy: 0.30,
        };
        assert!(is_explicit(explicit));
        let sure_sexy = ExplicitScore {
            explicit: 0.04,
            sexy: 0.95,
        };
        assert!(is_explicit(sure_sexy));
    }

    #[test]
    fn thumb_cache_keys_change_with_the_file() {
        let a = thumb_cache_path(Path::new("/p/a.jpg"), 100).unwrap();
        let same = thumb_cache_path(Path::new("/p/a.jpg"), 100).unwrap();
        let touched = thumb_cache_path(Path::new("/p/a.jpg"), 101).unwrap();
        let other = thumb_cache_path(Path::new("/p/b.jpg"), 100).unwrap();
        assert_eq!(a, same);
        assert_ne!(a, touched);
        assert_ne!(a, other);
    }

    /// A minimal JPEG whose EXIF says it was taken at Times Square:
    /// 40°45'28.8"N, 73°59'6"W. Built by hand so the test exercises the
    /// real parser rather than a mock of it.
    fn times_square_jpeg() -> Vec<u8> {
        let mut tiff: Vec<u8> = Vec::new();
        let u16le = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
        let u32le = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        // Header: little-endian, IFD0 at offset 8.
        tiff.extend_from_slice(b"II*\0");
        u32le(&mut tiff, 8);
        // IFD0: one entry, the GPS IFD pointer (tag 0x8825) to offset 26.
        u16le(&mut tiff, 1);
        u16le(&mut tiff, 0x8825);
        u16le(&mut tiff, 4); // LONG
        u32le(&mut tiff, 1);
        u32le(&mut tiff, 26);
        u32le(&mut tiff, 0); // no next IFD
                             // GPS IFD at 26: Ref/Latitude/Ref/Longitude; rationals at 80/104.
        u16le(&mut tiff, 4);
        for (tag, kind, count, value) in [
            (0x0001u16, 2u16, 2u32, u32::from_le_bytes(*b"N\0\0\0")),
            (0x0002, 5, 3, 80),
            (0x0003, 2, 2, u32::from_le_bytes(*b"W\0\0\0")),
            (0x0004, 5, 3, 104),
        ] {
            u16le(&mut tiff, tag);
            u16le(&mut tiff, kind);
            u32le(&mut tiff, count);
            u32le(&mut tiff, value);
        }
        u32le(&mut tiff, 0);
        // 40° 45' 28.8"  then  73° 59' 6".
        for (num, den) in [(40, 1), (45, 1), (288, 10), (73, 1), (59, 1), (6, 1)] {
            u32le(&mut tiff, num);
            u32le(&mut tiff, den);
        }
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        jpeg
    }

    #[test]
    fn cloud_lifecycle_tests_streaming_import_does_not_overwrite_queued_originals() {
        let camera = tempfile::tempdir().unwrap();
        for (dir, contents) in [("100CAMERA", b"first"), ("101CAMERA", b"other")] {
            let dir = camera.path().join("DCIM").join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("IMG_0001.jpg"), contents).unwrap();
        }
        let staging = tempfile::tempdir().unwrap();
        let queued = std::cell::RefCell::new(Vec::new());
        let ready = |path: PathBuf| {
            let bytes = std::fs::read(&path).unwrap();
            queued.borrow_mut().push((path, bytes));
            Ok(())
        };
        assert_eq!(
            copy_dcim(
                camera.path(),
                staging.path(),
                &["jpg".into()],
                None,
                Some(&ready)
            )
            .unwrap(),
            (2, 0)
        );
        let queued = queued.into_inner();
        assert_eq!(queued.len(), 2);
        assert_ne!(queued[0].0, queued[1].0);
        for (path, bytes) in queued {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
    }

    #[test]
    fn cloud_lifecycle_tests_camera_import_keeps_the_place_filter() {
        let camera = tempfile::tempdir().unwrap();
        let dcim = camera.path().join("DCIM/100CAMERA");
        std::fs::create_dir_all(&dcim).unwrap();
        let located = times_square_jpeg();
        std::fs::write(dcim.join("nyc.jpg"), &located).unwrap();
        std::fs::write(dcim.join("unknown.jpg"), b"no GPS").unwrap();
        std::fs::write(dcim.join("notes.txt"), b"not a photo").unwrap();
        let staging = tempfile::tempdir().unwrap();
        let extensions = vec!["jpg".into()];
        let area = library_geo::GeoBounds {
            south: 40.7,
            north: 40.8,
            west: -74.1,
            east: -73.9,
        };
        let ready_paths = std::cell::RefCell::new(Vec::new());
        let ready = |path: PathBuf| {
            // A ready notification means all bytes are available, and only
            // photos accepted by the map filter can enter the upload queue.
            assert_eq!(std::fs::read(&path).unwrap(), located);
            ready_paths.borrow_mut().push(path);
            Ok(())
        };
        assert_eq!(
            copy_dcim(
                camera.path(),
                staging.path(),
                &extensions,
                Some(area),
                Some(&ready)
            )
            .unwrap(),
            (1, 1)
        );
        assert_eq!(*ready_paths.borrow(), vec![staging.path().join("nyc.jpg")]);
        assert_eq!(
            std::fs::read(staging.path().join("nyc.jpg")).unwrap(),
            located
        );
        assert!(!staging.path().join("unknown.jpg").exists());
        assert!(!staging.path().join("notes.txt").exists());
        assert_eq!(std::fs::read(dcim.join("nyc.jpg")).unwrap(), located);

        let local = tempfile::tempdir().unwrap();
        assert_eq!(
            copy_dcim(camera.path(), local.path(), &extensions, None, None).unwrap(),
            (2, 0)
        );
        assert_eq!(
            copy_dcim(camera.path(), local.path(), &extensions, None, None).unwrap(),
            (0, 0)
        );
    }

    #[test]
    fn exif_zero_fix_is_missing_but_either_axis_can_be_zero() {
        let path =
            std::env::temp_dir().join(format!("schist-zero-gps-test-{}.jpg", std::process::id()));
        for (zero_lat, zero_lon) in [(true, true), (true, false), (false, true)] {
            let mut jpeg = times_square_jpeg();
            // TIFF starts at byte 12; latitude and longitude each have
            // three rationals. Zero numerators, retain the denominators.
            for start in [zero_lat.then_some(92), zero_lon.then_some(116)]
                .into_iter()
                .flatten()
            {
                for offset in (start..start + 24).step_by(8) {
                    jpeg[offset..offset + 4].copy_from_slice(&0u32.to_le_bytes());
                }
            }
            std::fs::write(&path, jpeg).unwrap();
            let gps = photo_gps(&path);
            assert_eq!(gps.is_none(), zero_lat && zero_lon);
            if let Some((lat, lon)) = gps {
                assert_eq!(lat == 0.0, zero_lat);
                assert_eq!(lon == 0.0, zero_lon);
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_place_filter_reads_the_cameras_own_position() {
        let path = std::env::temp_dir().join(format!("schist-gps-test-{}.jpg", std::process::id()));
        std::fs::write(&path, times_square_jpeg()).unwrap();
        let (lat, lon) = photo_gps(&path).expect("the GPS IFD parses");
        let _ = std::fs::remove_file(&path);
        assert!((lat - 40.758).abs() < 1e-3, "latitude was {lat}");
        assert!((lon + 73.985).abs() < 1e-3, "longitude was {lon}");
        // And that position sorts into the New York box, which is the
        // whole of "import photos taken in NYC".
        let nyc = &library_geo::PLACES[0];
        assert!(nyc.bounds.contains(lat, lon));
    }
    #[test]
    fn search_only_mentions_a_place_supported_by_the_returned_photos() {
        let mut lib = library_with(&["/p/Shore.jpg", "/p/City.jpg"]);
        let shore = PathBuf::from("/p/Shore.jpg");
        let city = PathBuf::from("/p/City.jpg");
        let place = library_geo::GeoMatch {
            name: "Paris".into(),
            lat: 48.86,
            lon: 2.35,
            radius_km: 10.,
        };
        lib.positions
            .insert(city.clone(), Some((place.lat, place.lon)));
        lib.positions.insert(shore.clone(), Some((35., -121.)));
        let answer = CachedQuery {
            place: Some(place.clone()),
            text: None,
        };
        let snapshot = lib.search_snapshot();
        let scoped = [shore.clone()].into_iter().collect();
        let local = snapshot.rank("shore", &answer, &[], Some(&scoped));
        assert_eq!(local[0].0, shore);
        assert_eq!(lib.matched_place(Some(&place), &local), None);
        let all = snapshot.rank("shore", &answer, &[], None);
        assert!(all.iter().any(|(path, _)| path == &city));
        assert_eq!(lib.matched_place(Some(&place), &all), Some(place.name));
    }

    #[test]
    fn filtered_photos_cannot_remain_edit_targets_or_range_anchors() {
        let a = PathBuf::from("/p/a.jpg");
        let b = PathBuf::from("/p/b.jpg");
        let mut lib = library_with(&["/p/a.jpg", "/p/b.jpg"]);
        lib.select_single(a.clone());
        lib.toggle_selected(b.clone());
        lib.retain_selection(&[b.clone()].into_iter().collect());
        assert_eq!(lib.selected_entry().map(|e| &e.path), Some(&b));
        assert_eq!(lib.select_anchor.as_ref(), Some(&b));
        lib.retain_selection(&[a].into_iter().collect());
        assert!(lib.selected_entry().is_none());
        assert!(lib.select_anchor.is_none());
    }

    #[test]
    fn filenames_are_searchable_before_indexing_and_combine_with_captions_once() {
        let path = PathBuf::from("/p/Lac_Été-12.JPG");
        let mut lib = library_with(&["/p/Lac_Été-12.JPG", "/p/Lac_Été-13.JPG"]);
        let scan = lib.search_snapshot();
        assert_eq!(
            scan.metadata_hits("été 12.jpg").collect::<Vec<_>>(),
            vec![&path]
        );
        assert_eq!(scan.metadata_hits("LAC").count(), 2);
        assert_eq!(scan.metadata_hits("/p/").count(), 0);
        assert_eq!(scan.metadata_hits("   ").count(), 0);
        lib.variant_names.insert(path.clone(), "Cropped".into());
        lib.apply_metadata_rows(vec![(
            path.clone(),
            PhotoMeta::default(),
            "Lac holiday".into(),
        )]);
        let indexed = lib.search_snapshot();
        assert_eq!(
            indexed
                .metadata_hits("cropped HOLIDAY 12")
                .collect::<Vec<_>>(),
            vec![&path]
        );
        assert_eq!(indexed.metadata_hits("lac").count(), 2);
    }

    #[test]
    fn metadata_refresh_updates_search_dates_positions_and_cached_snapshots() {
        let path = PathBuf::from("/p/a.jpg");
        let mut lib = library_with(&["/p/a.jpg"]);
        let old = lib.search_snapshot();
        lib.apply_metadata_rows(vec![(
            path.clone(),
            PhotoMeta {
                gps: Some((50.0, 14.0)),
                taken: Some("2024-02-29 12:00:00".into()),
                place: Some("Prague".into()),
                ..Default::default()
            },
            "family\nprague holiday".into(),
        )]);
        let current = lib.search_snapshot();
        assert_eq!(
            current.metadata_hits("HOLIDAY family").collect::<Vec<_>>(),
            vec![&path]
        );
        assert!(current.metadata_hits("other").next().is_none());
        assert_eq!(
            lib.taken.get(&path).map(String::as_str),
            Some("2024-02-29 12:00:00")
        );
        assert!(old.metadata_hits("family").next().is_none());
        assert_eq!(lib.search_snapshot().metadata_text.len(), 1);
        lib.apply_metadata_rows(vec![(path.clone(), PhotoMeta::default(), String::new())]);
        assert!(lib
            .search_snapshot()
            .metadata_hits("family")
            .next()
            .is_none());
        assert!(!lib.taken.contains_key(&path));
        assert_eq!(lib.positions.get(&path), Some(&None));
        assert_eq!(
            lib.search_snapshot().metadata_hits("a.jpg").next(),
            Some(&path)
        );
        lib.apply_loader_metadata(
            &path,
            PhotoMeta {
                gps: Some((1.0, 2.0)),
                taken: Some("old".into()),
                place: Some("old".into()),
                ..Default::default()
            },
        );
        assert!(
            !lib.taken.contains_key(&path),
            "late thumbnail must not resurrect a cleared time"
        );
        assert_eq!(lib.positions.get(&path), Some(&None));
    }
}

#[cfg(test)]
mod grouping_tests {
    use super::*;

    #[test]
    fn unix_times_become_civil_dates() {
        assert_eq!(ymd_from_unix(0), (1970, 1, 1));
        // Constants checked against `date -u`.
        assert_eq!(ymd_from_unix(1_787_270_400), (2026, 8, 21));
        assert_eq!(taken_from_unix(1_788_264_000), "2026-09-01 12:00:00");
        assert_eq!(taken_from_unix(0), "1970-01-01 00:00:00");
    }

    #[test]
    fn exif_datetimes_normalize_to_sortable_text() {
        // The date's colons swap for dashes so plain string order is
        // chronological order; the time keeps its own.
        let taken = "2026:08:14 17:03:22";
        let mut bytes: Vec<u8> = taken.bytes().collect();
        bytes[4] = b'-';
        bytes[7] = b'-';
        let normalized = String::from_utf8(bytes).unwrap();
        assert_eq!(normalized, "2026-08-14 17:03:22");
        assert!(normalized.get(..7) == Some("2026-08"));
        assert!("2026-09-01 00:00:00" > normalized.as_str());
    }
}

/// Gallery thumbnails use a cover for layouts and a poster frame for video.
fn media_preview(path: &Path, edge: u32) -> anyhow::Result<schist_preview::Preview> {
    if scan::layout_extension(path).is_some() {
        return crate::design::gallery_cover(std::fs::File::open(path)?, edge)
            .ok_or_else(|| anyhow::anyhow!(t("library.cell.no_preview")));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if schist_gallery::is_video(path) {
        let frame = crate::video::frame(path, 0.0, edge, Arc::new(crate::video::Job::default()))?;
        return Ok(schist_preview::Preview {
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba,
            source: schist_preview::Source::Decoded,
        });
    }
    schist_preview::render_file(path, edge)
}
