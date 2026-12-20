//! Photo controls stay in the same positions as the viewer changes.
//! On small screens the labels move into tooltips.
use super::*;

fn tint(light: u32, dark: u32) -> u32 {
    if schist_ui::is_light() {
        light
    } else {
        dark
    }
}

fn surface(ws: &Workspace) -> gpui::Background {
    gpui::linear_gradient(
        180.,
        gpui::linear_color_stop(ws.backdrop.tint(tint(0xe7e7e7, 0x353535)), 0.),
        gpui::linear_color_stop(ws.backdrop.tint(tint(0xd7d7d7, 0x2c2c2c)), 1.),
    )
}

fn tool(
    name: &'static str,
    label: &'static str,
    active: bool,
    labels: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(name)
        .flex()
        .flex_col()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .px(px(if labels { 9. } else { 5. }))
        .min_w(px(if labels {
            52.
        } else if ui::touch() {
            42.
        } else {
            30.
        }))
        .max_w(px(138.))
        .h_full()
        .rounded(px(5.))
        .cursor_pointer()
        .when(active, |d| d.bg(gpui::rgb(tint(0xbebebe, 0x494949))))
        .hover(|d| d.bg(gpui::rgb(tint(0xc6c6c6, 0x444444))))
        .active(|d| d.bg(gpui::rgb(tint(0xb4b4b4, 0x505050))))
        .tooltip(ui::tip(label, None))
        .child(icon(
            name,
            if labels { 20. } else { 18. },
            tint(0x3c3c3c, 0xe5e5e5),
        ))
        .when(labels, |d| {
            d.child(
                div()
                    .truncate()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .child(label),
            )
        })
}

pub(super) fn toolbar(
    ws: &Workspace,
    panels: bool,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let display = ws.photo_layout().display;
    let modes = [
        (
            PhotoDisplay::Browser,
            "photo-grid",
            t("menu.view.grid").to_owned(),
        ),
        (
            PhotoDisplay::Split,
            "photo-split",
            format!("{} + {}", t("common.photos"), t("common.preview")),
        ),
        (
            PhotoDisplay::Viewer,
            "photo-viewer",
            t("common.preview").to_owned(),
        ),
    ];
    let w = f32::from(window.viewport_size().width);
    let labels = w >= 890. && !ui::touch();
    let narrow = w < 520.;
    let (index, count) = ws.photo_position();
    let button_size = if ui::touch() { 40. } else { 30. };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(if narrow { 0. } else { 3. }))
        .h(px(if labels {
            54.
        } else if ui::touch() {
            50.
        } else {
            40.
        }))
        .px(px(if narrow { 3. } else { 9. }))
        .py(px(5.))
        .bg(surface(ws))
        .border_b_1()
        .border_color(gpui::rgb(palette().panel_edge))
        .child(
            tool("photo-gallery", t("menu.gallery"), false, labels)
                .on_click(cx.listener(|ws, _, window, cx| ws.photo_gallery(window, cx))),
        )
        .child(
            tool(
                "photo-inspector",
                if panels {
                    t("design.collapse_panels")
                } else {
                    t("design.expand_panels")
                },
                panels,
                labels,
            )
            .on_click(cx.listener(|ws, _, window, cx| ws.toggle_side_panels(window, cx))),
        )
        .when(!narrow, |d| {
            d.child(
                div()
                    .w(px(1.))
                    .h(px(24.))
                    .mx_1()
                    .bg(gpui::rgb(palette().edge)),
            )
            .child(
                tool("folder", t("common.open"), false, labels).on_click(cx.listener(
                    |ws, _, window, cx| crate::panels::run_app_item(ws, AppItem::Open, window, cx),
                )),
            )
        })
        .when(ws.doc.is_some(), |d| {
            d.child(
                tool("photo-save", t("common.save"), false, labels)
                    .on_click(cx.listener(|ws, _, window, cx| ws.save_current(window, cx))),
            )
            .when(!narrow, |d| {
                d.child(
                    tool("photo-export", t("common.export"), false, labels).on_click(cx.listener(
                        |ws, _, window, cx| {
                            crate::panels::run_app_item(ws, AppItem::Export, window, cx)
                        },
                    )),
                )
            })
        })
        .child(div().flex_1())
        .when(!narrow && count > 0, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .mr_3()
                    .child(
                        IconButton::new("photo-previous", "photo-prev")
                            .size(button_size)
                            .icon_size(15.)
                            .tooltip(t("slideshow.previous"), None)
                            .disabled(index == 0)
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.show_photo(index.saturating_sub(1), cx)
                            })),
                    )
                    .child(
                        div()
                            .id("photo-index")
                            .text_size(px(11.))
                            .min_w(px(56.))
                            .text_center()
                            .child(format!("{} / {}", index + 1, count))
                            .tooltip(ui::tip(
                                crate::workspace::gallery_chrome::photo_count(count),
                                None,
                            )),
                    )
                    .child(
                        IconButton::new("photo-next-btn", "photo-next")
                            .size(button_size)
                            .icon_size(15.)
                            .tooltip(t("common.next"), None)
                            .disabled(index + 1 >= count)
                            .on_click(
                                cx.listener(move |ws, _, _, cx| ws.show_photo(index + 1, cx)),
                            ),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(1.))
                .p(px(2.))
                .bg(gpui::rgb(tint(0xc5c5c5, 0x222222)))
                .rounded(px(6.))
                .children(modes.into_iter().map(|(mode, name, label)| {
                    let selected = display == mode;
                    div()
                        .id(name)
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(if labels { 40. } else { button_size }))
                        .h(px(if ui::touch() { 38. } else { 25. }))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .when(selected, |d| {
                            d.bg(gpui::rgb(tint(0xf9f9f9, 0x535353))).shadow_sm()
                        })
                        .when(!selected, |d| {
                            d.hover(|d| d.bg(gpui::rgb(tint(0xd4d4d4, 0x393939))))
                        })
                        .tooltip(ui::tip(label, None))
                        .child(icon(
                            name,
                            16.,
                            if selected {
                                palette().text
                            } else {
                                tint(0x444444, 0xb2b2b2)
                            },
                        ))
                        .on_click(cx.listener(move |ws, _, _, cx| ws.set_photo_display(mode, cx)))
                })),
        )
        .child(
            tool(
                "photo-editor",
                t("dialog.open.open_in_editor"),
                false,
                labels,
            )
            .on_click(cx.listener(|ws, _, _, cx| ws.full_editor(cx))),
        )
}

pub(super) fn viewer_controls(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let tools: Vec<_> = ["hand", "crop", "zoom"]
        .into_iter()
        .filter_map(|id| {
            ws.registry
                .tools()
                .find(|tool| tool.id() == id)
                .map(|tool| (id, tool.name()))
        })
        .collect();
    let title = ws
        .doc
        .as_ref()
        .map(|d| {
            if d.dirty {
                tf!("panel.tabs.dirty", title = d.title)
            } else {
                d.title.clone()
            }
        })
        .unwrap_or_default();
    let zoom = ws.viewport_zoom() * 100.;
    let zoom_label = if zoom < 10. {
        format!("{zoom:.1}%")
    } else {
        format!("{zoom:.0}%")
    };
    let button_size = if ui::touch() { 40. } else { 25. };
    div()
        .flex()
        .items_center()
        .gap_px()
        .flex_none()
        .px_2()
        .h(px(button_size + 8.))
        .bg(surface(ws))
        .border_t_1()
        .border_b_1()
        .border_color(gpui::rgb(palette().panel_edge))
        .children(tools.into_iter().map(|(id, label)| {
            IconButton::new(SharedString::from(format!("photo-tool-{id}")), id)
                .size(button_size)
                .icon_size(15.)
                .active(ws.editor.active_tool == id)
                .tooltip(label, None)
                .on_click(cx.listener(move |ws, _, _, cx| ws.activate_tool(id, cx)))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_center()
                .text_size(px(11.))
                .px_2()
                .child(title),
        )
        .child(
            IconButton::new("photo-fit-btn", "photo-fit")
                .size(button_size)
                .icon_size(16.)
                .tooltip(t("menu.view.fit_on_screen"), None)
                .disabled(ws.doc.is_none())
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.fit_to_view();
                    cx.notify();
                })),
        )
        .child(
            Button::new("photo-actual", zoom_label)
                .ghost()
                .min_w(px(51.))
                .h(px(button_size))
                .tooltip(t("menu.view.actual_size"), None)
                .disabled(ws.doc.is_none())
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.set_zoom(1.);
                    cx.notify();
                })),
        )
}
