//! Photo Development is either an explicit saved workspace or the temporary
//! starting point for a gallery edit. An ordinary open must never inherit
//! the temporary workspace or write it to preferences.
use super::*;
use schist_app_settings::workspaces::{PhotoDisplay, PhotoInspector, PhotoLayout};
use schist_core::DocumentId;

/// Navigation from the filmstrip may be superseded before decoding finishes.
/// An explicit open is always kept, even if a later open finishes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GalleryTarget {
    Photo,
    Editor,
    Preview,
}

impl GalleryTarget {
    /// Reuse the first decode or download. An explicit open promotes a
    /// preview, but moving through the strip cannot demote an explicit open.
    pub(super) fn start_open<K>(
        self,
        entry: std::collections::hash_map::Entry<'_, K, Self>,
    ) -> bool {
        use std::collections::hash_map::Entry;
        match entry {
            Entry::Vacant(entry) => {
                entry.insert(self);
                true
            }
            Entry::Occupied(mut entry) => {
                if self != Self::Preview {
                    entry.insert(self);
                }
                false
            }
        }
    }
}

/// Keep the capture and destination attached to a possible HEIF retry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GalleryOpen {
    pub(super) original: PathBuf,
    pub(super) target: GalleryTarget,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PhotoSource {
    #[cfg(not(target_arch = "wasm32"))]
    Local(PathBuf),
    Cloud(String),
}

#[derive(Default)]
pub(crate) struct PhotoView {
    /// Only documents actually opened from a gallery use its temporary layout.
    gallery_docs: FxHashSet<DocumentId>,
    /// Per-document overrides leave saved workspaces and other tabs intact.
    full_docs: FxHashSet<DocumentId>,
    /// Only one clean, implicitly opened photo needs to stay decoded.
    preview: Option<DocumentId>,
    pub(super) requested: Option<PhotoSource>,
    layout: PhotoLayout,
    pub(super) hide_inspector: bool,
    pub(super) rulers: bool,
    previous_tool: Option<&'static str>,
    /// Filtered grid order at entry, kept across the gallery's memory trim.
    pub(super) order: Vec<PhotoSource>,
    pub(super) selected: Option<usize>,
    thumbnails: FxHashMap<DocumentId, (u64, Arc<RenderImage>)>,
    pub(super) draft: Option<super::photo_adjustments::Draft>,
    pub histogram: Option<(gpui::ImageId, Arc<[[f32; 128]; 3]>)>,
    pub sections: FxHashSet<&'static str>,
    pub scroll: gpui::ScrollHandle,
    pub detail_map: schist_map_view::MapState,
    pub place: Option<String>,
    pub reveal_selection: bool,
    /// Tool controls stay out of the initial photo layout until a tool is chosen.
    pub tool_options: bool,
}

impl PhotoView {
    fn navigation_index(&self) -> Option<usize> {
        self.requested
            .as_ref()
            .and_then(|source| self.order.iter().position(|item| item == source))
            .or(self.selected)
    }

    fn automatic(&self, id: Option<DocumentId>, saved_photo: bool) -> bool {
        !saved_photo
            && id.is_some_and(|id| self.gallery_docs.contains(&id) && !self.full_docs.contains(&id))
    }

    pub(super) fn begin_gallery(&mut self, order: Vec<PhotoSource>) {
        self.requested = None;
        self.layout = PhotoLayout {
            enabled: true,
            ..Default::default()
        };
        self.hide_inspector = false;
        self.rulers = false;
        self.order = order;
        self.selected = None;
        self.tool_options = false;
        self.sections.clear();
        self.reveal_selection = true;
    }

    pub(super) fn forget(&mut self, id: DocumentId) -> Option<Arc<RenderImage>> {
        self.gallery_docs.remove(&id);
        self.full_docs.remove(&id);
        if self.preview == Some(id) {
            self.preview = None;
        }
        if self.gallery_docs.is_empty() {
            self.order.clear();
            self.selected = None;
        }
        self.thumbnails.remove(&id).map(|(_, image)| image)
    }
}

fn can_release_preview(doc: &Document) -> bool {
    !doc.dirty && !doc.history.can_undo() && !doc.history.can_redo()
}

impl Workspace {
    pub(super) fn canvas_surround(&self) -> u32 {
        if self.photo_workspace() {
            crate::panels::photo::VIEWER_BG
        } else {
            crate::ui::palette().canvas_bg
        }
    }

    pub(crate) fn automatic_photo(&self) -> bool {
        !self.design_mode()
            && self.photo_view.automatic(
                self.doc.as_ref().map(|doc| doc.id),
                self.view.photo_layout.enabled,
            )
    }

    pub(crate) fn photo_layout(&self) -> &PhotoLayout {
        if self.automatic_photo() {
            &self.photo_view.layout
        } else {
            &self.view.photo_layout
        }
    }

    pub(crate) fn photo_workspace(&self) -> bool {
        !self.design_mode()
            && self.photo_layout().enabled
            && !self
                .doc
                .as_ref()
                .is_some_and(|doc| self.photo_view.full_docs.contains(&doc.id))
    }

    pub(crate) fn rulers_shown(&self) -> bool {
        if self.automatic_photo() {
            self.photo_view.rulers
        } else {
            self.view.rulers
        }
    }

    pub(super) fn photo_source(&self, id: DocumentId) -> Option<PhotoSource> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = self.library.edit_backings.get(&id) {
            return Some(PhotoSource::Local(path.clone()));
        }
        self.cloud
            .docs
            .get(&id)
            .map(|doc| PhotoSource::Cloud(doc.asset.id.clone()))
    }

    pub(super) fn remember_gallery_order(&mut self) {
        if !self.gallery_open() {
            return;
        }
        if self.cloud.show {
            let order = self
                .cloud_grouped()
                .into_iter()
                .flat_map(|(_, _, assets)| assets)
                .filter(|a| schist_gallery::scan::layout_extension(a.name.as_ref()).is_none())
                .map(|a| PhotoSource::Cloud(a.id))
                .collect();
            self.photo_view.begin_gallery(order);
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let order = self
                    .gallery_flat_order()
                    .into_iter()
                    .filter(|path| {
                        !schist_gallery::is_video(path)
                            && schist_gallery::scan::layout_extension(path).is_none()
                    })
                    .map(PhotoSource::Local)
                    .collect();
                self.photo_view.begin_gallery(order);
            }
        }
        self.panels_overlay_open = false;
    }

    /// Reuse an open edit, including its unsaved changes and undo history.
    pub(super) fn reopen_gallery_document(
        &mut self,
        id: DocumentId,
        target: GalleryTarget,
        cx: &mut Context<Self>,
    ) -> bool {
        let index = if self.doc.as_ref().is_some_and(|doc| doc.id == id) {
            self.active_tab
        } else if let Some(parked) = self.background_tabs.iter().position(|tab| tab.doc.id == id) {
            parked + usize::from(parked >= self.active_tab)
        } else {
            return false;
        };
        self.remember_gallery_order();
        if self.gallery_open() {
            self.gallery_back_to_editor(cx);
        }
        self.select_tab(index, cx);
        self.enter_gallery_editor(target, false, cx);
        true
    }

    /// Called *after* a successful open, including when an already-open
    /// sidecar was selected. A failed decode cannot change a tab's layout.
    pub(super) fn enter_gallery_editor(
        &mut self,
        target: GalleryTarget,
        new: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.doc.as_ref().map(|doc| doc.id) else {
            return;
        };
        self.photo_view.requested = None;
        self.photo_view.gallery_docs.insert(id);
        self.photo_view.layout.enabled = true;
        self.set_mode(crate::design::WorkspaceMode::Photo, cx);

        let previous = self.photo_view.preview.take();
        if target == GalleryTarget::Preview && (new || previous == Some(id)) {
            self.photo_view.preview = Some(id);
        }
        if target == GalleryTarget::Editor {
            self.full_editor(cx);
        } else {
            self.photo_view.full_docs.remove(&id);
            self.photo_tab_changed(cx);
        }
        // Wait for a successful replacement before releasing the previous
        // preview. Never close an explicit tab or discard either undo stack.
        if let Some(old) = previous.filter(|old| *old != id) {
            if let Some(parked) = self.background_tabs.iter().position(|tab| {
                tab.doc.id == old
                    && can_release_preview(&tab.doc)
                    && self.photo_source(old).is_some()
                    && self
                        .cloud
                        .docs
                        .get(&old)
                        .is_none_or(|d| !d.detached && !d.sending && d.saved == d.generation)
            }) {
                self.close_tab(parked + usize::from(parked >= self.active_tab), cx);
            }
        }
    }

    pub(super) fn accept_gallery_open(
        &mut self,
        target: GalleryTarget,
        source: PhotoSource,
    ) -> bool {
        if target != GalleryTarget::Preview {
            return true;
        }
        if self.photo_view.requested.as_ref() != Some(&source) {
            return false;
        }
        self.photo_view.requested = None;
        self.photo_workspace() && !self.gallery_open()
    }

    pub(super) fn photo_tab_changed(&mut self, cx: &mut Context<Self>) {
        self.photo_view.requested = None;
        if !self.photo_workspace() {
            return;
        }
        self.photo_view.selected = self
            .doc
            .as_ref()
            .and_then(|doc| self.photo_source(doc.id))
            .and_then(|source| {
                self.photo_view
                    .order
                    .iter()
                    .position(|item| *item == source)
            });
        self.pending_fit = true;
        self.photo_view.reveal_selection = true;
        if self.automatic_photo() && self.photo_view.previous_tool.is_none() {
            // A first drag should pan the photograph, never paint on it.
            self.photo_view.previous_tool = Some(self.editor.active_tool);
            let status = self.status.clone();
            self.activate_tool("hand", cx);
            self.status = status;
        }
        cx.notify();
    }

    /// on_document_leave has already cancelled the departing tab's gestures.
    pub(super) fn restore_gallery_tool(&mut self) {
        if let Some(tool) = self.photo_view.previous_tool.take() {
            self.editor.active_tool = tool;
        }
    }

    pub(super) fn stop_gallery_layout(&mut self, cx: &mut Context<Self>) {
        self.photo_view.gallery_docs.clear();
        self.photo_view.full_docs.clear();
        self.photo_view.preview = None;
        self.photo_view.requested = None;
        self.photo_view.order.clear();
        self.photo_view.selected = None;
        self.photo_view.tool_options = false;
        if let Some(tool) = self.photo_view.previous_tool.take() {
            self.activate_tool(tool, cx);
        }
        self.pending_fit = true;
        cx.notify();
    }

    pub(crate) fn full_editor(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.doc.as_ref().map(|doc| doc.id) else {
            return;
        };
        self.commit_focused_field();
        self.cancel_photo_preview();
        self.photo_view.full_docs.insert(id);
        self.photo_view.requested = None;
        if self.photo_view.preview == Some(id) {
            self.photo_view.preview = None;
        }
        if let Some(tool) = self.photo_view.previous_tool.take() {
            self.activate_tool(tool, cx);
        }
        self.pending_fit = true;
        cx.notify();
    }

    pub(crate) fn set_photo_display(&mut self, display: PhotoDisplay, cx: &mut Context<Self>) {
        if self.automatic_photo() {
            self.photo_view.layout.display = display;
            self.pending_fit = true;
            cx.notify();
        } else {
            let mut next = self.view.clone();
            next.photo_layout.display = display;
            if !self.commit_workspace_view(next, cx) {
                return;
            }
        }
        self.photo_view.reveal_selection = true;
    }

    pub(crate) fn set_photo_inspector(
        &mut self,
        inspector: PhotoInspector,
        cx: &mut Context<Self>,
    ) {
        self.commit_focused_field();
        if self.automatic_photo() {
            self.photo_view.layout.inspector = inspector;
            cx.notify();
        } else {
            let mut next = self.view.clone();
            next.photo_layout.inspector = inspector;
            self.commit_workspace_view(next, cx);
        }
    }

    /// Open the gallery's persisted bucket, including smart membership.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn open_photo_bucket(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.library.buckets.len() {
            return;
        }
        self.cloud.show = false;
        self.library.bucket_filter = Some(index);
        self.library.folder_filter = None;
        self.library.person_filter = None;
        self.library.map_view = false;
        self.library.viewer = None;
        self.library.video = None;
        self.library.comparison = None;
        self.close_similar_review();
        if self.library.tethered.open {
            self.close_tethered(cx);
        }
        self.library.selected.clear();
        if !self.library.open {
            self.toggle_gallery(cx);
        }
        self.gallery_search_clear(cx);
        cx.notify();
    }

    /// A gallery edit keeps the order the user saw, including their
    /// search and album filters. A saved Photo workspace can also be
    /// used with plain documents, in which case it browses open tabs.
    pub(crate) fn photo_position(&self) -> (usize, usize) {
        match self.photo_view.selected {
            Some(index) => (index, self.photo_view.order.len()),
            None => (self.active_tab, self.tab_count()),
        }
    }

    pub(super) fn photo_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.photo_workspace() || self.gallery_open() || self.spotlight.open {
            return false;
        }
        let key = &event.keystroke;
        let m = key.modifiers;
        if m.platform || m.control || m.alt {
            return false;
        }
        if let Some(field) = self.focused_field {
            return key.key == "tab" && self.tab_photo_number(field, m.shift);
        }
        let grid = self.photo_layout().display == PhotoDisplay::Browser;
        if m.shift || (!grid && self.editor.active_tool != "hand") {
            return false;
        }
        let (index, count) = self.photo_position();
        let index = self.photo_view.navigation_index().unwrap_or(index);
        match key.key.as_str() {
            "left" if index > 0 => self.show_photo(index - 1, cx),
            "right" if index + 1 < count => self.show_photo(index + 1, cx),
            "enter" if grid => self.set_photo_display(PhotoDisplay::Split, cx),
            _ => return false,
        }
        true
    }

    pub(crate) fn open_photo_in_editor(&mut self, index: usize, cx: &mut Context<Self>) {
        self.open_photo_at(index, GalleryTarget::Editor, cx);
    }

    pub(crate) fn show_photo(&mut self, index: usize, cx: &mut Context<Self>) {
        self.open_photo_at(index, GalleryTarget::Preview, cx);
    }

    fn open_photo_at(&mut self, index: usize, target: GalleryTarget, cx: &mut Context<Self>) {
        self.photo_view.requested = None;
        if self.photo_view.selected.is_none() {
            if index < self.tab_count() {
                self.select_tab(index, cx);
                if target == GalleryTarget::Editor {
                    self.full_editor(cx);
                }
            }
            return;
        }
        if self.photo_view.selected == Some(index) {
            if target == GalleryTarget::Editor {
                self.full_editor(cx);
            }
            return;
        }
        let source = self.photo_view.order.get(index).cloned();
        if target == GalleryTarget::Preview {
            self.photo_view.requested = source.clone();
        }
        match source {
            #[cfg(not(target_arch = "wasm32"))]
            Some(PhotoSource::Local(path)) => {
                if !self.view.gallery_hide_nsfw || !self.library.is_flagged(&path) {
                    self.open_gallery_photo(path, target, cx);
                }
            }
            Some(PhotoSource::Cloud(id)) => {
                if let Some(asset) = self.cloud.assets.iter().find(|asset| asset.id == id) {
                    self.cloud_open_in(asset.clone(), target, cx);
                }
            }
            None => {}
        }
    }

    pub(crate) fn photo_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.photo_view.requested = None;
        let source = self.doc.as_ref().and_then(|d| self.photo_source(d.id));
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(PhotoSource::Local(path)) = &source {
            if self.library.selected.last() != Some(path) {
                self.library.select_single(path.clone());
            }
        }
        if let Some(PhotoSource::Cloud(id)) = source {
            if self.cloud.selected.last() != Some(&id) {
                self.cloud_select_single(id);
            }
            self.cloud_set_visible(true);
            cx.notify();
        } else {
            crate::panels::run_app_item(
                self,
                if cfg!(target_arch = "wasm32") {
                    crate::actions::AppItem::CloudBrowse
                } else {
                    crate::actions::AppItem::OpenGallery
                },
                window,
                cx,
            );
        }
    }

    /// Composite a parked tab only when its thumbnail enters the viewport.
    fn photo_tab_thumbnail(&mut self, index: usize) -> Option<Arc<RenderImage>> {
        if index == self.active_tab {
            return self.document_thumbnail();
        }
        let doc = &self
            .background_tabs
            .get(index - usize::from(index > self.active_tab))?
            .doc;
        if let Some((revision, image)) = self.photo_view.thumbnails.get(&doc.id) {
            if *revision == doc.revision {
                return Some(image.clone());
            }
        }
        let image = super::chrome::make_thumbnail(doc, &mut TileCache::new())?;
        if let Some((_, old)) = self
            .photo_view
            .thumbnails
            .insert(doc.id, (doc.revision, image.clone()))
        {
            self.retired_images.push(old);
        }
        Some(image)
    }

    /// Only ask the local and cloud thumbnail workers for this slice.
    /// Open documents take precedence so unsaved edits are visible.
    pub(crate) fn photo_cells(
        &mut self,
        visible: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<PhotoCell> {
        let mut open = FxHashMap::default();
        let mut parked = self.background_tabs.iter();
        let mut tabs = Vec::with_capacity(self.tab_count());
        for index in 0..self.tab_count() {
            let doc = if index == self.active_tab {
                self.doc.as_ref()
            } else {
                parked.next().map(|tab| &tab.doc)
            };
            if let Some(doc) = doc {
                if let Some(source) = self.photo_source(doc.id) {
                    open.insert(source, index);
                }
                tabs.push((doc.title.clone(), doc.dirty));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.library.begin_thumb_frame();
        #[cfg(not(target_arch = "wasm32"))]
        let mut queued = false;
        let mut cells = Vec::with_capacity(visible.len());
        for index in visible {
            let source = self
                .photo_view
                .selected
                .and_then(|_| self.photo_view.order.get(index));
            let tab = match source {
                Some(source) => open.get(source).copied(),
                None => Some(index),
            };
            let mut cell = PhotoCell {
                index,
                tab,
                ..Default::default()
            };
            if let Some((tab, (title, dirty))) = tab.and_then(|i| tabs.get(i).map(|v| (i, v))) {
                cell.title = title.clone();
                cell.dirty = *dirty;
                cell.image = self.photo_tab_thumbnail(tab);
            } else if let Some(source) = source {
                match source {
                    #[cfg(not(target_arch = "wasm32"))]
                    PhotoSource::Local(path) => {
                        if let Some(entry) = self.library.entry_of(path).cloned().filter(|_| {
                            !self.view.gallery_hide_nsfw || !self.library.is_flagged(path)
                        }) {
                            cell.title = schist_gallery::variants::display_name(path);
                            queued |= self.library.note_visible(&entry);
                            cell.image = self.library.thumb(&entry);
                        }
                    }
                    PhotoSource::Cloud(id) => {
                        if let Some(asset) = self.cloud.assets.iter().find(|a| &a.id == id) {
                            self.cloud.strip_wanted.insert(id.clone());
                            cell.title = asset.name.clone();
                            cell.image = self
                                .cloud
                                .thumbnails
                                .get(id)
                                .filter(|(revision, _)| *revision == asset.revision)
                                .map(|(_, image)| image.clone());
                        }
                    }
                }
            }
            cells.push(cell);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if queued {
            self.kick_thumb_loader(cx);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = cx;
        cells
    }
}

#[derive(Default)]
pub(crate) struct PhotoCell {
    pub index: usize,
    pub tab: Option<usize>,
    pub title: String,
    pub dirty: bool,
    pub image: Option<Arc<RenderImage>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gallery_tabs_get_the_temporary_split_layout() {
        let mut photo = PhotoView::default();
        let id = DocumentId(10);
        photo.begin_gallery(vec![PhotoSource::Cloud("one".into())]);
        assert!(!photo.automatic(Some(id), false));
        photo.gallery_docs.insert(id);
        assert!(photo.automatic(Some(id), false));
        photo.full_docs.insert(id);
        assert!(!photo.automatic(Some(id), false));
        photo.full_docs.remove(&id);
        assert!(!photo.automatic(Some(id), true));
        assert!(!photo.automatic(Some(DocumentId(11)), false));
        assert!(!photo.automatic(None, false));
        assert!(photo.layout.enabled);
        assert_eq!(photo.layout.display, PhotoDisplay::Split);
        assert_eq!(photo.layout.inspector, PhotoInspector::Adjustments);
        assert!(!photo.hide_inspector && !photo.rulers && !photo.tool_options);
        assert!(photo.forget(id).is_none());
        assert!(!photo.automatic(Some(id), false));
        assert!(photo.order.is_empty());
    }

    #[test]
    fn an_explicit_editor_request_survives_a_later_preview_of_the_same_photo() {
        use GalleryTarget::{Editor, Photo, Preview};
        let mut pending = FxHashMap::default();
        assert!(Preview.start_open(pending.entry("a")));
        assert!(!Editor.start_open(pending.entry("a")));
        assert!(!Preview.start_open(pending.entry("a")));
        assert_eq!(pending["a"], Editor);
        assert!(Photo.start_open(pending.entry("b")));
        assert!(!Preview.start_open(pending.entry("b")));
        assert_eq!(pending["b"], Photo);
        assert!(!Editor.start_open(pending.entry("b")));
        assert_eq!(pending["b"], Editor);
    }

    #[test]
    fn rapid_navigation_steps_from_the_requested_photo() {
        let mut view = PhotoView::default();
        view.begin_gallery(vec![
            PhotoSource::Cloud("one".into()),
            PhotoSource::Cloud("two".into()),
        ]);
        view.selected = Some(0);
        assert_eq!(view.navigation_index(), Some(0));
        view.requested = Some(view.order[1].clone());
        assert_eq!(view.navigation_index(), Some(1));
        assert_eq!(view.selected, Some(0));
        view.begin_gallery(Vec::new());
        assert_eq!(view.navigation_index(), None);
    }

    #[test]
    fn browsing_cannot_discard_edits_or_either_history_stack() {
        use schist_core::{Layer, LayerPath};
        let mut doc = Document::new("preview", 8, 8, Depth::Eight);
        doc.mark_saved();
        assert!(can_release_preview(&doc));
        let mut edit = doc.begin_edit("test");
        edit.insert_layer(LayerPath(vec![0]), Layer::new_raster("second"));
        edit.commit();
        assert!(!can_release_preview(&doc));
        doc.undo().unwrap();
        assert!(!doc.dirty && !can_release_preview(&doc));
        doc.redo().unwrap();
        doc.mark_saved();
        assert!(!doc.dirty && !can_release_preview(&doc));
    }

    #[test]
    fn opening_from_the_grid_resets_transient_controls() {
        let mut photo = PhotoView {
            hide_inspector: true,
            rulers: true,
            tool_options: true,
            ..Default::default()
        };
        photo.layout.display = PhotoDisplay::Browser;
        photo.layout.inspector = PhotoInspector::Info;
        photo.begin_gallery(Vec::new());
        assert!(!photo.hide_inspector && !photo.rulers && !photo.tool_options);
        assert_eq!(photo.layout.display, PhotoDisplay::Split);
        assert_eq!(photo.layout.inspector, PhotoInspector::Adjustments);
    }
}
