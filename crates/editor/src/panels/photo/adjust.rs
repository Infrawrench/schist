//! The inspector uses the same parameter ranges and layer edits as the
//! adjustment dialogs. Focused values get the shared system text editor.
use super::*;
use crate::workspace::photo_adjustments::{field_id, group_id, value_text, GROUPS};
use schist_adjustments::{ParamSpec, Params};
use schist_ui::TrackColors;

pub(super) fn adjustments(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    let mut body = div()
        .flex()
        .flex_col()
        .child(super::histogram::histogram(ws));
    if ws.doc.is_none() {
        return body
            .child(div().p_3().child(t("common.no_document_open")))
            .into_any_element();
    }
    if ws.is_raw_redevelopment("filter.camera_raw") {
        body = body.child(
            div().p_2().child(
                Button::new("photo-camera-raw", t("menu.filter.camera_raw_development"))
                    .w_full()
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.commit_focused_field();
                        ws.open_filter_dialog("filter.camera_raw", cx);
                    })),
            ),
        );
    }
    for kind in GROUPS {
        let id = group_id(kind);
        let params = ws.photo_params(kind);
        let expanded = ws.photo_group_expanded(kind);
        let changed = params != Params::default_for(kind);
        let mut header = disclosure(id, ui::adjustment_name(kind), expanded, cx);
        if changed {
            header = header.child(
                IconButton::new((gpui::ElementId::from("photo-reset"), id), "refresh")
                    .tooltip(t("common.reset"), None)
                    .size(if ui::touch() { 40. } else { 23. })
                    .icon_size(13.)
                    .on_click(cx.listener(move |ws, _, _, cx| ws.reset_photo_group(kind, cx))),
            );
        }
        body = body.child(header);
        if expanded {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .px(px(10.))
                    .py(px(5.))
                    .children(
                        params
                            .param_specs()
                            .into_iter()
                            .map(|spec| row(ws, kind, spec, cx)),
                    ),
            );
        }
    }
    let more = ws.photo_view.sections.contains("develop-more");
    body = body.child(disclosure("develop-more", t("common.more"), more, cx));
    if more {
        let choices = [
            AdjustmentKind::Exposure,
            AdjustmentKind::Levels,
            AdjustmentKind::Curves,
            AdjustmentKind::ColorBalance,
            AdjustmentKind::BrightnessContrast,
            AdjustmentKind::Vibrance,
            AdjustmentKind::HueSaturation,
            AdjustmentKind::BlackWhite,
            AdjustmentKind::ColorLookup,
        ];
        body = body.child(div().flex().flex_col().p_2().gap_1().children(
            choices.into_iter().enumerate().map(|(i, kind)| {
                Button::new(("photo-add-adjustment", i), ui::adjustment_name(kind))
                    .w_full()
                    .on_click(cx.listener(move |ws, _, _, cx| ws.add_adjustment(kind, cx)))
            }),
        ));
    }
    for (key, id, title) in [
        ("layers", "develop-layers", t("common.layers")),
        ("history", "develop-history", t("panel.history.title")),
    ] {
        if ws.view.hidden_panels.iter().any(|k| k == key) {
            continue;
        }
        let expanded = ws.photo_view.sections.contains(id);
        body = body.child(disclosure(id, title, expanded, cx));
        if expanded {
            let panel = if key == "layers" {
                crate::panels::layers_panel(ws, cx).into_any_element()
            } else {
                crate::panels::history_panel(ws, cx).into_any_element()
            };
            body = body.child(div().flex().flex_col().flex_none().h(px(252.)).child(panel));
        }
    }
    body.pb_2().into_any_element()
}

fn disclosure(
    id: &'static str,
    title: &'static str,
    expanded: bool,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .pr_1()
        .h(px(if ui::touch() { 44. } else { 29. }))
        .border_t_1()
        .border_b_1()
        .border_color(gpui::rgb(palette().divider))
        .bg(gpui::rgb(if schist_ui::is_light() {
            0xe4e4e4
        } else {
            0x262626
        }))
        .child(
            div()
                .id(id)
                .flex()
                .flex_1()
                .h_full()
                .min_w_0()
                .px_2()
                .gap(px(6.))
                .items_center()
                .cursor_pointer()
                .hover(|d| d.bg(gpui::rgb(palette().hover)))
                .child(icon(
                    if expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    11.,
                    palette().text_dim,
                ))
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.commit_focused_field();
                    if !ws.photo_view.sections.remove(id) {
                        ws.photo_view.sections.insert(id);
                    }
                    cx.notify();
                })),
        )
}

fn row(
    ws: &Workspace,
    kind: AdjustmentKind,
    spec: ParamSpec,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let span = spec.max - spec.min;
    let value = value_text(&spec);
    let id = field_id(spec.key);
    let focused = ws.focused_field == Some(id);
    let shown = if focused {
        ws.field_buffer.clone()
    } else {
        value.clone()
    };
    let label = if kind == AdjustmentKind::Light {
        spec.label
    } else {
        t(&format!("actions.param_{}", spec.key))
    };
    let light = schist_ui::is_light();
    let colors = TrackColors {
        track: if light { 0xc4c4c4 } else { 0x494949 },
        fill: if light { 0x767676 } else { 0xa0a0a0 },
    };
    let track = Slider::new(
        SharedString::from(format!("track-{id}")),
        (spec.value - spec.min) / span,
    )
    .fine()
    .colors(colors)
    .flex_1()
    .min_w_0()
    .on_change(cx.listener(move |ws, ratio: &f32, _, cx| {
        ws.preview_photo_value(kind, spec, spec.min + ratio * span, cx);
    }))
    .on_release(cx.listener(|ws, _, _, cx| ws.finish_photo_value(cx)));
    let number = TextInput::new(id, shown)
        .label(label)
        .active(focused)
        .select_on_focus()
        .align_end()
        .text_size(px(if ui::touch() { 14. } else { 11. }))
        .h(px(if ui::touch() { 40. } else { 20. }))
        .w_full()
        .rounded(px(4.))
        .colors(TextInputColors {
            bg: if focused {
                palette().field_bg
            } else if light {
                0xffffff
            } else {
                0x303030
            },
            border: Some(if light { 0xd0d0d0 } else { 0x373737 }),
            ..Default::default()
        })
        .on_focus(cx.listener(move |ws, _, window, cx| {
            ws.focus_canvas(window);
            ws.focus_field(id, value.clone());
            cx.notify();
        }))
        .on_change(cx.listener(Workspace::field_changed));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(if ui::touch() { 46. } else { 25. }))
        .child(
            div()
                .id((gpui::ElementId::from("photo-label"), id))
                .w(px(81.))
                .flex_none()
                .text_size(px(if ui::touch() { 12. } else { 11. }))
                .text_right()
                .truncate()
                .tooltip(ui::tip(label, None))
                .child(label),
        )
        .child(track)
        .child(
            div()
                .flex_none()
                .w(px(if ui::touch() { 58. } else { 46. }))
                .when(focused, |d| {
                    d.on_mouse_down_out(cx.listener(move |ws, _, _, cx| {
                        if ws.focused_field == Some(id) {
                            ws.commit_focused_field();
                            cx.notify();
                        }
                    }))
                })
                .child(number),
        )
}
