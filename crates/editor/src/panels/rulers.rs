//! Rulers down the canvas edges, and dragging guides out of them.

use super::*;

/// Horizontal and vertical rulers around the canvas. Raster rulers also
/// support pulling out guides; Design rulers use page-relative units.
pub fn rulers(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    use crate::design::rulers::{pixel_ticks, ticks};

    let bounds = ws.canvas_bounds();
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let design = ws.design_mode();
    let (size, horizontal, vertical) = if design {
        let origin = ws.design.to_pasteboard(schist_layout::Point::ZERO);
        let scale = ws.design.view.scale;
        let unit = ws.design.ruler_unit;
        (
            32.,
            ticks(origin.x, scale, width, unit),
            ticks(origin.y, scale, height, unit),
        )
    } else {
        // Both strips start at the canvas origin. Starting after the corner
        // square would shift every tick away from its guide by one ruler.
        (
            Workspace::RULER_SIZE,
            pixel_ticks(ws.screen_x(0.) - f32::from(bounds.origin.x), ws.zoom, width),
            pixel_ticks(
                ws.screen_y(0.) - f32::from(bounds.origin.y),
                ws.zoom,
                height,
            ),
        )
    };
    let mark_length = |major: bool| {
        if major {
            if design {
                9.
            } else {
                6.
            }
        } else {
            3.
        }
    };
    let unit = ws.design.ruler_unit;
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(size))
                .bg(gpui::rgb(palette().ruler_bg))
                .overflow_hidden()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                        if ws.design_mode() {
                            let at = ws.design_page_point(ev.position);
                            crate::design::guides::begin(&mut ws.design, true, at);
                        } else {
                            ws.begin_guide(true, ws.doc_y_at(f32::from(ev.position.y)));
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .children(
                    horizontal
                        .into_iter()
                        .filter(|tick| tick.offset >= size)
                        .map(|tick| {
                            let length = mark_length(tick.label.is_some());
                            div()
                                .absolute()
                                .left(px(tick.offset))
                                .top_0()
                                .h(px(size))
                                .child(
                                    div()
                                        .absolute()
                                        .bottom_0()
                                        .w(px(1.0))
                                        .h(px(length))
                                        .bg(gpui::rgb(palette().text_dim)),
                                )
                                .children(tick.label.map(|label| {
                                    div()
                                        .pl(px(2.0))
                                        .whitespace_nowrap()
                                        .line_height(px(12.))
                                        .text_size(px(9.0))
                                        .text_color(gpui::rgb(palette().text_dim))
                                        .child(label)
                                }))
                        }),
                ),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .bottom_0()
                .w(px(size))
                .bg(gpui::rgb(palette().ruler_bg))
                .overflow_hidden()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                        if ws.design_mode() {
                            let at = ws.design_page_point(ev.position);
                            crate::design::guides::begin(&mut ws.design, false, at);
                        } else {
                            ws.begin_guide(false, ws.doc_x_at(f32::from(ev.position.x)));
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .children(
                    vertical
                        .into_iter()
                        .filter(|tick| tick.offset >= size)
                        .map(|tick| {
                            let length = mark_length(tick.label.is_some());
                            div()
                                .absolute()
                                .top(px(tick.offset))
                                .left_0()
                                .w(px(size))
                                .child(
                                    div()
                                        .absolute()
                                        .right_0()
                                        .h(px(1.0))
                                        .w(px(length))
                                        .bg(gpui::rgb(palette().text_dim)),
                                )
                                .children(tick.label.map(|label| {
                                    let label = if design {
                                        label
                                    } else {
                                        // Stack digits inside the narrow strip, away from
                                        // the short tick marks along its right edge.
                                        label
                                            .chars()
                                            .map(|c| c.to_string())
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    };
                                    div()
                                        .pt(px(2.0))
                                        .pl(px(2.0))
                                        .text_size(px(8.0))
                                        .line_height(px(9.))
                                        .text_color(gpui::rgb(palette().text_dim))
                                        .child(label)
                                }))
                        }),
                ),
        )
        .child(if design {
            div()
                .id("design-ruler-unit")
                .absolute()
                .top_0()
                .left_0()
                .size(px(size))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .bg(gpui::rgb(palette().panel_bg))
                .cursor_pointer()
                .tooltip(ui::tip(t("design.ruler_unit_hint"), None))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.design.ruler_unit = ws.design.ruler_unit.next();
                    cx.notify();
                }))
                .child(t(unit.label()))
                .into_any_element()
        } else {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size(px(size))
                .bg(gpui::rgb(palette().panel_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .into_any_element()
        })
        .into_any_element()
}
