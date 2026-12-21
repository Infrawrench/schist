//! Persisted application preferences and process-wide feature flags.
pub mod brushes;
mod feature_flags;
pub mod workspaces;
pub use feature_flags::feature_enabled;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
mod camera;
#[cfg(not(target_arch = "wasm32"))]
pub use camera::*;

/// Where Schist's folder is
#[cfg(not(target_arch = "wasm32"))]
pub fn schist_folder() -> Option<PathBuf> {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".config"))
        })?;
    Some(base.join("schist"))
}

/// Where view preferences are stored.
#[cfg(not(target_arch = "wasm32"))]
fn prefs_path() -> Option<PathBuf> {
    schist_folder().map(|folder| folder.join("preferences.json"))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_view_options() -> ViewOptions {
    prefs_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .map(workspaces::sanitize_view)
        .unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
pub fn load_view_options() -> ViewOptions {
    schist_app_platform::web::local_get(schist_app_platform::web::PREFS_KEY)
        .and_then(|text| serde_json::from_str(&text).ok())
        .map(workspaces::sanitize_view)
        .unwrap_or_default()
}

/// Chrome appearance, following the system unless explicitly selected.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl Theme {
    /// The name shown in Preferences, in the user's language.
    pub fn label(self) -> &'static str {
        schist_i18n::t(match self {
            Theme::System => "dialog.prefs.theme_system",
            Theme::Dark => "dialog.prefs.theme_dark",
            Theme::Light => "dialog.prefs.theme_light",
        })
    }
}

/// View toggles that don't belong to the document.
// Not `Copy`: the note author is a String, and the handful of places
// that snapshot the options clone explicitly.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ViewOptions {
    pub rulers: bool,
    pub grid: bool,
    pub guides: bool,
    /// Master switch for guides/grid/selection overlays (⌘H).
    pub extras: bool,
    pub snap: bool,
    pub grid_spacing: f32,
    /// Mobile follows the window's system appearance; old saved theme
    /// values are ignored there and omitted when preferences are saved.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    #[serde(default)]
    pub theme: Theme,
    /// Opacity of the macOS window background, in percent. Never applied
    /// to the artwork or the canvas behind it.
    #[cfg(target_os = "macos")]
    #[serde(default = "default_window_opacity")]
    pub window_opacity: u8,
    /// Scroll zooms instead of panning (Photoshop's "Zoom with Scroll
    /// Wheel"). Useful on touchpads, where pinch gestures never arrive —
    /// GPUI doesn't surface them on any platform.
    #[serde(default)]
    pub zoom_with_scroll: bool,
    /// Write a local crash report when the editor panics. Opt-in, and
    /// nothing is ever transmitted.
    #[serde(default)]
    pub crash_reports: bool,
    /// Also upload that crash to the project's Sentry. Opt-in separately
    /// from the local report — writing a file here and sending one to us
    /// are not the same decision — and inert in any build that was not
    /// given a DSN, which is every build but the official releases.
    #[serde(default)]
    pub crash_upload: bool,
    /// Composite and resample on the GPU when an adapter exists. On by
    /// default; the CPU reference takes over per-frame for anything the
    /// GPU path can't express, and entirely when this is off.
    #[serde(default = "default_true")]
    pub gpu_compositing: bool,
    /// Ask GitHub for the latest release at launch, at most once a day.
    /// The one request Schist makes without being clicked, which is why
    /// it is a preference; it sends nothing but the request itself.
    #[serde(default = "default_true")]
    pub check_updates: bool,
    /// Draw note markers (View ▸ Notes, Photoshop's Show ▸ Notes).
    #[serde(default = "default_true")]
    pub notes: bool,
    /// The navigator/colour/layers/history column. Shown on the
    /// desktop by default; the touch chrome has a button to fold it away, and on a
    /// phone-width window the toggle switches between it and the canvas.
    #[serde(default = "default_true")]
    pub side_panels: bool,
    /// The docked editor panels, from top to bottom. Strings keep old
    /// preferences forwards-compatible when panels are added or removed.
    #[serde(default = "default_side_panel_order")]
    pub side_panel_order: Vec<String>,
    #[serde(default)]
    pub hidden_panels: Vec<String>,
    #[serde(default)]
    pub panel_width: Option<f32>,
    /// Design's tabbed dock is independent of the raster panel stack.
    #[serde(default)]
    pub design_dock: workspaces::DesignDock,
    #[serde(default)]
    pub photo_layout: workspaces::PhotoLayout,
    #[serde(default, deserialize_with = "workspaces::deserialize_presets")]
    pub workspaces: workspaces::WorkspacePresets,
    /// User-chosen heights for docked panels. Missing entries retain their
    /// natural/flexible size, so an upgrade does not freeze the whole dock.
    #[serde(default)]
    pub side_panel_heights: std::collections::BTreeMap<String, f32>,
    /// Name stamped on notes as they are placed. A preference rather than
    /// document state: it is who is reviewing, not what is being
    /// reviewed, and typing it once per session would be once too many.
    #[serde(default = "default_note_author")]
    pub note_author: String,
    /// Colour new notes are given, 0xRRGGBB.
    #[serde(default = "default_note_color")]
    pub note_color: u32,
    /// Hide photos the gallery's content filter flags as explicit.
    /// Off by default, and honest about its needs: the judgement comes
    /// from the "Content (NSFW Filter)" model, fetched like any other
    /// under Filter ▸ Neural Filters ▸ Manage Models; without it,
    /// nothing is flagged.
    #[serde(default)]
    pub gallery_hide_nsfw: bool,
    /// Show the AI sidebar. Off by default: it spawns an agent CLI the
    /// user may not have, and a chat column is not everyone's furniture.
    #[serde(default)]
    pub ai_panel: bool,
    /// The same panel's switch for the gallery, remembered separately:
    /// the harness, model and conversation are shared between the two
    /// rooms, but whether a chat column sits beside the photos is its
    /// own question.
    #[serde(default)]
    pub ai_panel_gallery: bool,
    /// Which agent harness the sidebar drives ("claude" or "codex").
    #[serde(default = "default_ai_backend")]
    pub ai_backend: String,
    /// The model last used in this app, per harness — deliberately not
    /// the CLI's own default, which is tuned for coding. Empty until the
    /// first catalog fetch seeds it. Two fields because the slugs don't
    /// travel: "opus" means nothing to Codex, "gpt-5.5" nothing to
    /// Claude.
    #[serde(default)]
    pub ai_model_claude: String,
    #[serde(default)]
    pub ai_model_codex: String,
    /// The history panel's legacy/default height. New panel resizing is
    /// stored with the other docked panel heights above.
    #[serde(default = "default_history_h")]
    pub history_h: f32,
    /// Focus peaking's colour, an index into the View menu's choices.
    #[serde(default = "default_peaking_color")]
    pub peaking_color: u8,
    /// Focus peaking's sensitivity: 0 low, 1 medium, 2 high.
    #[serde(default = "default_one")]
    pub peaking_sensitivity: u8,
    /// How strong the simulated anomalous colour vision is: 0 mild,
    /// 1 moderate, 2 strong. The simulation itself is session-only, like
    /// Proof Colors.
    #[serde(default = "default_one")]
    pub vision_severity: u8,
    /// Last tab selected in New File, independent of the active editor.
    #[serde(default)]
    pub new_file_design: bool,
    /// The sign-in offer is automatic only once per local profile.
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(default)]
    pub cloud_welcome_seen: bool,
    /// The camera-roll backup to Schist Cloud: whether it runs, from
    /// where, into which folder. Asked about once after the first
    /// sign-in on a phone. Desktop keeps the preference but does not
    /// run the backup; the browser uses separate preferences.
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(default)]
    pub camera_sync: CameraSync,
}

fn default_history_h() -> f32 {
    if cfg!(any(target_os = "ios", target_os = "android")) {
        260.0
    } else {
        150.0
    }
}

fn default_side_panel_order() -> Vec<String> {
    [
        "navigator",
        "color",
        "layers",
        "notes",
        "history",
        "timeline",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// Whoever is logged in, which is Photoshop's default author too. Empty
/// when the environment does not say, rather than a guess like "user".
fn default_note_author() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

fn default_note_color() -> u32 {
    let [r, g, b, _] = schist_core::DEFAULT_NOTE_COLOR.to_u8();
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// Yellow: clear of the clipping warnings' red and blue.
fn default_peaking_color() -> u8 {
    1
}

fn default_one() -> u8 {
    1
}

#[cfg(target_os = "macos")]
fn default_window_opacity() -> u8 {
    83
}

impl ViewOptions {
    pub const MIN_WINDOW_OPACITY: u8 = 75;

    pub fn window_opacity(&self) -> u8 {
        #[cfg(target_os = "macos")]
        return self.window_opacity.clamp(Self::MIN_WINDOW_OPACITY, 100);
        #[cfg(not(target_os = "macos"))]
        100
    }
}

fn default_true() -> bool {
    true
}

fn default_ai_backend() -> String {
    "claude".to_string()
}

impl Default for ViewOptions {
    fn default() -> Self {
        ViewOptions {
            rulers: true,
            grid: false,
            guides: true,
            extras: true,
            snap: true,
            grid_spacing: 64.0,
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            theme: Theme::default(),
            #[cfg(target_os = "macos")]
            window_opacity: default_window_opacity(),
            zoom_with_scroll: false,
            crash_reports: false,
            crash_upload: false,
            gpu_compositing: true,
            check_updates: true,
            notes: true,
            side_panels: true,
            side_panel_order: default_side_panel_order(),
            hidden_panels: Vec::new(),
            panel_width: None,
            design_dock: Default::default(),
            photo_layout: Default::default(),
            workspaces: Default::default(),
            side_panel_heights: Default::default(),
            note_author: default_note_author(),
            note_color: default_note_color(),
            gallery_hide_nsfw: false,
            ai_panel: false,
            ai_panel_gallery: false,
            ai_backend: default_ai_backend(),
            ai_model_claude: String::new(),
            ai_model_codex: String::new(),
            history_h: default_history_h(),
            peaking_color: default_peaking_color(),
            peaking_sensitivity: default_one(),
            vision_severity: default_one(),
            new_file_design: false,
            #[cfg(not(target_arch = "wasm32"))]
            cloud_welcome_seen: false,
            #[cfg(not(target_arch = "wasm32"))]
            camera_sync: Default::default(),
        }
    }
}

/// Persist view options so they survive a restart.
pub fn save_view_options(view: &ViewOptions) {
    if let Err(error) = try_save_view_options(view) {
        log::warn!("Saving preferences failed: {error}");
    }
}

/// Checked, atomic persistence used before committing workspace edits in memory.
pub fn try_save_view_options(view: &ViewOptions) -> Result<(), String> {
    let error = || schist_i18n::t("workspaces.save_error").to_owned();
    let json = serde_json::to_string_pretty(view).map_err(|_| error())?;
    #[cfg(target_arch = "wasm32")]
    {
        schist_app_platform::web::local_set_checked(schist_app_platform::web::PREFS_KEY, &json)
            .map_err(|_| error())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = prefs_path().ok_or_else(error)?;
        workspaces::atomic_write(&path, json.as_bytes()).map_err(|_| error())
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn backdrop_opacity_defaults_for_old_preferences_and_respects_solid_windows() {
    let mut saved = serde_json::to_value(ViewOptions::default()).unwrap();
    saved.as_object_mut().unwrap().remove("window_opacity");
    let mut options: ViewOptions = serde_json::from_value(saved).unwrap();
    assert_eq!(options.window_opacity(), 83);
    options.window_opacity = 0;
    assert_eq!(options.window_opacity(), ViewOptions::MIN_WINDOW_OPACITY);
    options.window_opacity = 100;
    let json = serde_json::to_string(&options).unwrap();
    let restored: ViewOptions = serde_json::from_str(&json).unwrap();
    assert_eq!(restored.window_opacity(), 100);
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn cloud_welcome_survives_preference_round_trips() {
    let mut saved = serde_json::to_value(ViewOptions::default()).unwrap();
    saved.as_object_mut().unwrap().remove("cloud_welcome_seen");
    let mut view: ViewOptions = serde_json::from_value(saved).unwrap();
    assert!(!view.cloud_welcome_seen);
    view.cloud_welcome_seen = true;
    let saved = serde_json::to_string(&view).unwrap();
    assert!(
        serde_json::from_str::<ViewOptions>(&saved)
            .unwrap()
            .cloud_welcome_seen
    );
}

#[test]
fn new_file_starts_on_image_and_remembers_design() {
    let mut saved = serde_json::to_value(ViewOptions::default()).unwrap();
    saved.as_object_mut().unwrap().remove("new_file_design");
    let mut options: ViewOptions = serde_json::from_value(saved).unwrap();
    assert!(!options.new_file_design);
    options.new_file_design = true;
    let saved = serde_json::to_string(&options).unwrap();
    assert!(
        serde_json::from_str::<ViewOptions>(&saved)
            .unwrap()
            .new_file_design
    );
}
