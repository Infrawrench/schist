//! Aperture-inspired photo workspace: a left inspector, viewer and browser.
use super::*;
use gpui::{point, size, Bounds, Focusable as _, Pixels, StyledImage as _};
use schist_app_settings::workspaces::{PhotoDisplay, PhotoInspector};
use schist_core::AdjustmentKind;
use schist_i18n::tf;

pub(crate) const VIEWER_BG: u32 = 0x252525;
mod adjust;
mod browser;
mod controls;
mod histogram;
pub(crate) mod location;

pub(crate) fn workspace(
    ws: &mut Workspace,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let display = ws.photo_layout().display;
    let panels = ws.side_panels_shown(window);
    let panels_page = panels && (ui::compact(window) || window.viewport_size().width < px(585.));
    let mut body = div().flex().flex_1().min_h_0().min_w_0();
    if panels {
        body = body.child(inspector(ws, cx).when(panels_page, |d| d.w_full()));
    }
    if !panels_page {
        let mut viewer = div().flex().flex_col().flex_1().min_w_0().min_h_0();
        if display != PhotoDisplay::Browser {
            viewer = viewer
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .child(ws.render_canvas(cx))
                        .children(ws.rulers_shown().then(|| super::rulers(ws, cx))),
                )
                .child(controls::viewer_controls(ws, cx));
        }
        if display != PhotoDisplay::Viewer {
            viewer = viewer.child(browser::browser(
                ws,
                display == PhotoDisplay::Browser,
                window,
                cx,
            ));
        }
        body = body.child(viewer).children(super::ai_sidebar(ws, cx));
    }
    div()
        .id("photo-workspace")
        .when(display == PhotoDisplay::Browser || panels_page, |d| {
            d.track_focus(&ws.focus_handle(cx))
                .on_key_down(cx.listener(|ws, ev, window, cx| {
                    ws.editor_field_key(ev, window, cx);
                }))
        })
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(controls::toolbar(ws, panels, window, cx))
        .child(body)
        .into_any_element()
}

fn inspector(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::Stateful<gpui::Div> {
    ws.refresh_exif();
    let active = ws.photo_layout().inspector;
    let tabs = [
        (PhotoInspector::Library, "common.photos"),
        (PhotoInspector::Info, "panel.info.title"),
        (PhotoInspector::Adjustments, "menu.image.adjustments"),
    ];
    let body = match active {
        PhotoInspector::Library => library(ws, cx),
        PhotoInspector::Info => metadata(ws, cx),
        PhotoInspector::Adjustments => adjust::adjustments(ws, cx),
    };
    div()
        .id("photo-inspector-panel")
        .flex()
        .flex_col()
        .flex_none()
        .min_h_0()
        .w(px(ws.view.panel_width.unwrap_or(284.0).clamp(252., 416.)))
        .bg(ws.backdrop.tint(palette().panel_bg))
        .border_r_1()
        .border_color(gpui::rgb(palette().panel_edge))
        .child(
            div().flex().flex_none().p(px(8.)).pb_0().child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(6.))
                    .bg(gpui::rgb(palette().deep_bg))
                    .border_1()
                    .border_color(gpui::rgb(palette().divider))
                    .children(tabs.into_iter().enumerate().map(|(i, (tab, label))| {
                        div()
                            .id(("photo-inspector-tab", i))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_1()
                            .min_w_0()
                            .when(tab == PhotoInspector::Adjustments, |d| {
                                d.flex_grow().flex_basis(px(24.))
                            })
                            .px_1()
                            .h(px(if ui::touch() { 40. } else { 23. }))
                            .rounded(px(4.))
                            .text_size(px(11.))
                            .cursor_pointer()
                            .tooltip(ui::tip(t(label), None))
                            .when(tab == active, |d| {
                                d.bg(gpui::rgb(if schist_ui::is_light() {
                                    0xffffff
                                } else {
                                    0x414141
                                }))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .shadow_sm()
                            })
                            .when(tab != active, |d| {
                                d.text_color(gpui::rgb(palette().text_dim))
                                    .hover(|d| d.bg(gpui::rgb(palette().hover)))
                            })
                            .child(div().truncate().child(t(label)))
                            .on_click(
                                cx.listener(move |ws, _, _, cx| ws.set_photo_inspector(tab, cx)),
                            )
                    })),
            ),
        )
        .child(
            div()
                .id("photo-inspector-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body)
                .children(location::sidebar(ws, cx)),
        )
}

fn section(label: &'static str) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_2()
        .bg(gpui::rgb(palette().control_bg))
        .border_t_1()
        .border_b_1()
        .border_color(gpui::rgb(palette().divider))
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(label)
}

fn library(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    div()
        .flex()
        .flex_col()
        .child(section(t("library.sidebar.buckets")))
        .children(bucket_rows(ws, cx))
        .child(section(t("workspaces.open_documents")))
        .children(
            ws.tab_strip()
                .into_iter()
                .enumerate()
                .map(|(i, (title, dirty))| {
                    div()
                        .id(("photo-library-document", i))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .text_size(px(12.0))
                        .cursor_pointer()
                        .when(i == ws.active_tab(), |d| {
                            d.bg(gpui::rgb(palette().selection_bg))
                        })
                        .hover(|d| d.bg(gpui::rgb(palette().hover)))
                        .child(icon("navigator", 14.0, palette().text_dim))
                        .child(div().min_w_0().truncate().child(if dirty {
                            tf!("panel.tabs.dirty", title = title)
                        } else {
                            title.to_string()
                        }))
                        .on_click(cx.listener(move |ws, _, _, cx| ws.select_tab(i, cx)))
                }),
        )
        .into_any_element()
}

fn bucket_rows(ws: &mut Workspace, cx: &mut Context<Workspace>) -> Vec<gpui::AnyElement> {
    let mut rows = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    for (index, bucket) in ws.library.buckets.iter().enumerate() {
        let count = bucket
            .contents(|path| ws.library.is_flagged(path))
            .iter()
            .filter(|path| !(ws.view.gallery_hide_nsfw && ws.library.is_flagged(path)))
            .count();
        let name = if bucket.is_smart() {
            format!("\u{2726} {}", bucket.name)
        } else {
            bucket.name.clone()
        };
        rows.push(
            div()
                .id(("photo-bucket", index))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .text_size(px(12.0))
                .cursor_pointer()
                .hover(|d| d.bg(gpui::rgb(palette().hover)))
                .child(icon("folder", 14.0, palette().text_dim))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    div()
                        .text_color(gpui::rgb(palette().text_dim))
                        .child(count.to_string()),
                )
                .on_click(cx.listener(move |ws, _, _, cx| ws.open_photo_bucket(index, cx)))
                .into_any_element(),
        );
    }
    // Cloud rows already implement bucket browsing, pagination and smart markers.
    rows.extend(crate::workspace::cloud_view::bucket_rows(ws, cx));
    rows
}

fn metadata(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    ws.refresh_exif();
    let exif = ws.exif.as_ref().and_then(|(_, exif)| exif.clone());
    let mut body = div().flex().flex_col().child(super::navigator(ws, cx));
    if let Some(doc) = ws.doc.as_ref() {
        body = body
            .child(div().p_3().text_size(px(12.0)).child(doc.title.clone()))
            .child(div().px_3().pb_3().text_size(px(11.0)).child(tf!(
                "panel.info.size",
                w = doc.width,
                h = doc.height,
                mp = format!("{:.1}", doc.width as f64 * doc.height as f64 / 1_000_000.0)
            )));
    }
    if let Some(exif) = exif {
        body = body.child(super::info::info_panel(ws, &exif, cx));
    }
    body.into_any_element()
}
