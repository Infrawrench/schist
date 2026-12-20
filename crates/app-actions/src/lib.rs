//! GPUI action types. Plugin commands and tools are dynamic (registered at
//! runtime), so they route through two data-carrying actions rather than one
//! action type per command.

use gpui::actions;

mod design;
pub mod keymap;
pub use design::DesignCommand;

/// Run a layout command without depending on the raster plugin registry.
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct RunDesignCommand {
    pub command: DesignCommand,
}

/// Run a registered plugin command by id (e.g. "edit.undo").
#[derive(Clone, PartialEq, Debug, serde::Deserialize, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct RunCommand {
    pub id: String,
}

/// Activate a registered tool by id (e.g. "brush").
#[derive(Clone, PartialEq, Debug, serde::Deserialize, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct ActivateTool {
    pub id: String,
}

/// Add an adjustment layer of the named kind.
#[derive(Clone, PartialEq, Debug, serde::Deserialize, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct AddAdjustment {
    pub kind: String,
}

/// Open a registered filter's dialog by id (e.g. "filter.gaussian_blur").
#[derive(Clone, PartialEq, Debug, serde::Deserialize, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct OpenFilter {
    pub id: String,
}

/// Run one of the shell's own menu items. The in-window menu bar calls
/// `panels::run_app_item` directly; the macOS menu bar can only carry
/// actions, so it dispatches this.
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct RunAppItem {
    pub item: AppItem,
}

/// Toggle a viewer overlay or a colour-vision proof by id: "clipping",
/// "focus_peaking", or "vision.<kind>" ("vision.normal",
/// "vision.deuteranopia", …). One data-carrying action, rather than one
/// per overlay, so a user keymap can rebind each as "view:<id>".
#[derive(Clone, PartialEq, Debug, serde::Deserialize, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct ViewOverlay {
    pub id: String,
}

/// Step to the next tool in a toolbar group (Shift + the group's key).
#[derive(Clone, PartialEq, Debug, serde::Deserialize, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct CycleToolGroup {
    pub group: String,
}

/// Set tool opacity (digit keys: 1 => 10% … 0 => 100%).
#[derive(Clone, PartialEq, Debug, serde::Deserialize, gpui::Action)]
#[action(namespace = schist, no_json)]
pub struct SetToolOpacity {
    pub percent: u32,
}

actions!(
    schist,
    [
        ToggleSidePanels,
        NewFile,
        OpenFile,
        SaveFile,
        SaveFileAs,
        CloseTab,
        NextTab,
        PrevTab,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        ZoomActual,
        BrushSmaller,
        BrushLarger,
        SwapColors,
        DefaultColors,
        CancelGesture,
        CommitGesture,
        ShowImageSize,
        ShowCanvasSize,
        ShowPreferences,
        ShowSearch,
        ShowLayerStyle,
        ToggleRulers,
        ToggleGrid,
        ToggleGuides,
        ToggleNotes,
        ToggleExtras,
        ToggleSnap,
        ClearGuides,
        CycleScreenMode,
        TogglePanels,
        ToggleAiPanel,
        ToggleGallery,
        HideApp,
        HideOthers,
        ShowAll,
        Quit,
    ]
);

/// An item in the menu bar that the shell itself handles, as opposed to a
/// plugin command, a filter or an adjustment. Named here rather than in
/// `panels` because [`RunAppItem`] carries one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AppItem {
    Workspaces,
    WorkspaceSave,
    WorkspaceUpdate,
    WorkspaceRename,
    WorkspaceDelete,
    WorkspaceReset,
    WorkspaceStarter(usize),
    WorkspaceSelect(usize),
    #[cfg(not(target_arch = "wasm32"))]
    PhotoMerge,
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    ImageTo3d,
    RecordedActions,
    Search,
    CloudSignIn,
    CloudGenerate,
    CloudBrowse,
    CloudSignOut,
    CloudUpload,
    New,
    Open,
    Close,
    Save,
    SaveAs,
    Quit,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    ZoomActual,
    ImageSize,
    CanvasSize,
    FreeTransform,
    Crop,
    Plugins,
    Export,
    Print,
    #[cfg(not(target_arch = "wasm32"))]
    ContactSheet,
    AssignProfile,
    ConvertProfile,
    ProofColors,
    /// View ▸ Color Vision: 0 is normal vision, then each
    /// `schist_colormgmt::VisionDeficiency::ALL` in order.
    VisionSimulation(u8),
    /// The anomalous kinds' severity: 0 mild, 1 moderate, 2 strong.
    VisionSeverity(u8),
    /// Highlight and shadow clipping warnings, editor and gallery.
    ToggleClipping,
    ToggleFocusPeaking,
    /// Index into the focus-peaking colour choices.
    PeakingColor(u8),
    /// Focus-peaking sensitivity: 0 low, 1 medium, 2 high.
    PeakingSensitivity(u8),
    ToggleRulers,
    ToggleGrid,
    ToggleGuides,
    ToggleNotes,
    ToggleExtras,
    /// Design Mode: show every spread on the pasteboard.
    PasteboardSpread,
    /// Design Mode: show one page at a time.
    PasteboardSinglePage,
    DesignPlace,
    DesignImportPages,
    DesignRefreshLinks,
    DesignOutput,
    DesignTextVariables,
    ToggleSnap,
    ToggleAi,
    ClearGuides,
    ScreenModeItem,
    Preferences,
    CheckForUpdates,
    LayerStyleItem,
    SmartPlaceEmbedded,
    SmartPlaceLinked,
    SmartEditContents,
    SmartReplaceContents,
    SmartRelink,
    SmartUpdateLinked,
    SelectExpand,
    SelectContract,
    SelectBorder,
    SelectSmooth,
    SelectFeatherItem,
    RefineMask,
    RemoveBackground,
    ColorRangeItem,
    ModeRgb,
    ModeGrayscale,
    ModeCmyk,
    ModeLab,
    ModeIndexed,
    AutoTone,
    AutoContrast,
    AutoColor,
    RotateCw,
    RotateCcw,
    Rotate180,
    FlipCanvasH,
    FlipCanvasV,
    Trim,
    /// Apply an adjustment to the pixels rather than adding a layer.
    ApplyAdjustment(schist_core::AdjustmentKind),
    StrokeItem,
    FillItem,
    ContentAwareFill,
    TransformSelection,
    ContentAwareScaleItem,
    FilterGalleryItem,
    ManageModels,
    ManageFonts,
    NewLayerComp,
    ExportArtboards,
    /// File ▸ Export ▸ Animation: the frame animation as GIF/APNG/WebP.
    ExportAnimation,
    /// Play or pause the frame animation.
    ToggleAnimationPlayback,
    ExportSlices,
    /// File ▸ Export ▸ Color Lookup Table: bake the adjustments to `.cube`.
    ExportLut,
    /// The flattened document into the camera roll (iOS only).
    SaveToPhotos,
    RotateViewCw,
    RotateViewCcw,
    ResetView,
    ClearNotes,
    ClearCounts,
    ApplyLayerComp(usize),
    DeleteLayerComp(usize),
    LiquifyItem,
    PuppetWarpItem,
    VanishingPointItem,
    PathFill,
    PathStroke,
    PathToSelection,
    PathDelete,
    /// Show or hide the gallery view. Desktop only; the entries carrying
    /// these are filtered out of the web build's menus. The four below
    /// are never even constructed there — the gallery menus that carry
    /// them are compiled out with the gallery itself.
    OpenGallery,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GalleryAddFolder,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GalleryImportCamera,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GalleryRefresh,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GalleryEditSelected,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GalleryMapFilter,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GalleryFindDuplicates,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GalleryGeotag,
    /// Play the gallery's selection or view as a slideshow.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GallerySlideshow,
    /// Start a new smart album.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    GalleryNewSmartAlbum,
    /// Open the n-th recently opened file. Desktop only — browser paths
    /// are invented per session, so there is nothing to come back to.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    OpenRecent(usize),
}

/// The string [`AddAdjustment`] carries for each adjustment kind. Kept
/// stable: these ids appear in the default keymap.
pub fn adjustment_id(kind: schist_core::AdjustmentKind) -> Option<&'static str> {
    use schist_core::AdjustmentKind::*;
    Some(match kind {
        Levels => "levels",
        Curves => "curves",
        HueSaturation => "hue_saturation",
        BrightnessContrast => "brightness_contrast",
        BlackWhite => "black_white",
        SolidColor => "solid_color",
        GradientFill => "gradient_fill",
        PatternFill => "pattern_fill",
        Invert => "invert",
        Posterize => "posterize",
        Threshold => "threshold",
        ColorBalance => "color_balance",
        Vibrance => "vibrance",
        Exposure => "exposure",
        PhotoFilter => "photo_filter",
        GradientMap => "gradient_map",
        SelectiveColor => "selective_color",
        ChannelMixer => "channel_mixer",
        ColorLookup => "color_lookup",
        // Light is editable on import, but its approximate renderer is
        // not offered as a new adjustment in the creation menu.
        Light => return None,
        // A kind read from a PSD we have no editor for; there is nothing
        // to create one from.
        Other(_) => return None,
    })
}

/// Inverse of [`adjustment_id`].
pub fn adjustment_from_id(id: &str) -> Option<schist_core::AdjustmentKind> {
    schist_adjustments::Params::creatable()
        .iter()
        .copied()
        .find(|&kind| adjustment_id(kind) == Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_creatable_adjustment_has_an_id() {
        // A kind with no id is one the Adjust menu would drop on macOS,
        // where the item has to be carried by an action rather than a
        // closure.
        for &kind in schist_adjustments::Params::creatable() {
            let id =
                adjustment_id(kind).unwrap_or_else(|| panic!("{} has no id", kind.display_name()));
            assert_eq!(adjustment_from_id(id), Some(kind));
        }
    }

    #[test]
    fn default_keymap_adjustment_ids_resolve() {
        // The ids the built-in ⌘L/⌘M/⌘U/⌘I bindings are written with.
        for id in ["levels", "curves", "hue_saturation", "invert"] {
            assert!(adjustment_from_id(id).is_some(), "{id} no longer resolves");
        }
    }
}
