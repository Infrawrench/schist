//! Documents and tabs: creating, opening, saving, closing.

use super::*;
use schist_i18n::{t, tf};

impl Workspace {
    // ----- document lifecycle -----

    #[cfg(target_arch = "wasm32")]
    pub(super) fn install_file_drop_listener(&mut self, cx: &mut Context<Self>) {
        use futures::StreamExt as _;
        let (listener, mut drops) = match crate::web::listen_for_file_drops() {
            Ok(subscription) => subscription,
            Err(error) => {
                log::warn!("Could not install file drop listener: {error:#}");
                return;
            }
        };
        self.file_drop_listener = Some(listener);
        cx.spawn(async move |this, cx| {
            while let Some(files) = drops.next().await {
                let mut paths = Vec::with_capacity(files.len());
                let mut errors = Vec::new();
                for file in files {
                    match crate::web::import_dropped_file(file).await {
                        Ok(path) => paths.push(path),
                        Err(error) => errors.push(error),
                    }
                }
                if this
                    .update(cx, |ws, cx| {
                        if !paths.is_empty() {
                            ws.handle_dropped_paths(paths, cx);
                        }
                        if !errors.is_empty() {
                            ws.status =
                                tf!("workspace.docs.open_failed", error = errors.join("; ")).into();
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// File ▸ New: the preset picker. A preset creates on the spot;
    /// Custom… goes on to the full dialog.
    pub fn open_new_file_picker(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(target_arch = "wasm32"))]
        let clipboard = Arc::new(NewFileClipboard::from_entries(
            schist_app_platform::clipboard::read_clipboard_entries(cx),
        ));
        #[cfg(target_arch = "wasm32")]
        let clipboard = Arc::new(NewFileClipboard::default());
        self.open_modal(
            Modal::NewFilePicker {
                clipboard: clipboard.clone(),
                importing: false,
                error: None,
            },
            cx,
        );
        #[cfg(target_arch = "wasm32")]
        {
            // Start the browser request during the gesture that opened New.
            let read = crate::web::read_clipboard_entries();
            cx.spawn(async move |this, cx| {
                let entries = read.await;
                this.update(cx, |ws, cx| {
                    if let Some(Modal::NewFilePicker {
                        clipboard: current, ..
                    }) = &mut ws.modal
                    {
                        if Arc::ptr_eq(current, &clipboard) {
                            *current = Arc::new(NewFileClipboard::from_entries(entries));
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// The full new-document dialog (the picker's Custom…). Photoshop
    /// asks for the settings before creating anything, so this only
    /// opens the dialog; `create_document` runs on Create.
    pub fn open_new_document_dialog(&mut self, cx: &mut Context<Self>) {
        self.open_modal(
            Modal::NewDocument {
                name: self.next_untitled_name(),
                width: 1280,
                height: 800,
                resolution: 72.0,
                mode: ColorMode::Rgb,
                depth: Depth::Eight,
                background: NewDocBackground::White,
            },
            cx,
        );
    }

    /// "Untitled-1", "Untitled-2", ... skipping names an open tab uses.
    pub(super) fn next_untitled_name(&self) -> String {
        let taken = self.tab_strip();
        (1..)
            .map(|n| tf!("common.untitled_n", n = n))
            .find(|name| !taken.iter().any(|(title, _)| title.as_ref() == name))
            .unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_document(
        &mut self,
        name: &str,
        width: u32,
        height: u32,
        resolution: f32,
        mode: ColorMode,
        depth: Depth,
        background: NewDocBackground,
    ) {
        self.rebuild_tool_groups();
        let width = width.clamp(1, 30000);
        let height = height.clamp(1, 30000);
        let name = name.trim();
        let mut doc = Document::new(
            if name.is_empty() {
                t("common.untitled")
            } else {
                name
            },
            width,
            height,
            depth,
        );
        doc.resolution_dpi = resolution.max(1.0);
        doc.mode = mode;
        let component = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        let fill = match background {
            NewDocBackground::White => Some([255, 255, 255, 255]),
            NewDocBackground::Black => Some([0, 0, 0, 255]),
            NewDocBackground::BackgroundColor => {
                let c = self.editor.background;
                Some([component(c.r), component(c.g), component(c.b), 255])
            }
            NewDocBackground::Transparent => None,
        };
        // A filled start is "Background", a transparent one an ordinary
        // "Layer 1", as in Photoshop.
        let mut layer = Layer::new_raster(if fill.is_some() {
            t("common.background_layer").to_string()
        } else {
            tf!("common.layer_n", n = 1)
        });
        if let Some(rgba) = fill {
            let buf = rgba.repeat(width as usize * height as usize);
            blit_rgba8(
                &mut layer.as_raster_mut().unwrap().tiles,
                depth,
                IntRect::from_size(width, height),
                &buf,
            );
        }
        doc.push_layer(layer);
        doc.mark_saved();
        self.open_in_tab(doc, false);
    }

    /// Open `doc` in a new tab and switch to it. An untouched Untitled in
    /// the active slot is replaced instead, so opening a file right after
    /// launch doesn't leave a blank tab behind.
    pub fn install_document(&mut self, doc: Document) {
        self.open_in_tab(doc, true);
    }

    pub(super) fn open_in_tab(&mut self, mut doc: Document, replace_pristine: bool) {
        self.cloud.show = false;
        // A document arriving is what ends the gallery: whether it came
        // from File ▸ New, a gallery double-click or a crash recovery,
        // the editor is where it lives — and its memory goes with it.
        #[cfg(not(target_arch = "wasm32"))]
        if self.library.open {
            self.library.open = false;
            self.drop_slideshow();
            self.library.shed_memory();
        }
        // Photoshop's History Brush paints back from the state the file
        // was opened in, so that is what gets snapshotted here.
        doc.snapshot_history_source();
        let pristine = replace_pristine
            && self.doc.as_ref().is_some_and(|d| {
                d.path.is_none()
                    && !self.cloud.docs.contains_key(&d.id)
                    && !d.dirty
                    && !d.history.can_undo()
            });
        if !pristine {
            self.stash_active_tab();
            self.active_tab = self.background_tabs.len();
        } else {
            self.leave_tool_document();
        }
        self.doc = Some(doc);
        // Imported effects have settings but no styled raster yet. Build
        // it before the first canvas, navigator or export composite.
        self.refresh_layer_styles();
        self.reset_per_document_caches();
        self.zoom = 1.0;
        self.offset = point(px(40.0), px(40.0));
        // Fit now when the canvas has a size, and again on the first
        // real paint regardless: opened from the gallery (or at boot)
        // the canvas has never laid out, and fitting against zero — or
        // stale — bounds left a 12-megapixel photo at 100%, top-left.
        self.fit_to_view();
        self.pending_fit = true;
    }

    // ----- tabs -----

    pub fn tab_count(&self) -> usize {
        self.background_tabs.len() + self.doc.is_some() as usize
    }

    pub fn active_tab(&self) -> usize {
        self.active_tab
    }

    /// Title and dirty flag of every tab, in tab-strip order.
    pub fn tab_strip(&self) -> Vec<(SharedString, bool)> {
        let mut out = Vec::with_capacity(self.tab_count());
        let mut parked = self.background_tabs.iter();
        for index in 0..self.tab_count() {
            let active_doc = (index == self.active_tab)
                .then_some(self.doc.as_ref())
                .flatten();
            let (title, dirty) = if let Some(doc) = active_doc {
                (doc.title.clone(), doc.dirty)
            } else if let Some(tab) = parked.next() {
                (tab.doc.title.clone(), tab.doc.dirty)
            } else {
                continue;
            };
            out.push((title.into(), dirty));
        }
        out
    }

    /// Park the active document, view transform and all, back into the
    /// tab list at its current position.
    pub(super) fn stash_active_tab(&mut self) {
        self.discard_stack_filter_for_document_change();
        self.leave_tool_document();
        if let Some(doc) = self.doc.take() {
            let at = self.active_tab.min(self.background_tabs.len());
            self.background_tabs.insert(
                at,
                DocTab {
                    doc,
                    zoom: self.zoom,
                    offset: self.offset,
                    rotation: self.rotation,
                },
            );
        }
    }

    fn leave_tool_document(&mut self) {
        self.cancel_photo_preview();
        if self
            .focused_field
            .is_some_and(|id| id.starts_with("photo-"))
        {
            self.commit_focused_field();
        }
        if let (Some(doc), Some(tool)) = (
            self.doc.as_mut(),
            self.registry.tool_mut(self.editor.active_tool),
        ) {
            tool.on_document_leave(&mut ToolCtx {
                doc,
                state: &mut self.editor,
            });
        }
        self.restore_gallery_tool();
        self.pointer_down = false;
    }

    /// Check a parked tab out onto the canvas, restoring its view.
    pub(super) fn wake_tab(&mut self, tab: DocTab) {
        self.doc = Some(tab.doc);
        self.zoom = tab.zoom;
        self.editor.zoom = tab.zoom;
        self.offset = tab.offset;
        self.rotation = tab.rotation;
        self.reset_per_document_caches();
    }

    /// Drop every cache keyed by document state. Revision and selection
    /// generation counters restart per document, so caches tagged with
    /// them (nav thumbnail, selection outline) must go too or a collision
    /// would show the previous document's pixels.
    pub(super) fn reset_per_document_caches(&mut self) {
        self.retired_images
            .extend(self.mask_thumbs.drain().map(|(_, (_, image))| image));
        self.rebuild_color_transforms();
        self.cache.invalidate_all();
        self.display_tiles.clear();
        self.prefetch_queue.clear();
        self.invalidate_viewport_image();
        if let Some(old) = self.preview.image.take() {
            self.retired_images.push(old);
        }
        self.preview = Preview::default();
        self.selection_outline = None;
        if let Some((_, old)) = self.nav_thumb.take() {
            self.retired_images.push(old);
        }
        self.filter_preview = None;
        self.filter_canvas = Default::default();
        self.stack_filter_session = None;
        self.dragging_guide = None;
    }

    /// Make the document at `index` the one on the canvas.
    pub fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.doc.is_some() && index == self.active_tab {
            return;
        }
        self.stash_active_tab();
        if self.background_tabs.is_empty() {
            return;
        }
        let index = index.min(self.background_tabs.len() - 1);
        let tab = self.background_tabs.remove(index);
        self.active_tab = index;
        self.wake_tab(tab);
        self.photo_tab_changed(cx);
        cx.notify();
    }

    /// Step to an adjacent tab, wrapping at the ends.
    pub fn cycle_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.tab_count();
        if count < 2 {
            return;
        }
        let next = (self.active_tab as isize + delta).rem_euclid(count as isize) as usize;
        self.select_tab(next, cx);
    }

    /// Close a tab, asking about unsaved changes first. A dirty tab is
    /// brought to the front so the prompt is about what's on screen.
    pub fn request_close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.design_mode() {
            self.request_design_transition(crate::design::lifecycle::Transition::Close, cx);
            return;
        }
        let dirty = self.tab_strip().get(index).is_some_and(|(_, dirty)| *dirty);
        if dirty {
            self.select_tab(index, cx);
            self.open_modal(Modal::ConfirmCloseTab, cx);
        } else {
            self.close_tab(index, cx);
        }
    }

    /// Index of the first tab with unsaved changes, if any.
    pub fn first_dirty_tab(&self) -> Option<usize> {
        self.tab_strip().iter().position(|(_, dirty)| *dirty)
    }

    /// Begin quitting: prompt for each dirty tab, then quit.
    ///
    /// The window's `should_close` hook is synchronous and the prompt is
    /// not, so quitting is vetoed and resumed here once the prompts are
    /// answered.
    pub fn request_quit(&mut self, cx: &mut Context<Self>) {
        self.commit_focused_field();
        if self.design.lifecycle.dirty(&self.design.document) {
            self.pending_quit = true;
            self.request_design_transition(crate::design::lifecycle::Transition::Quit, cx);
            return;
        }
        match self.first_dirty_tab() {
            Some(index) => {
                self.pending_quit = true;
                self.set_mode(crate::design::WorkspaceMode::Photo, cx);
                self.select_tab(index, cx);
                self.open_modal(Modal::ConfirmCloseTab, cx);
            }
            None => {
                self.pending_quit = false;
                cx.quit();
            }
        }
    }

    /// The user backed out of one of the prompts, so the quit is off.
    pub fn cancel_quit(&mut self) {
        self.pending_quit = false;
    }

    /// Continue a quit after a tab was saved or discarded: prompt for the
    /// next dirty tab, or quit once none are left. A no-op when the user
    /// is just closing a tab.
    pub fn resume_quit(&mut self, cx: &mut Context<Self>) {
        if self.pending_quit {
            self.request_quit(cx);
        }
    }

    /// Close tab `index` outright, discarding any unsaved changes. Closing
    /// the last tab leaves an empty workspace.
    pub fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.doc.is_none() {
            return;
        }
        if index == self.active_tab {
            self.leave_tool_document();
            if let Some(doc) = self.doc.take() {
                self.retired_images.extend(self.photo_view.forget(doc.id));
                self.forget_smart_contents(doc.id);
                self.remove_recovery_for(doc.id);
                #[cfg(not(target_arch = "wasm32"))]
                self.forget_backing(doc.id);
                self.cloud_close_document(doc.id);
            }
            if self.background_tabs.is_empty() {
                self.active_tab = 0;
            } else {
                // The tab to the right slides into the closed slot; at
                // the end, fall back to the new last tab.
                let next = index.min(self.background_tabs.len() - 1);
                let tab = self.background_tabs.remove(next);
                self.active_tab = next;
                self.wake_tab(tab);
            }
        } else if index < self.tab_count() {
            let parked = if index < self.active_tab {
                index
            } else {
                index - 1
            };
            let tab = self.background_tabs.remove(parked);
            self.retired_images
                .extend(self.photo_view.forget(tab.doc.id));
            self.forget_smart_contents(tab.doc.id);
            self.remove_recovery_for(tab.doc.id);
            #[cfg(not(target_arch = "wasm32"))]
            self.forget_backing(tab.doc.id);
            self.cloud_close_document(tab.doc.id);
            if index < self.active_tab {
                self.active_tab -= 1;
            }
        } else {
            return;
        }
        self.photo_tab_changed(cx);
        // The last tab closing empties the editor; the gallery is home,
        // and it comes back exactly as it was left — search, selection,
        // filters and all live for the session on the library.
        #[cfg(not(target_arch = "wasm32"))]
        if self.doc.is_none() && self.background_tabs.is_empty() && !self.library.open {
            self.toggle_gallery(cx);
        }
        cx.notify();
    }

    /// Open `path` without blocking the window: the read and decode run
    /// on a background thread and the document is installed when ready.
    pub fn load_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load_asset(path, None, cx);
    }

    pub(super) fn load_asset(
        &mut self,
        path: PathBuf,
        original: Option<GalleryOpen>,
        cx: &mut Context<Self>,
    ) {
        if palettes::is_palette(&path) {
            self.load_palette(path, cx);
            return;
        }
        // A page layout document is not a raster one, and the two halves
        // of the workspace are separate: an IDML opened here has to land
        // in Design Mode, not be decoded as pixels. Asked before the
        // status line is set, because the answer changes which half the
        // window is about to be.
        if crate::design::available() && self.path_is_layout(&path) {
            self.load_layout_file(path, cx);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if schist_gallery::is_video(&path) {
            self.open_video(path, cx);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(original) = &original {
            let entry = self
                .library
                .pending_backing
                .entry(original.original.clone());
            if !original.target.start_open(entry) {
                return;
            }
        }
        self.status = tf!(
            "workspace.docs.opening",
            name = crate::ui::shown_path(&path)
        )
        .into();
        cx.notify();
        let codecs = self.registry.shared_codecs();
        cx.spawn(async move |this, cx| {
            let decode_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { decode_file(&codecs, &decode_path) })
                .await;
            this.update(cx, |ws, cx| {
                ws.finish_load(path, original, result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether a file on disk is a page layout document.
    ///
    /// The bytes are read here rather than on the background thread, which
    /// is a second read of a file that may be large. The probe is cheap
    /// and the alternative is handing a page to the raster decoder and
    /// showing the user a grey rectangle the size of a page.
    fn path_is_layout(&self, path: &std::path::Path) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        // A browser path is an invented name over an in-memory map, and
        // the bytes arrived when the file was picked, so there is nothing
        // to read here; the background read answers instead.
        #[cfg(target_arch = "wasm32")]
        let bytes = Vec::new();
        let extension = path.extension().and_then(|extension| extension.to_str());
        self.registry.layout_codec_for(&bytes, extension).is_some()
    }

    /// Read a page layout document and show it in Design Mode.
    fn load_layout_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.status = tf!(
            "workspace.docs.opening",
            name = crate::ui::shown_path(&path)
        )
        .into();
        cx.notify();
        let codecs = self.registry.shared_layout_codecs();
        let session = self.design.session.clone();
        let request = Arc::new(());
        self.design.lifecycle.load = request.clone();
        cx.spawn(async move |this, cx| {
            let decode_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { decode_layout_file(&codecs, &decode_path) })
                .await;
            this.update(cx, |ws, cx| {
                if !Arc::ptr_eq(&session, &ws.design.session)
                    || !Arc::ptr_eq(&request, &ws.design.lifecycle.load)
                {
                    return;
                }
                match result {
                    Ok(Some((document, skipped))) => ws.request_design_transition(
                        crate::design::lifecycle::Transition::Open {
                            path,
                            document: Box::new(document),
                            skipped,
                        },
                        cx,
                    ),
                    Ok(None) => {
                        ws.status = schist_i18n::t("design.layout_unreadable").into();
                        cx.notify();
                    }
                    Err(error) => {
                        ws.status =
                            tf!("workspace.docs.open_failed", error = error.to_string()).into();
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Install a layout document and switch to Design Mode.
    pub(super) fn finish_layout_load(
        &mut self,
        path: PathBuf,
        mut document: schist_layout::LayoutDocument,
        skipped: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        // Resolve normal links once, before history starts. Save As to a
        // different directory then cannot retarget relative artwork paths.
        for object in document.objects.iter_mut().chain(
            document
                .parents
                .iter_mut()
                .flat_map(|p| p.objects.iter_mut().map(|o| &mut o.object)),
        ) {
            if let schist_layout::LayoutObject::GraphicFrame {
                link,
                embedded: false,
                ..
            } = &mut object.object
            {
                if let Some(resolved) =
                    crate::design::graphics::resolve_path(&link.path, Some(&path))
                {
                    link.path = resolved.to_string_lossy().into_owned();
                }
            }
        }
        self.design.cancel_gesture();
        // Date and file-name variables: an opened document without a
        // creation date is created now, and output dates show this session
        // until an output stamps its own.
        let now = crate::design::now();
        document.file_path = Some(path.to_string_lossy().into_owned());
        document.dates.created = document.dates.created.or(Some(now));
        document.dates.output = Some(now);
        self.design.document = document;
        self.design.lifecycle = crate::design::lifecycle::Lifecycle::new(&self.design.document);
        self.design.session = Arc::new(());
        self.design.graphics = Default::default();
        self.design.graphics_busy = false;
        self.design.page = None;
        self.design.view.page = None;
        self.design.selection.clear();
        self.design.history = Default::default();
        self.design.preflight = Default::default();
        self.design.controls = Default::default();
        self.design.typing = None;
        self.design.drag = None;
        self.design.drawing = None;
        self.design.anchor = None;
        self.design.needs_refit = true;
        self.refit_design = true;
        self.design_path = Some(path);
        // What the reader could not read is said, rather than left for
        // the user to notice as a missing frame.
        let shown = crate::ui::shown_path(
            self.design_path
                .as_deref()
                .unwrap_or(std::path::Path::new("")),
        );
        // What the reader could not read is said in the status line, not
        // only logged: a user who opens a document and finds a frame
        // missing deserves to be told rather than left to notice.
        self.status = match skipped.len() {
            0 => tf!("design.imported", name = shown).to_string(),
            count => tf!("design.imported_with_warnings", name = shown, count = count).to_string(),
        }
        .into();
        if !skipped.is_empty() {
            log::warn!(
                "IDML import: {} not read: {}",
                skipped.len(),
                skipped.join("; ")
            );
        }
        self.set_mode(crate::design::WorkspaceMode::Design, cx);
        self.refresh_design_graphics(cx);
        cx.notify();
    }

    pub(super) fn finish_load(
        &mut self,
        path: PathBuf,
        original: Option<GalleryOpen>,
        result: anyhow::Result<Document>,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        let original = if let Some(mut request) = original {
            if let Some(target) = self.library.pending_backing.remove(&request.original) {
                request.target = target;
            }
            if !self.accept_gallery_open(
                request.target,
                photo_view::PhotoSource::Local(request.original.clone()),
            ) {
                return;
            }
            Some(request)
        } else {
            None
        };
        match result {
            Ok(doc) => {
                // File > Open starts development for a new capture. In the
                // gallery, the inspector exposes development without putting
                // a modal in the way of browsing from one RAW to the next.
                let raw_capture = original.is_none()
                    && path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .map(str::to_ascii_lowercase)
                        .is_some_and(|ext| {
                            schist_codecs_common::raw::RAW_EXTENSIONS.contains(&ext.as_str())
                        })
                    && doc
                        .active_layer
                        .and_then(|id| doc.tree.find(id))
                        .is_some_and(|layer| layer.raw.is_some());
                self.status = match &doc.path {
                    Some(p) => tf!("workspace.docs.opened", name = crate::ui::shown_path(p)).into(),
                    None => tf!("workspace.docs.opened", name = doc.title).into(),
                };
                if original.is_some() {
                    self.remember_gallery_order();
                }
                self.install_document(doc);
                // Adopt a gallery edit's sidecar arrangement, or record
                // an ordinary open in the recents.
                #[cfg(not(target_arch = "wasm32"))]
                self.finish_load_bookkeeping(&path, original, cx);
                self.offer_missing_fonts(cx);
                if raw_capture {
                    self.open_filter_dialog("filter.camera_raw", cx);
                }
            }
            // A HEIC on a machine with no safe libheif — or a libheif with
            // no HEVC decoder, as stock Ubuntu ships: downloading the
            // managed build fixes both, so offer that instead of failing.
            // (The web build has no dlopen and no HEIC codec at all, so
            // the plain error arm below is what a .heic gets there.)
            #[cfg(not(target_arch = "wasm32"))]
            Err(err)
                if schist_codecs_common::heif::download_would_help(&err)
                    && schist_codecs_common::heif::managed_library().is_some()
                    && self.modal.is_none() =>
            {
                self.status = t("workspace.docs.heic_safe_decoder_needed").into();
                self.open_modal(Modal::HeifSupport { path, original }, cx);
            }
            Err(err) => {
                log::error!("open failed: {err:#}");
                self.status = tf!("workspace.docs.open_failed", error = err).into();
            }
        }
    }

    /// Download the pinned decode-only libheif build and its license
    /// texts — only ever called from the consent dialog — then retry
    /// opening the file that needed it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn download_heif_support(
        &mut self,
        path: PathBuf,
        original: Option<GalleryOpen>,
        cx: &mut Context<Self>,
    ) {
        if self.heif_download {
            return;
        }
        let Some(managed) = schist_codecs_common::heif::managed_library() else {
            return;
        };
        self.heif_download = true;
        // The first decode consumed the preview request. Keep the retry
        // subject to the same navigation checks throughout the download.
        let preview = original.as_ref().and_then(|request| {
            (request.target == GalleryTarget::Preview)
                .then(|| photo_view::PhotoSource::Local(request.original.clone()))
        });
        if let Some(source) = &preview {
            self.photo_view.requested = Some(source.clone());
        }
        self.status = tf!("workspace.docs.heic_downloading", version = managed.version).into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let installed = cx
                .background_executor()
                .spawn(async move {
                    // License texts first: the library must not land
                    // without them.
                    for file in managed.licenses.iter().chain([&managed.library]) {
                        // Nothing reads the byte count on this path --
                        // the status line says what it is doing and
                        // there is no per-file row to update -- so the
                        // counter is a sink.
                        let bytes = fetch_model(file.url, &AtomicU64::new(0))
                            .map_err(|e| anyhow::anyhow!("{}: {e}", file.name))?;
                        schist_codecs_common::heif::install(file, &bytes)?;
                    }
                    anyhow::Ok(())
                })
                .await;
            this.update(cx, |ws, cx| {
                ws.heif_download = false;
                if let Some(source) = preview {
                    if ws.photo_view.requested.as_ref() != Some(&source) {
                        cx.notify();
                        return;
                    }
                    if installed.is_err() {
                        ws.photo_view.requested = None;
                    }
                }
                match (installed, original) {
                    (Ok(()), Some(request)) => {
                        ws.open_gallery_photo(request.original, request.target, cx)
                    }
                    // From the gallery, the ask was thumbnails, not this
                    // one file in the editor: retry the failed thumbs
                    // and stay where the user is.
                    (Ok(()), None) if ws.library.open => {
                        ws.library.retry_failed_thumbs();
                        ws.status = t("workspace.docs.heic_installed").into();
                        ws.library_rescan(cx);
                    }
                    (Ok(()), None) => ws.load_file(path, cx),
                    (Err(err), _) => {
                        log::error!("HEIC support download failed: {err:#}");
                        ws.status = tf!("workspace.docs.heic_download_failed", error = err).into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Files dragged from the OS and dropped anywhere in the window.
    ///
    /// Layered documents always open in their own tabs. A flat image
    /// dropped onto an open document could mean "open it" or "place it",
    /// so that case asks; with several files, or nothing to place into,
    /// everything just opens.
    pub fn handle_dropped_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // Folders are a question, not a file: open what is inside, or
        // watch them in the gallery? Loose files dropped alongside open
        // as they always did.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) =
                paths.into_iter().partition(|p| p.is_dir());
            if !dirs.is_empty() {
                let images = schist_gallery::scan_folders(&dirs, &self.gallery_extensions())
                    .iter()
                    .map(|s| s.entries.len())
                    .sum();
                self.open_modal(Modal::DropFolders { dirs, images }, cx);
            }
            for path in files {
                self.load_file(path, cx);
            }
            return;
        }
        #[allow(unreachable_code)]
        if let [path] = paths.as_slice() {
            if self.doc.is_some() && self.is_flat_image(path) {
                self.open_modal(Modal::DropImage { path: path.clone() }, cx);
                return;
            }
        }
        for path in paths {
            self.load_file(path, cx);
        }
    }

    /// Read the open document's EXIF once per document, and reset the
    /// side panel's tab choice with it. The file is the original photo
    /// for a gallery edit (the sidecar is a PSD, which carries none)
    /// and the document's own file otherwise; an untitled document has
    /// nothing to read.
    pub fn refresh_exif(&mut self) {
        let Some(doc) = self.doc.as_ref() else {
            if self.exif.is_some() {
                self.exif = None;
                self.info_map.show_photo(None, 14);
                self.photo_view.place = None;
                self.side_tab = None;
            }
            return;
        };
        if self.exif.as_ref().is_some_and(|(id, _)| *id == doc.id) {
            return;
        }
        let id = doc.id;
        #[cfg(not(target_arch = "wasm32"))]
        let source = self
            .library
            .edit_backings
            .get(&id)
            .map(|original| schist_gallery::variants::capture(original))
            .or_else(|| doc.path.clone());
        #[cfg(not(target_arch = "wasm32"))]
        let summary = source.as_deref().and_then(schist_gallery::exif_summary);
        #[cfg(not(target_arch = "wasm32"))]
        let location = source
            .as_deref()
            .and_then(|path| schist_gallery::xmp::read(path).ok())
            .and_then(|metadata| metadata.gps);
        #[cfg(target_arch = "wasm32")]
        let location = None;
        // The web build has no file system: its opened files live in
        // memory under invented paths, so read the bytes back from there.
        #[cfg(target_arch = "wasm32")]
        let summary = doc
            .path
            .as_deref()
            .and_then(|path| crate::web::read_file(path).ok())
            .and_then(|bytes| schist_gallery::exif_summary_bytes(&bytes));
        let remote = self.cloud.docs.get(&id).map(|doc| &doc.asset);
        let location = remote
            .map(|asset| asset.location.as_ref().map(|p| (p.latitude, p.longitude)))
            .or(location);
        let summary = library_geo::with_location(summary, location);
        let fix = summary.as_ref().and_then(|s| s.gps);
        self.info_map.show_photo(fix, 14);
        self.photo_view.place = fix.and_then(|(lat, lon)| {
            remote
                .and_then(|asset| asset.place_name.clone())
                .or_else(|| schist_gallery::nearest_city(lat, lon))
        });
        self.exif = Some((id, summary));
        self.side_tab = None;
    }

    /// True when the extension belongs to a single-layer image format.
    /// Layered formats never make sense as one new layer.
    pub(super) fn is_flat_image(&self, path: &std::path::Path) -> bool {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let ext = ext.to_ascii_lowercase();
        self.registry
            .codecs()
            .find(|c| c.extensions().contains(&ext.as_str()))
            .is_some_and(|c| !matches!(c.id(), "codec.psd" | "codec.affinity"))
    }

    /// Decode `path` off the UI thread and insert it into the current
    /// document as a new raster layer, centered like a paste.
    pub fn place_image_as_layer(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.design_mode() {
            self.load_design_graphics(
                vec![path],
                super::design_graphics::Destination::Page(self.design.current_page()),
                cx,
            );
            return;
        }
        if path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["glb", "obj", "stl"]
                .iter()
                .any(|format| e.eq_ignore_ascii_case(format))
        }) {
            self.place_model3d(path, cx);
            return;
        }
        self.status = tf!(
            "workspace.docs.placing",
            name = crate::ui::shown_path(&path)
        )
        .into();
        cx.notify();
        let codecs = self.registry.shared_codecs();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let doc = decode_file(&codecs, &path)?;
                    // The codec hands back a document; the layer wants
                    // pixels, so flatten it.
                    let rect = doc.canvas_rect();
                    let rgba = schist_compositor::composite_region_rgba8(&doc, rect);
                    anyhow::Ok((path, doc.title, rect, rgba))
                })
                .await;
            this.update(cx, |ws, cx| {
                ws.finish_place(result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn finish_place(
        &mut self,
        result: anyhow::Result<(PathBuf, String, IntRect, Vec<u8>)>,
        cx: &mut Context<Self>,
    ) {
        let (path, title, rect, rgba) = match result {
            Ok(r) => r,
            Err(err) => {
                log::error!("place failed: {err:#}");
                self.status = tf!("workspace.docs.place_failed", error = err).into();
                return;
            }
        };
        if self.doc.is_none() {
            // The tab closed while the file decoded; open it in its own
            // tab instead of dropping it on the floor.
            self.load_file(path, cx);
            return;
        }
        let doc = self.doc.as_mut().unwrap();
        // Centered, like paste with no selection.
        let cw = doc.width as i32;
        let ch = doc.height as i32;
        let dest = IntRect::from_xywh(
            (cw - rect.width()) / 2,
            (ch - rect.height()) / 2,
            rect.width() as u32,
            rect.height() as u32,
        );
        let mut layer = Layer::new_raster(title.clone());
        blit_rgba8(
            &mut layer.as_raster_mut().unwrap().tiles,
            doc.depth,
            dest,
            &rgba,
        );
        let id = layer.id;
        let insert_at = match doc.active_layer.and_then(|a| doc.tree.path_of(a)) {
            Some(mut p) => {
                *p.0.last_mut().unwrap() += 1;
                p
            }
            None => schist_core::LayerPath(vec![doc.tree.layers.len()]),
        };
        let mut edit = doc.begin_edit(t("workspace.docs.place_image"));
        edit.insert_layer(insert_at, layer);
        edit.commit();
        doc.active_layer = Some(id);
        self.status = tf!("workspace.docs.placed", name = title).into();
        self.after_change(cx);
    }

    /// Serialize the document to `path`, choosing the codec by extension.
    pub fn save_file_as(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self
            .doc
            .as_ref()
            .is_some_and(|doc| self.smart_edit_sessions.contains_key(&doc.id))
        {
            self.commit_focused_field();
            self.commit_pending_transform(cx);
            self.commit_gesture_with_async(false, cx);
        }
        // A save landing on a gallery sidecar keeps the previous state as
        // a version first — that is the gallery's automatic versioning.
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(error) = self.pre_save_backing(&path) {
            self.close_after_save = None;
            self.status = tf!("versions.preserve_failed", error = error).into();
            cx.notify();
            return;
        }
        match self.write_document_to(&path) {
            Ok(()) => {
                if let Some(doc) = &mut self.doc {
                    // Save As keeps a contents tab as an independent document.
                    self.smart_edit_sessions.remove(&doc.id);
                    doc.mark_saved();
                    doc.path = Some(path.clone());
                    if let Some(name) = path.file_name() {
                        doc.title = name.to_string_lossy().into_owned();
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if schist_gallery::variants::original(&path).is_some() {
                        doc.title = schist_gallery::variants::display_name(&path);
                    }
                }
                self.clear_recovery();
                // A sidecar save refreshes its photo's thumbnail instead
                // of joining the recents; anything else is a real file
                // the user may want back quickly.
                #[cfg(not(target_arch = "wasm32"))]
                if !self.post_save_backing(&path) {
                    self.note_recent(&path);
                }
                self.status =
                    tf!("workspace.docs.saved", name = crate::ui::shown_path(&path)).into();
                // Only if this is the document the close was asked for.
                // The Save As portal does not block the window on Linux,
                // so the user can switch tabs and save another one while
                // it is up, and a bare flag closed the wrong tab.
                let saved = self.doc.as_ref().map(|d| d.id);
                if self.close_after_save.take() == saved && saved.is_some() {
                    let index = self.active_tab();
                    self.close_tab(index, cx);
                }
            }
            Err(err) => {
                // The tab stays open on a failed save, whatever was asked.
                self.close_after_save = None;
                log::error!("save failed: {err:#}");
                self.status = tf!("workspace.docs.save_failed", error = err).into();
            }
        }
        cx.notify();
    }

    /// Ask for the active tab to close as soon as its save lands.
    pub fn close_tab_after_save(&mut self) {
        self.close_after_save = self.doc.as_ref().map(|d| d.id);
    }

    /// Whether a save is still outstanding with a close waiting on it.
    ///
    /// Save As is asynchronous: `save_current` returns before the file
    /// prompt resolves, so this is how a caller tells a synchronous save
    /// (already done, tab already closed) from one still in flight.
    pub fn has_pending_save(&self) -> bool {
        self.close_after_save.is_some()
    }

    /// The save never happened, so nothing is waiting on it.
    pub fn cancel_pending_save(&mut self) {
        self.design.lifecycle.cancel();
        self.close_after_save = None;
    }

    /// The layout codec that can write `path`, if one can.
    pub(crate) fn design_exporter_for(
        &self,
        path: &std::path::Path,
    ) -> Option<&dyn schist_plugin_api::LayoutCodecPlugin> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        self.registry
            .layout_codecs()
            .find(|codec| codec.can_export() && codec.extensions().contains(&extension.as_str()))
    }

    /// Write the open layout document to `path`.
    ///
    /// The same temp-file-and-rename as the raster path, for the same
    /// reason: an interrupted save must not truncate the user's file.
    pub(super) fn write_design_to(&self, path: &std::path::Path) -> anyhow::Result<Vec<String>> {
        let codec = self.design_exporter_for(path).ok_or_else(|| {
            anyhow::anyhow!(
                "{}",
                tf!(
                    "workspace.docs.no_exporter",
                    ext = path.extension().and_then(|e| e.to_str()).unwrap_or("")
                )
            )
        })?;
        let (bytes, warnings) = codec.export_layout(&self.design.document)?;
        if !warnings.is_empty() {
            // Said rather than logged only: a save that quietly drops
            // part of a document is the failure this whole path exists to
            // avoid, and the user is the one who can act on it.
            log::warn!(
                "layout export dropped {}: {}",
                warnings.len(),
                warnings.join("; ")
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::design::output::write_atomic(path, &bytes)?;
        }
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::write_file(path, bytes.clone());
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "untitled.idml".into());
            crate::web::download_bytes(&name, &bytes)?;
        }
        Ok(warnings)
    }

    /// Save a layout document to `path`, as Save As does for a photo.
    pub fn save_design_as(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // A save is the document's modification, and names its file.
        let now = crate::design::now();
        let document = &mut self.design.document;
        document.dates.created = document.dates.created.or(Some(now));
        document.dates.modified = Some(now);
        document.file_path = Some(path.to_string_lossy().into_owned());
        match self.write_design_to(&path) {
            Ok(warnings) => {
                if let Some(name) = path.file_name() {
                    self.design.document.name = name.to_string_lossy().into_owned();
                }
                self.design_path = Some(path.clone());
                self.design.lifecycle.saved(&self.design.document);
                self.status =
                    tf!("workspace.docs.saved", name = crate::ui::shown_path(&path)).into();
                if !warnings.is_empty() {
                    self.status = format!("{} — {}", self.status, warnings.join("; ")).into();
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.note_recent(&path);
                if self.design.lifecycle.waiting_save {
                    self.design.lifecycle.waiting_save = false;
                    if let Some(transition) = self.design.lifecycle.pending.take() {
                        self.finish_design_transition(transition, cx);
                    }
                }
            }
            Err(error) => {
                self.design.lifecycle.cancel();
                self.cancel_quit();
                log::error!("layout save failed: {error:#}");
                self.status = tf!("workspace.docs.save_failed", error = error).into();
            }
        }
        cx.notify();
    }

    /// ⌘S in Design Mode: over the document's own path, or Save As when
    /// there is none or nothing can write that format.
    pub fn save_design(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_focused_field();
        self.design.cancel_gesture();
        let path = self.design_path.clone();
        match path {
            Some(path) if self.design_exporter_for(&path).is_some() => {
                self.save_design_as(path, cx)
            }
            _ => keymap::save_file_dialog(self, window, cx),
        }
    }

    /// ⌘S: save over the document's existing path, or fall back to Save As
    /// when it has never been saved (or its format can't be written).
    pub fn save_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_photo_value(cx);
        if self
            .focused_field
            .is_some_and(|id| id.starts_with("photo-"))
        {
            self.commit_focused_field();
        }
        // A layout document is a different thing being saved, and the
        // raster path would look for a raster exporter and fail.
        if self.design_mode() {
            self.save_design(window, cx);
            return;
        }
        if self.save_smart_contents(cx) {
            return;
        }
        if self.cloud_save(cx) {
            return;
        }
        let path = self.doc.as_ref().and_then(|d| d.path.clone());
        match path {
            Some(path) if self.exporter_for(&path).is_some() => self.save_file_as(path, cx),
            _ => keymap::save_file_dialog(self, window, cx),
        }
    }

    pub(super) fn exporter_for(
        &self,
        path: &std::path::Path,
    ) -> Option<&dyn schist_plugin_api::CodecPlugin> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        self.registry
            .codecs()
            .find(|c| c.can_export() && c.extensions().contains(&ext.as_str()))
    }

    pub(super) fn write_document_to(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let doc = self
            .doc
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("{}", t("common.no_document")))?;
        self.write_doc_to(doc, path)
    }

    pub(super) fn write_doc_to(
        &self,
        doc: &Document,
        path: &std::path::Path,
    ) -> anyhow::Result<()> {
        let codec = self.exporter_for(path).ok_or_else(|| {
            anyhow::anyhow!(
                "{}",
                tf!(
                    "workspace.docs.no_exporter",
                    ext = path.extension().and_then(|e| e.to_str()).unwrap_or("")
                )
            )
        })?;
        // Saving while a stack dialog is open uses its last committed layer,
        // keeping the rendered raster coherent with the saved source/recipe.
        let committed = self.filter_stack_saved_document(doc);
        let doc = committed.as_ref().unwrap_or(doc);
        let bytes = codec.export(doc)?;
        // Write to a sibling temp file and rename, so an interrupted save
        // can't truncate the user's existing file.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tmp = path.with_extension("schist-tmp");
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, path)?;
        }
        // The browser has no user-visible file system to write into: the
        // bytes go to the in-memory map (so the path reads back, and a
        // plain ⌘S keeps working on it) and out as a download.
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::write_file(path, bytes.clone());
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "untitled.psd".into());
            crate::web::download_bytes(&name, &bytes)?;
        }
        Ok(())
    }
}
