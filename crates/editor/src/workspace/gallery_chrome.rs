//! Bind gallery controls to local/cloud navigation in the editor.
use super::*;
use gpui::prelude::FluentBuilder as _;
use gpui::StyledImage as _;
pub use schist_gallery_ui::*;
use schist_i18n::{t, tn};
#[cfg(not(target_arch = "wasm32"))]
use schist_ui::IconButton;
use schist_ui::{Button, ButtonColors, ProgressBar};
pub type GridAccess = schist_gallery_ui::GridAccess<Workspace>;
pub type MenuAction = schist_gallery_ui::MenuAction<Workspace>;

/// Keep the page uncropped and separate from its filename. The named icon
/// also works while the worker loads or if the design cannot be decoded.
pub(super) fn layout_tile(
    name: &std::path::Path,
    cell: f32,
    thumb: Option<&Arc<RenderImage>>,
) -> Option<gpui::AnyElement> {
    let ext = schist_gallery::scan::layout_extension(name)?;
    let title = name.file_stem()?.to_string_lossy().into_owned();
    let color = if schist_ui::is_light() {
        0x942656
    } else {
        0xff91bb
    };
    let width = (cell - 14.).max(1.);
    let caption = cell >= 90.;
    let height = (width - if caption { 22. } else { 0. }).max(1.);
    let label = || {
        div()
            .text_color(gpui::rgb(color))
            .text_size(px(10.))
            .font_weight(gpui::FontWeight::BOLD)
            .child(ext.to_ascii_uppercase())
    };
    let mut tile = div()
        .flex()
        .flex_col()
        .gap_1()
        .items_center()
        .justify_center()
        .w(px(width));
    if let Some(cover) = thumb {
        tile = tile.child(
            gpui::img(cover.clone())
                .w(px(width))
                .h(px(height))
                .object_fit(gpui::ObjectFit::Contain),
        );
    } else {
        if cell >= 76. {
            tile = tile.child(schist_ui::icon("photo-gallery", 26., color));
        }
        if !caption {
            tile = tile.child(label());
        }
    }
    if caption {
        tile = tile.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .child(label().flex_none())
                .child(div().min_w_0().truncate().text_size(px(11.)).child(title)),
        );
    }
    Some(tile.into_any_element())
}

/// What the strip's buttons do, shared with the touch strip's menu.
mod strip_actions {
    use super::*;

    pub fn import(ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>) {
        #[cfg(not(target_arch = "wasm32"))]
        ws.gallery_import_camera(cx);
        #[cfg(target_arch = "wasm32")]
        ws.cloud_pick_upload(false, cx);
    }

    pub fn add_folder(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        if ws.cloud.show {
            ws.cloud_pick_upload(true, cx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !ws.cloud.show {
            ws.gallery_add_folder(window, cx);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = window;
    }

    pub fn refresh(ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>) {
        if ws.cloud.show {
            ws.cloud_refresh(cx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !ws.cloud.show {
            ws.library_rescan(cx);
        }
    }

    pub fn tethered(ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>) {
        ws.open_tethered(cx);
    }

    pub fn settings(ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>) {
        ws.snapshot_preferences();
        ws.open_modal(Modal::Preferences, cx);
    }

    pub fn new_file(ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>) {
        ws.open_new_file_picker(cx);
    }

    pub fn back_to_editor(ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>) {
        ws.gallery_back_to_editor(cx);
    }
}

/// The same toolbar for local and cloud photos; only the action's destination changes.
pub fn top_strip(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    // A phone folds the strip; an iPad has the width for the whole row.
    #[cfg(not(target_arch = "wasm32"))]
    if crate::ui::touch() && ws.gallery_compact {
        return touch_strip(ws, cx);
    }
    let has_doc = ws.doc.is_some() || ws.design_mode();
    let cloud = ws.cloud.show;
    let separator = || {
        div()
            .flex_none()
            .w(px(1.))
            .h(px(24.))
            .mx(px(6.))
            .bg(gpui::rgb(pal().chrome_edge))
    };
    let tools = || div().flex().flex_1().items_center().gap(px(2.));
    let left = tools()
        .child(toolbar_tool(
            "gallery-import",
            "photo-save",
            t("library.strip.import"),
            false,
            strip_actions::import,
            cx,
        ))
        .child(toolbar_tool(
            "gallery-folder",
            "group-new",
            folder_label(cloud),
            false,
            strip_actions::add_folder,
            cx,
        ))
        .child(toolbar_tool(
            "gallery-camera",
            "photo-camera",
            t("tethered.title"),
            false,
            strip_actions::tethered,
            cx,
        ))
        .child(separator())
        .child(toolbar_tool(
            "gallery-refresh",
            "refresh",
            t("common.refresh"),
            false,
            strip_actions::refresh,
            cx,
        ));
    #[cfg(not(target_arch = "wasm32"))]
    let left = left.children(
        (!cloud && ws.library.video.is_none())
            .then(|| super::library_culling::toolbar_button(ws, cx)),
    );
    let left = left.children(cloud.then(|| super::cloud_gallery::toolbar(ws, cx)));

    let middle = div().flex().items_center().justify_center().gap_2();
    let middle = if cloud {
        middle
            .children(super::cloud_view::filter_chip(ws, cx))
            .child(super::cloud_view::search_box(ws, cx))
    } else {
        #[cfg(not(target_arch = "wasm32"))]
        {
            super::library_view::local_strip_search(middle, ws, cx)
        }
        #[cfg(target_arch = "wasm32")]
        {
            middle
        }
    };
    let right = tools()
        .justify_end()
        .child(toolbar_tool(
            "gallery-settings",
            "settings",
            t("library.strip.settings"),
            false,
            strip_actions::settings,
            cx,
        ))
        .child(separator())
        .child(toolbar_tool(
            "gallery-open",
            "folder",
            t("common.open_ellipsis"),
            false,
            crate::keymap::open_file_dialog,
            cx,
        ))
        .child(toolbar_tool(
            "gallery-new",
            "photo-new",
            t("library.strip.new_file"),
            false,
            strip_actions::new_file,
            cx,
        ))
        .children((has_doc || cfg!(target_arch = "wasm32")).then(|| {
            toolbar_tool(
                "gallery-back",
                "photo-editor",
                t("library.strip.back_to_editing"),
                false,
                strip_actions::back_to_editor,
                cx,
            )
        }));

    let top = if schist_ui::is_light() {
        0xf6f6f3
    } else {
        0x363636
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .flex_none()
        .px_2()
        .py_1()
        .bg(gpui::linear_gradient(
            180.,
            gpui::linear_color_stop(ws.backdrop.tint(top), 0.),
            gpui::linear_color_stop(ws.backdrop.tint(pal().chrome_bg), 1.),
        ))
        .border_b_1()
        .border_color(gpui::rgb(pal().chrome_edge))
        .child(left)
        .child(middle)
        .child(right)
        .into_any_element()
}

/// Make the destination explicit, especially when Cloud opens at launch.
fn folder_label(cloud: bool) -> &'static str {
    if cloud {
        t("cloud.gallery.upload_folder")
    } else {
        t("library.strip.add_folder")
    }
}

/// Keep search on the main row on phones. The active map filter and
/// download progress appear below it so neither can crowd out the field.
#[cfg(not(target_arch = "wasm32"))]
fn touch_strip(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    let m = crate::ui::metrics();
    let cloud = ws.cloud.show;
    let search = div().flex().flex_1().min_w_0().justify_center();
    let (search, filter, activity) = if cloud {
        (
            search.child(super::cloud_view::search_box(ws, cx)),
            super::cloud_view::filter_chip(ws, cx),
            super::cloud_gallery::batch_cancel_button(ws, cx),
        )
    } else {
        (
            search.child(super::library_view::search_box(ws, cx)),
            super::library_view::filter_chip(ws, cx),
            super::library_view::search_progress(ws),
        )
    };
    let strip = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .w_full()
        .child(
            IconButton::new("gallery-drawer", "folder")
                .size(42.)
                .icon_size(m.icon_button_icon)
                .active(ws.gallery_drawer_open)
                .on_click(cx.listener(|ws, _e, _w, cx| {
                    ws.gallery_drawer_open = !ws.gallery_drawer_open;
                    cx.notify();
                })),
        )
        .child(toolbar_tool(
            "gallery-import",
            "photo-save",
            t("library.strip.import"),
            false,
            strip_actions::import,
            cx,
        ))
        .children(
            (!cloud && ws.library.video.is_none())
                .then(|| super::library_culling::toolbar_button(ws, cx)),
        )
        .children(cloud.then(|| super::cloud_gallery::toolbar(ws, cx)))
        .child(search)
        .child(
            Button::new("gallery-more", "\u{22ef}")
                .colors(ButtonColors {
                    bg: Some(pal().button_bg),
                    hover: pal().button_hover,
                    text: pal().text,
                    border: Some(pal().chrome_edge),
                })
                .size(px(42.))
                .px_0()
                .text_size(px(20.))
                .rounded_md()
                .on_click(cx.listener(|ws, ev: &gpui::ClickEvent, _w, cx| {
                    ws.gallery_more = if ws.gallery_more.is_some() {
                        None
                    } else {
                        Some(ev.position())
                    };
                    cx.notify();
                })),
        );
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1()
        .min_h(px(m.options_bar_h))
        .flex_none()
        .px_2()
        .py_1()
        .bg(ws.backdrop.tint(pal().chrome_bg))
        .border_b_1()
        .border_color(gpui::rgb(pal().chrome_edge))
        .child(strip)
        .children(filter)
        .children(activity)
        .into_any_element()
}

/// The "⋯" menu of the touch strip, when it is open: the buttons the
/// strip has no room for, as rows. Hangs from the button, kept on
/// screen at the right edge.
#[cfg(not(target_arch = "wasm32"))]
pub fn gallery_more_menu(
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Option<gpui::AnyElement> {
    let at = ws.gallery_more?;
    let dismiss: fn(&mut Workspace) = |ws| ws.gallery_more = None;
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    let row = |rows: &mut Vec<gpui::AnyElement>,
               label: &str,
               act: fn(&mut Workspace, &mut Window, &mut Context<Workspace>),
               cx: &mut Context<Workspace>| {
        rows.push(menu_row(
            label.to_string(),
            dismiss,
            std::rc::Rc::new(act),
            cx,
        ));
    };
    row(
        &mut rows,
        folder_label(ws.cloud.show),
        strip_actions::add_folder,
        cx,
    );
    row(&mut rows, t("common.refresh"), strip_actions::refresh, cx);
    row(&mut rows, t("tethered.title"), strip_actions::tethered, cx);
    rows.push(menu_sep());
    if !ws.cloud.show && super::library_view::search_offer_needed(ws) {
        row(
            &mut rows,
            t("library.strip.enable_search_menu"),
            |ws, _w, cx| ws.open_modal(Modal::SearchModels, cx),
            cx,
        );
    }
    row(
        &mut rows,
        t("library.strip.settings"),
        strip_actions::settings,
        cx,
    );
    rows.push(menu_sep());
    row(
        &mut rows,
        t("common.open_ellipsis"),
        crate::keymap::open_file_dialog,
        cx,
    );
    row(
        &mut rows,
        t("library.strip.new_file"),
        strip_actions::new_file,
        cx,
    );
    if ws.doc.is_some() || ws.design_mode() {
        rows.push(menu_sep());
        row(
            &mut rows,
            t("library.strip.back_to_editing"),
            strip_actions::back_to_editor,
            cx,
        );
    }
    // Hangs from the tap, which is on the strip's last button, with
    // its right edge a little past it.
    let position = at + Point::new(px(12.0), px(20.0));
    Some(menu_frame_at(
        position,
        gpui::Corner::TopRight,
        rows,
        dismiss,
        cx,
    ))
}

pub fn photo_count(count: usize) -> String {
    tn("common.n_files", count as u64)
}

/// What a tray button does.
pub type TrayAction = Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// What the tray says about the current selection and library, in
/// either room.
pub struct TrayInfo {
    /// The blue Edit button's action, when one photo leads.
    pub edit: Option<TrayAction>,
    /// A second button beside Edit — the cloud's Download….
    pub extra: Option<(&'static str, TrayAction)>,
    pub name: Option<String>,
    pub selected: usize,
    /// Dim remarks: "edited — versions kept beside the file", "3 hidden
    /// by the content filter".
    pub notes: Vec<String>,
    /// "128 photos".
    pub count: String,
}

/// The bottom tray: selection details and the blue Edit button on the
/// left, the photo count and size slider on the right.
pub fn tray(ws: &mut Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let info = if ws.cloud.show {
        super::cloud_view::tray_info(ws)
    } else {
        #[cfg(not(target_arch = "wasm32"))]
        {
            super::library_view::tray_info(ws)
        }
        #[cfg(target_arch = "wasm32")]
        {
            super::cloud_view::tray_info(ws)
        }
    };
    let thumb_px = ws.gallery_thumb_px();
    let ratio = (thumb_px - 80.0) / 160.0;
    div()
        .id("gallery-tray")
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .h(px(40.0))
        .when(ws.gallery_compact, |tray| {
            tray.flex_wrap().h_auto().min_h(px(40.)).gap_1().py_1()
        })
        .flex_none()
        .px_2()
        .bg(ws.backdrop.tint(pal().tray_bg))
        .border_t_1()
        .border_color(gpui::rgb(pal().chrome_edge))
        .children(info.edit.map(|edit| {
            Button::bare("gallery-edit")
                .colors(ButtonColors {
                    bg: Some(0x0767d5),
                    hover: 0x005cbd,
                    text: 0xffffff,
                    border: None,
                })
                .h(px(if crate::ui::touch() { 36. } else { 27. }))
                .min_w(px(76.))
                .gap(px(6.))
                .rounded(px(7.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(schist_ui::icon("photo-adjust", 15., 0xffffff))
                .child(
                    div()
                        .text_color(gpui::rgb(0xffffff))
                        .child(t("common.edit")),
                )
                .on_click(cx.listener(move |ws, _, w, cx| edit(ws, w, cx)))
        }))
        .children(
            info.extra.map(|(label, act)| {
                gallery_button(label, false, move |ws, w, cx| act(ws, w, cx), cx)
            }),
        )
        .children(slideshow_button(ws, cx))
        .children(info.name.map(|name| {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(12.0))
                .text_color(gpui::rgb(pal().text))
                .child(name)
        }))
        .children((info.selected > 1).then(|| {
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(tn("common.n_selected", info.selected as u64))
        }))
        .children(info.notes.into_iter().map(|note| {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(11.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(note)
        }))
        .child(div().flex_grow())
        // The editor's status bar is hidden here, so the tray carries the
        // status line — otherwise an import's outcome lands nowhere. A
        // cloud transfer under way shows as a bar instead.
        .child(match ws.cloud.transfer_progress() {
            Some((done, total, label)) => {
                let ratio = if total == 0 {
                    0.0
                } else {
                    (done as f32 / total as f32).clamp(0.0, 1.0)
                };
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_1()
                    .w(px(300.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(loading_spinner("cloud-transfer-active"))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .text_color(gpui::rgb(pal().text_dim))
                                    .child(label),
                            ),
                    )
                    .child(ProgressBar::new(ratio).colors(track_colors()))
                    .into_any_element()
            }
            None => div()
                .max_w(px(420.0))
                .truncate()
                .text_size(px(11.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(ws.status.clone())
                .into_any_element(),
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(11.0))
                .text_color(gpui::rgb(pal().text_dim))
                .children(
                    (ws.cloud.show && ws.cloud.is_loading())
                        .then(|| loading_spinner("cloud-count-loading")),
                )
                .child(info.count),
        )
        // Touch pinches the grid instead (see `grid_frame`).
        .children((!crate::ui::touch()).then(|| size_slider(ratio, cx)))
        .child(crate::panels::support_link(cx))
}

/// The tray's Slideshow button: plays what the grid shows (or the
/// selection). The local gallery's only — cloud photos are not
/// decoded locally.
fn slideshow_button(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<impl IntoElement> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        (!ws.cloud.show && !ws.library.folders.is_empty()).then(|| {
            gallery_button(
                t("slideshow.play"),
                false,
                |ws: &mut Workspace, _w, cx| ws.gallery_slideshow(cx),
                cx,
            )
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ws, cx);
        None::<gpui::Div>
    }
}

impl Workspace {
    /// Whether a slideshow has the window, so the shell leaves out its
    /// menu bar.
    pub(crate) fn slideshow_on_screen(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.gallery_open() && !self.cloud.show && self.slideshow_active()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Thumbnail cell edge in pixels, the tray slider's value. One
    /// setting for both rooms on desktop; the browser has only the
    /// cloud's.
    pub(crate) fn gallery_thumb_px(&self) -> f32 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.library.thumb_px
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.cloud.thumb_px
        }
    }

    /// One grouping choice for both local and cloud photos.
    pub(crate) fn gallery_group_by(&self) -> GroupBy {
        #[cfg(not(target_arch = "wasm32"))]
        let group = self.library.group_by;
        #[cfg(target_arch = "wasm32")]
        let group = self.cloud.group_by;
        group
    }

    /// Whether a gallery search box is taking typing, for the key
    /// context.
    pub(crate) fn gallery_typing(&self) -> bool {
        if !self.gallery_open() {
            return false;
        }
        if self.cloud.show {
            return self.cloud.search.active;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.library.search.active || self.focused_field == Some("face-name")
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// A key while the gallery has the keyboard and no dialog is up:
    /// the search box first, then the arrows over the grid.
    pub(crate) fn gallery_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let tethered_open = self.library.tethered.open;
        #[cfg(target_arch = "wasm32")]
        let tethered_open = self.browser_tethered.open;
        if tethered_open {
            if self.dropdown_key(ev, cx) {
                return true;
            }
            if ev.keystroke.key == "escape" {
                if self.open_popup.is_some() {
                    self.close_popup(cx);
                } else {
                    self.close_tethered(cx);
                }
                return true;
            }
            return false;
        }
        if self.cloud.show {
            return self.cloud_search_key(ev, cx)
                || self.cloud_gallery_key(ev, cx)
                || self.cloud_nav_key(ev, cx);
        }

        #[cfg(not(target_arch = "wasm32"))]
        if self.slideshow_key(ev, cx) {
            return true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.video_key(ev, cx) {
            return true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.similar_review_key(ev, cx) {
                return true;
            }
            if ev.keystroke.key == "enter"
                && !self.gallery_typing()
                && self.focused_field.is_none()
                && !self.ai.input.active
                && !self.ai.model_menu
                && !self.spotlight.open
            {
                return self.gallery_enter(cx);
            }
            self.gallery_culling_key(ev, cx)
                || self.gallery_viewer_key(ev, cx)
                || self.gallery_search_key(ev, cx)
                || self.gallery_nav_key(ev, cx)
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Escape dismisses a popover before leaving the search or photo viewer.
    pub(crate) fn gallery_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.gallery_open() {
            return false;
        }
        if self.open_popup.is_some() {
            self.close_popup(cx);
            return true;
        }
        if self.cloud.show {
            return self.cloud_search_clear(cx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.local_gallery_escape(cx)
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Enter in the gallery opens the selected photo, unless the search
    /// box has the keyboard. Returns whether the gallery took it.
    pub(crate) fn gallery_enter(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.gallery_open() {
            return false;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !self.cloud.show && self.video_enter(cx) {
            return true;
        }
        if self.cloud.show {
            if self.cloud.search.active {
                return false;
            }
            if let Some(asset) = self.cloud_lead_asset() {
                self.cloud_open(asset, cx);
            }
            return true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.library.similar.open && self.library.viewer.is_none() {
                return true;
            }
            if self.library.search.active {
                return false;
            }
            let path = self
                .library
                .comparison
                .as_ref()
                .map(|c| c.paths[c.active].clone())
                .or_else(|| self.library.lead_selected().cloned());
            if let Some(path) = path {
                self.open_from_gallery(path, cx);
            }
            true
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// The strip's "Back to Editing".
    pub(crate) fn gallery_back_to_editor(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.toggle_gallery(cx);
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.cloud_set_visible(false);
            cx.notify();
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Workspace {
    pub fn set_gallery_thumb_px(&mut self, value: f32) {
        self.cloud.thumb_px = value.clamp(80.0, 240.0);
    }

    pub fn nudge_gallery_thumb_px(&mut self, wheel_dy: f32) {
        let value = self.cloud.thumb_px + wheel_dy * 0.2;
        self.set_gallery_thumb_px(value);
    }

    pub fn set_gallery_group(&mut self, group: GroupBy, cx: &mut Context<Self>) {
        self.cloud.group_by = group;
        self.cloud.query.offset = 0;
        self.cloud.query.sort = self.cloud_sort();
        self.cloud_watch_assets(true);
        cx.notify();
    }
}

impl schist_gallery_ui::GalleryHost for Workspace {
    fn caret_on(&self) -> bool {
        Workspace::caret_on(self)
    }
    fn reset_caret_phase(&mut self) {
        Workspace::reset_caret_phase(self);
    }
    fn gallery_thumb_px(&self) -> f32 {
        Workspace::gallery_thumb_px(self)
    }
    fn set_gallery_thumb_px(&mut self, size: f32) {
        Workspace::set_gallery_thumb_px(self, size);
    }
    fn nudge_gallery_thumb_px(&mut self, delta: f32) {
        Workspace::nudge_gallery_thumb_px(self, delta);
    }
    fn set_gallery_group(&mut self, group: GroupBy, cx: &mut Context<Self>) {
        Workspace::set_gallery_group(self, group, cx);
    }
}
