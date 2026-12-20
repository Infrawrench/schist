//! Photo Development is either an explicit saved workspace or the temporary
//! starting point for a gallery edit. An ordinary open must never inherit
//! the temporary workspace or write it to preferences.
use super::*;
use schist_app_settings::workspaces::{PhotoDisplay, PhotoInspector, PhotoLayout};
use schist_core::DocumentId;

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
    pub reveal_selection: bool,
    /// Tool controls stay out of the initial photo layout until a tool is chosen.
    pub tool_options: bool,
}

impl PhotoView {
    fn automatic(&self, id: Option<DocumentId>, saved_photo: bool) -> bool {
        !saved_photo && id.is_some_and(|id| self.gallery_docs.contains(&id))
    }

    pub(super) fn begin_gallery(&mut self, order: Vec<PhotoSource>) {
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
        if self.gallery_docs.is_empty() {
            self.order.clear();
            self.selected = None;
        }
        self.thumbnails.remove(&id).map(|(_, image)| image)
    }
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
        !self.design_mode() && self.photo_layout().enabled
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
                .cloud_flat_order()
                .into_iter()
                .map(PhotoSource::Cloud)
                .collect();
            self.photo_view.begin_gallery(order);
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let order = self
                    .gallery_flat_order()
                    .into_iter()
                    .filter(|path| !schist_gallery::is_video(path))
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
        self.enter_gallery_editor(cx);
        true
    }

    /// Called *after* a successful open, including when an already-open
    /// sidecar was selected. A failed decode cannot change a tab's layout.
    pub(super) fn enter_gallery_editor(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        self.photo_view.gallery_docs.insert(doc.id);
        self.photo_view.layout.enabled = true;
        self.set_mode(crate::design::WorkspaceMode::Photo, cx);
        self.photo_tab_changed(cx);
    }

    pub(super) fn photo_tab_changed(&mut self, cx: &mut Context<Self>) {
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
        if self.view.photo_layout.enabled {
            let mut next = self.view.clone();
            next.photo_layout.enabled = false;
            if !self.commit_workspace_view(next, cx) {
                return;
            }
        }
        self.stop_gallery_layout(cx);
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
        match key.key.as_str() {
            "left" if index > 0 => self.show_photo(index - 1, cx),
            "right" if index + 1 < count => self.show_photo(index + 1, cx),
            "enter" if grid => self.set_photo_display(PhotoDisplay::Split, cx),
            _ => return false,
        }
        true
    }

    pub(crate) fn show_photo(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.photo_view.selected.is_none() {
            if index < self.tab_count() {
                self.select_tab(index, cx);
            }
            return;
        }
        if self.photo_view.selected == Some(index) {
            return;
        }
        match self.photo_view.order.get(index).cloned() {
            #[cfg(not(target_arch = "wasm32"))]
            Some(PhotoSource::Local(path)) => {
                if !self.view.gallery_hide_nsfw || !self.library.is_flagged(&path) {
                    self.open_from_gallery(path, cx);
                }
            }
            Some(PhotoSource::Cloud(id)) => {
                if let Some(asset) = self.cloud.assets.iter().find(|asset| asset.id == id) {
                    self.cloud_open(asset.clone(), cx);
                }
            }
            None => {}
        }
    }

    pub(crate) fn photo_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.doc.as_ref().and_then(|d| self.photo_source(d.id)),
            Some(PhotoSource::Cloud(_))
        ) {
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
