//! Shared interactive map surface for the editor and gallery.
use super::*;
use gpui::prelude::FluentBuilder as _;
use schist_i18n::t;
pub use schist_map_view::*;

impl Workspace {
    pub(super) fn map_mut(&mut self, slot: MapSlot) -> &mut MapState {
        match slot {
            #[cfg(not(target_arch = "wasm32"))]
            MapSlot::Gallery => &mut self.library.map,
            #[cfg(not(target_arch = "wasm32"))]
            MapSlot::World => &mut self.library.world_map,
            MapSlot::Info => &mut self.info_map,
            MapSlot::Detail => &mut self.photo_view.detail_map,
            #[cfg(not(target_arch = "wasm32"))]
            MapSlot::Geotag => &mut self.library.geotag.map,
            #[cfg(target_arch = "wasm32")]
            _ => unreachable!("the local gallery is native-only"),
        }
    }
    pub(super) fn prepare_map_paint(
        &mut self,
        slot: MapSlot,
        bounds: Bounds<Pixels>,
        scale: f32,
    ) -> MapPaint {
        self.map_mut(slot).prepare_paint(bounds, scale)
    }
    pub(super) fn kick_map_tiles(&mut self, slot: MapSlot, cx: &mut Context<Self>) {
        self.map_mut(slot)
            .load_tiles(move |ws| ws.map_mut(slot), cx);
    }
}

/// A wheel event's vertical travel in pixels: a mouse wheel reports
/// lines, a trackpad pixels, and both should mean the same thing.
fn wheel_pixels(ev: &gpui::ScrollWheelEvent) -> f32 {
    match ev.delta {
        gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
        gpui::ScrollDelta::Lines(l) => l.y * 40.0,
    }
}

pub(crate) fn map_element(
    ws: &mut Workspace,
    slot: MapSlot,
    height: f32,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let entity = cx.entity();
    let draw_mode = ws.map_mut(slot).draw_mode;
    let fill = matches!(slot, MapSlot::World | MapSlot::Detail);
    div()
        .id(match slot {
            MapSlot::Gallery => "gallery-map",
            MapSlot::World => "world-map",
            MapSlot::Info => "info-map",
            MapSlot::Detail => "photo-map-detail",
            MapSlot::Geotag => "geotag-map",
        })
        .relative()
        .w_full()
        .when(fill, |el| el.h_full())
        .when(!fill, |el| el.h(px(height)))
        .flex_none()
        .overflow_hidden()
        .rounded_sm()
        .border_1()
        .border_color(gpui::rgb(crate::ui::palette().edge))
        .cursor(if draw_mode {
            gpui::CursorStyle::Crosshair
        } else {
            gpui::CursorStyle::OpenHand
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, ev: &MouseDownEvent, _w, cx| {
                let pos = (f32::from(ev.position.x), f32::from(ev.position.y));
                let map = ws.map_mut(slot);
                // Shift-drag is reserved for the boundary editor.
                let drawing = slot == MapSlot::Gallery && (ev.modifiers.shift || map.draw_mode);
                map.begin_drag(pos, drawing);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |ws, ev: &MouseMoveEvent, _w, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                let pos = (f32::from(ev.position.x), f32::from(ev.position.y));
                if ws.map_mut(slot).drag_to(pos) {
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |ws, _ev: &MouseUpEvent, _w, cx| {
                ws.map_mut(slot).end_drag();
                cx.notify();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |ws, _, _, cx| {
                if ws.map_mut(slot).drag.is_some() {
                    ws.map_mut(slot).end_drag();
                    cx.notify();
                }
            }),
        )
        .on_scroll_wheel(cx.listener(move |ws, ev: &gpui::ScrollWheelEvent, _w, cx| {
            let dy = wheel_pixels(ev);
            let pos = (f32::from(ev.position.x), f32::from(ev.position.y));
            if ws.map_mut(slot).wheel(dy, pos) {
                cx.notify();
            }
            // The wheel over a map is zoom, as on every web map — not
            // a scroll of whatever panel the map sits in.
            cx.stop_propagation();
        }))
        .child(
            canvas(
                move |bounds, window, cx| {
                    // Scrolling a photograph past the inspector need not
                    // fetch tiles for a map that has never been visible.
                    let visible = bounds.intersect(&window.content_mask().bounds);
                    if visible.size.height <= px(0.) || visible.size.width <= px(0.) {
                        entity.update(cx, |ws, _| ws.map_mut(slot).cancel_queued_tiles());
                        return (MapPaint::default(), Vec::new());
                    }
                    let scale = window.scale_factor();
                    let (paint, markers) = entity.update(cx, |ws, cx| {
                        let paint = ws.prepare_map_paint(slot, bounds, scale);
                        // Whatever this frame queued starts fetching.
                        ws.kick_map_tiles(slot, cx);
                        #[cfg(target_arch = "wasm32")]
                        let markers: Vec<(
                            Point<Pixels>,
                            gpui::AnyElement,
                        )> = Vec::new();
                        #[cfg(not(target_arch = "wasm32"))]
                        let markers = if slot == MapSlot::World {
                            super::library_view::prepare_photo_markers(ws, bounds, cx)
                        } else {
                            Vec::new()
                        };
                        (paint, markers)
                    });
                    let markers = markers
                        .into_iter()
                        .map(|(origin, mut marker)| {
                            marker.prepaint_as_root(
                                origin,
                                size(
                                    gpui::AvailableSpace::MinContent,
                                    gpui::AvailableSpace::MinContent,
                                ),
                                window,
                                cx,
                            );
                            marker
                        })
                        .collect();
                    (paint, markers)
                },
                move |bounds,
                      (paint, mut markers): (MapPaint, Vec<gpui::AnyElement>),
                      window,
                      cx| {
                    for image in paint.retired {
                        let _ = window.drop_image(image);
                    }
                    if slot == MapSlot::World {
                        window.paint_quad(gpui::fill(bounds, gpui::rgb(0xF2EFE9)));
                    }
                    // Sea-grey where a tile has not arrived, so loading
                    // reads as loading rather than as a hole.
                    for rect in paint.missing {
                        window.paint_quad(gpui::fill(rect, gpui::rgb(0xC9D4DC)));
                    }
                    // Each tile image carries a one-pixel gutter: draw it
                    // that much larger and clip to the true tile, so the
                    // bilinear filter never reaches past the tile's edge.
                    for (rect, img) in paint.tiles {
                        let gutter_x = rect.size.width * (TILE_GUTTER as f32 / 256.0);
                        let gutter_y = rect.size.height * (TILE_GUTTER as f32 / 256.0);
                        let padded = gpui::Bounds {
                            origin: gpui::point(rect.origin.x - gutter_x, rect.origin.y - gutter_y),
                            size: gpui::size(
                                rect.size.width + gutter_x * 2.0,
                                rect.size.height + gutter_y * 2.0,
                            ),
                        };
                        window.with_content_mask(
                            Some(gpui::ContentMask { bounds: rect }),
                            |window| {
                                let _ = window.paint_image(
                                    padded,
                                    gpui::Corners::default(),
                                    img,
                                    0,
                                    false,
                                );
                            },
                        );
                    }
                    if let Some(sel) = paint.selection {
                        window.paint_quad(gpui::fill(sel, gpui::rgba(0x4A90D930)));
                        window.paint_quad(gpui::outline(
                            sel,
                            gpui::rgb(0x2A66B0),
                            gpui::BorderStyle::Solid,
                        ));
                    }
                    // A GPS track: a white casing under a blue line, so it
                    // reads over both streets and parks.
                    for (width, color) in
                        [(5.0, gpui::rgba(0xFFFFFFD0)), (2.5, gpui::rgba(0x1D63D8FF))]
                    {
                        for line in &paint.tracks {
                            let mut builder = gpui::PathBuilder::stroke(px(width));
                            builder.move_to(line[0]);
                            for at in &line[1..] {
                                builder.line_to(*at);
                            }
                            if let Ok(path) = builder.build() {
                                window.paint_path(path, color);
                            }
                        }
                    }
                    // The blip: a white-ringed red dot, the way every
                    // map marks "you are here". Many photos (a geotag
                    // preview) get smaller dots.
                    let many = paint.markers.len() > 1;
                    for at in paint.markers {
                        let dot = |r: f32, color: gpui::Rgba| {
                            let mut quad = gpui::fill(
                                gpui::Bounds {
                                    origin: gpui::point(at.x - px(r), at.y - px(r)),
                                    size: gpui::size(px(r * 2.0), px(r * 2.0)),
                                },
                                color,
                            );
                            quad.corner_radii = gpui::Corners::all(px(r));
                            quad
                        };
                        let scale = if many { 0.6 } else { 1.0 };
                        window.paint_quad(dot(9.0 * scale, gpui::rgba(0xFFFFFFE0)));
                        window.paint_quad(dot(6.5 * scale, gpui::rgb(0xE0362B)));
                    }
                    for marker in &mut markers {
                        marker.paint(window, cx);
                    }
                },
            )
            .size_full(),
        )
        // Attribution rides the map's own corner, the way every web map
        // carries it, where it cannot collide with the dialog's rows.
        .child(
            div()
                .absolute()
                .bottom(px(2.0))
                .right(px(4.0))
                .px_1()
                .rounded_sm()
                .bg(gpui::rgba(0xFFFFFFB0))
                .text_size(px(9.0))
                .text_color(gpui::rgb(0x333333))
                .child(t("library.map.attribution")),
        )
}

/// An explicit clear in XMP or a cloud record overrides the camera fix.
/// Coordinates may also be the only metadata for a PNG or a remote file.
pub(super) fn with_location(
    summary: Option<schist_gallery::ExifSummary>,
    location: Option<Option<(f64, f64)>>,
) -> Option<schist_gallery::ExifSummary> {
    let mut summary = summary.unwrap_or_default();
    let fix = location
        .unwrap_or(summary.gps)
        .filter(|&(lat, lon)| valid_position(lat, lon));
    if fix != summary.gps {
        summary.altitude_m = None;
    }
    summary.gps = fix;
    (!summary.is_empty()).then_some(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_uses_the_gallery_override_even_when_explicitly_cleared() {
        let fix = (48.8582, 2.2945);
        let camera = schist_gallery::ExifSummary {
            gps: Some(fix),
            altitude_m: Some(100.),
            lens: Some("50 mm".to_owned()),
            ..Default::default()
        };
        assert_eq!(
            with_location(Some(camera.clone()), None),
            Some(camera.clone())
        );
        let cleared = with_location(Some(camera), Some(None)).unwrap();
        assert_eq!(cleared.gps, None);
        assert_eq!(cleared.altitude_m, None);
        assert!(cleared.lens.is_some());
        assert_eq!(with_location(None, Some(Some(fix))).unwrap().gps, Some(fix));
        assert!(with_location(None, Some(Some((0., 0.)))).is_none());
        assert!(with_location(None, Some(Some((99., -40.)))).is_none());
    }
}
