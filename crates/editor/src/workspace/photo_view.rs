//! Photo Development is either an explicit saved workspace or the temporary
//! starting point for a gallery edit. An ordinary open must never inherit
//! the temporary workspace or write it to preferences.
use super::*;
use schist_app_settings::workspaces::{PhotoDisplay, PhotoInspector, PhotoLayout};
use schist_core::DocumentId;

#[derive(Clone, Debug, PartialEq, Eq)]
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
        self.reveal_selection = true;
    }

    pub(super) fn forget(&mut self, id: DocumentId) {
        self.gallery_docs.remove(&id);
        if self.gallery_docs.is_empty() {
            self.order.clear();
            self.selected = None;
        }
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

    /// Same ordering as tab_strip, including the active document's gap.
    /// Parked documents only composite once, rather than on every UI frame.
    pub(crate) fn photo_thumbnails(&mut self) -> Vec<Option<Arc<RenderImage>>> {
        let open: FxHashSet<_> = self
            .doc
            .iter()
            .map(|d| d.id)
            .chain(self.background_tabs.iter().map(|tab| tab.doc.id))
            .collect();
        self.photo_view.thumbnails.retain(|id, (_, image)| {
            if open.contains(id) {
                true
            } else {
                self.retired_images.push(image.clone());
                false
            }
        });
        let active = self.document_thumbnail();
        let mut parked = self.background_tabs.iter();
        (0..self.tab_count())
            .map(|index| {
                if index == self.active_tab {
                    return active.clone();
                }
                let doc = &parked.next()?.doc;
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
            })
            .collect()
    }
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
        photo.forget(id);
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
