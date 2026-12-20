//! A compact location section shared by both photo and full-editor sidebars.
//! The large view keeps its own camera so it can always open on the pin.
use super::*;
use crate::workspace::{map_element, MapSlot};

const DETAIL_ZOOM: i32 = 16;

fn fix(ws: &Workspace) -> Option<(f64, f64)> {
    ws.exif.as_ref()?.1.as_ref()?.gps
}

fn caption(ws: &Workspace) -> String {
    let Some((lat, lon)) = fix(ws) else {
        return String::new();
    };
    let mut text = format!("{lat:.5}°, {lon:.5}°");
    if let Some(alt) = ws.exif.as_ref().and_then(|(_, e)| e.as_ref()?.altitude_m) {
        text.push_str(&format!(" · {alt:.0} m"));
    }
    text
}

fn detail(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(pin) = fix(ws) else { return };
    ws.photo_view
        .detail_map
        .show_photo(Some(pin), DETAIL_ZOOM.max(ws.info_map.zoom));
    ws.open_modal(Modal::PhotoLocation, cx);
}

pub(crate) fn sidebar(ws: &mut Workspace, cx: &mut Context<Workspace>) -> Option<gpui::AnyElement> {
    fix(ws)?;
    let place = ws
        .photo_view
        .place
        .clone()
        .unwrap_or_else(|| t("panel.info.where").to_owned());
    let photo = ws.photo_workspace();
    let show_tips = ws.modal.is_none() && ws.context_menu.is_none();
    let action = if ui::touch() { 40. } else { 26. };
    Some(
        div()
            .flex()
            .flex_col()
            .flex_none()
            .when(photo, |d| {
                d.mt_1()
                    .px(px(10.))
                    .pb(px(10.))
                    .border_t_1()
                    .border_color(gpui::rgb(palette().divider))
            })
            .child(
                div()
                    .id("photo-location-caption")
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(action + 5.))
                    .cursor_pointer()
                    .when(show_tips, |d| {
                        d.tooltip(ui::tip(t("library.sidebar.world_map"), None))
                    })
                    .on_click(cx.listener(|ws, _, _, cx| detail(ws, cx)))
                    .child(icon("photo-pin", 15., palette().text_dim))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(place),
                    ),
            )
            .child(
                div()
                    .relative()
                    .rounded(px(5.))
                    .overflow_hidden()
                    .child(map_element(
                        ws,
                        MapSlot::Info,
                        if photo { 148. } else { 128. },
                        cx,
                    ))
                    .child(
                        div()
                            .absolute()
                            .top_1()
                            .right_1()
                            .rounded(px(5.))
                            .shadow_md()
                            .bg(gpui::rgb(palette().panel_bg))
                            .child(
                                IconButton::new("expand-location", "photo-expand")
                                    .when(show_tips, |button| {
                                        button.tooltip(t("library.sidebar.world_map"), None)
                                    })
                                    .size(action)
                                    .icon_size(15.)
                                    .on_click(cx.listener(|ws, _, _, cx| detail(ws, cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .pt_1()
                    .text_size(px(10.5))
                    .text_color(gpui::rgb(palette().text_dim))
                    .truncate()
                    .child(caption(ws)),
            )
            .into_any_element(),
    )
}

pub(crate) fn dialog(ws: &mut Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let place = ws
        .photo_view
        .place
        .clone()
        .unwrap_or_else(|| t("panel.info.where").to_owned());
    let action = if ui::touch() { 42. } else { 32. };
    let toolbar = div()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .child(icon("photo-pin", 18., palette().text_dim))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .px_1()
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(place),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(gpui::rgb(palette().text_dim))
                        .child(caption(ws)),
                ),
        )
        .children(
            [
                ("map-detail-minus", "minus", "menu.view.zoom_out", -1),
                ("map-detail-plus", "plus", "menu.view.zoom_in", 1),
            ]
            .into_iter()
            .map(|(id, image, label, direction)| {
                IconButton::new(id, image)
                    .size(action)
                    .icon_size(16.)
                    .tooltip(t(label), None)
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.photo_view.detail_map.zoom_center(direction);
                        cx.notify();
                    }))
            }),
        )
        .child(
            IconButton::new("map-detail-recenter", "photo-pin")
                .size(action)
                .icon_size(17.)
                .tooltip(t("library.map.reset_view"), None)
                .on_click(cx.listener(|ws, _, _, cx| {
                    let pin = fix(ws);
                    ws.photo_view.detail_map.show_photo(pin, DETAIL_ZOOM);
                    cx.notify();
                })),
        )
        .child(
            IconButton::new("map-detail-close", "close")
                .size(action)
                .icon_size(16.)
                .tooltip(t("common.close"), None)
                .on_click(cx.listener(|ws, _, _, cx| ws.close_modal(cx))),
        );
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::rgba(0x00000090))
        .p(px(if ui::touch() { 8. } else { 24. }))
        .child(
            div()
                .flex()
                .flex_col()
                .size_full()
                .max_w(px(1160.))
                .max_h(px(800.))
                .rounded(px(8.))
                .shadow_lg()
                .overflow_hidden()
                .bg(gpui::rgb(palette().panel_bg))
                .text_color(gpui::rgb(palette().text))
                .child(toolbar)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(map_element(ws, MapSlot::Detail, 0., cx)),
                ),
        )
}
