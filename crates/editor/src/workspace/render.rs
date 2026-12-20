//! Painting: the canvas element and the window layout around it.

use super::*;
use schist_i18n::tf;

impl Workspace {
    /// Everything the paint closure needs, computed with &mut self.
    pub(super) fn prepare_paint(
        &mut self,
        bounds: Bounds<Pixels>,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> PaintJob {
        #[cfg(target_arch = "wasm32")]
        {
            self.ensure_browser_gpu(cx);
            // Gesture snapshots and an empty canvas also supersede older work.
            self.browser_gpu.requested = None;
        }
        self.canvas_bounds = bounds;
        // The fit a fresh document owes itself, now that the bounds are
        // real rather than whatever the canvas last knew.
        if self.pending_fit {
            self.pending_fit = false;
            let previous = self.zoom;
            self.fit_to_view();
            // Chrome was built before the canvas knew its size.
            if self.zoom != previous {
                cx.notify();
            }
        }
        let mut preview_changed = false;
        #[cfg(target_arch = "wasm32")]
        let mut gpu_preview = None;
        if let (Some(doc), Some(tool)) = (
            self.doc.as_mut(),
            self.registry.tool_mut(self.editor.active_tool),
        ) {
            preview_changed = tool.flush_preview(&mut ToolCtx {
                doc,
                state: &mut self.editor,
            });
            #[cfg(target_arch = "wasm32")]
            {
                gpu_preview = tool.take_gpu_edit();
            }
        }
        if preview_changed {
            self.refresh_after_change();
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(request) = gpu_preview {
            self.queue_browser_edit(request, cx);
        }
        let mut job = PaintJob::default();
        // Taken before the no-document return so replaced images still get
        // their atlas slots released while no document is open.
        job.retired.extend(std::mem::take(&mut self.retired_images));
        let Some(doc) = self.doc.as_ref() else {
            return job;
        };
        let canvas_rect = doc.canvas_rect();
        let zoom = self.zoom;
        // Immutable-phase data, captured by value so the mutable phase
        // below (preview/tile-image builds) doesn't fight the borrows.
        let selection_generation = doc.selection.generation();
        let ant_phase = self.ant_phase;
        let has_selection = !doc.selection.is_empty() && !doc.selection.bounds().is_empty();
        let active_note = self.active_note();
        let mut guides = doc.guides.clone();
        if let Some(dragging) = self.dragging_guide {
            guides.push(dragging);
        }
        let tool_id = self.editor.active_tool;
        let mut overlays = self
            .registry
            .tool_mut(tool_id)
            .map(|t| t.overlays(doc, &self.editor))
            .unwrap_or_default();
        // What queued and running removals painted stays up until their
        // results land, whichever tool is active by then.
        overlays.splice(0..0, self.tool_jobs.overlays().cloned());
        self.tool_has_overlay = !overlays.is_empty();
        if self.editor.seamless_painting {
            // Mark the actual export area while neighbouring repeats remain paintable.
            let (w, h) = (doc.width as f32, doc.height as f32);
            for ((x1, y1), (x2, y2)) in [
                ((0.0, 0.0), (w, 0.0)),
                ((w, 0.0), (w, h)),
                ((w, h), (0.0, h)),
                ((0.0, h), (0.0, 0.0)),
            ] {
                overlays.push(Overlay::GuideLine { x1, y1, x2, y2 });
            }
        }
        // The active stored path is always visible, whichever tool is in
        // use -- otherwise a path drawn with the pen would vanish the
        // moment you switched to something else.
        if !PATH_TOOLS.contains(&tool_id) {
            if let Some(path) = doc.active_path.and_then(|i| doc.paths.get(i)) {
                for sub in &schist_tools_vector::paths::flatten(path).subpaths {
                    if sub.len() >= 2 {
                        overlays.push(schist_plugin_api::Overlay::AntsPolygon(sub.clone()));
                    }
                }
            }
        }
        // Notes, under every tool. They are the document's, not the Note
        // tool's, and drawing them from the tool put them on screen only
        // while it happened to be held. View ▸ Notes hides them
        // deliberately, and ⌘H with the rest of the extras.
        //
        // Appended after `tool_has_overlay` is set on purpose: that flag
        // runs the marching-ants ticker, and a static marker has nothing
        // to march.
        if self.view.notes && self.view.extras {
            overlays.extend(schist_tools_doc::note_overlays(doc, active_note));
        }
        let origin = (
            f32::from(bounds.origin.x) + f32::from(self.offset.x),
            f32::from(bounds.origin.y) + f32::from(self.offset.y),
        );
        // Overlays are drawn in window space, so they rotate about the
        // canvas element's centre exactly as the pixels do.
        let rot = self.rotation;
        let rot_centre = (
            f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0,
            f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0,
        );
        let to_screen = move |x: f32, y: f32| -> Point<Pixels> {
            let (sx, sy) = (origin.0 + x * zoom, origin.1 + y * zoom);
            if rot == 0.0 {
                return point(px(sx), px(sy));
            }
            let (s, c) = rot.sin_cos();
            let (ox, oy) = (sx - rot_centre.0, sy - rot_centre.1);
            point(
                px(ox * c - oy * s + rot_centre.0),
                px(ox * s + oy * c + rot_centre.1),
            )
        };
        // Snap a document-space coordinate to the device-pixel grid.
        // Abutting quads MUST share bit-identical edges or fractional
        // zoom/pan leaves sub-pixel gaps between tiles that show through
        // as hairline seams; computing every tile's edges through this one
        // function (same input -> same output) guarantees they meet.
        let sf = scale_factor.max(0.01);
        let snap_x = move |x: f32| ((origin.0 + x * zoom) * sf).round() / sf;
        let snap_y = move |y: f32| ((origin.1 + y * zoom) * sf).round() / sf;
        let snapped_bounds = move |rect: IntRect| -> Bounds<Pixels> {
            let x0 = snap_x(rect.left as f32);
            let x1 = snap_x(rect.right as f32);
            let y0 = snap_y(rect.top as f32);
            let y1 = snap_y(rect.bottom as f32);
            Bounds {
                origin: point(px(x0), px(y0)),
                size: size(px(x1 - x0), px(y1 - y0)),
            }
        };

        let restore = self
            .photo_view
            .draft
            .as_ref()
            .zip(self.doc.as_mut())
            .and_then(|(draft, doc)| draft.install(doc));
        if !self.editor.seamless_painting
            && zoom <= preview_zoom_cutoff(scale_factor)
            && !self.has_browser_gpu()
        {
            // Far out, compositing every tile would be wasteful; the
            // downscaled preview is already one seamless image.
            if let Some(img) = self.refresh_preview() {
                job.tiles.push((snapped_bounds(canvas_rect), img));
            }
        } else if let Some(quad) = self
            .gesture_viewport_quad(bounds, scale_factor)
            .filter(|_| !self.warm_pan_frame_ready(bounds, scale_factor, canvas_rect))
        {
            // Zooming out or panning can expose ground the stale image
            // never covered; fill it with the surround so those edges
            // don't flash stale pixels or bare window.
            let surround = self.canvas_surround();
            job.backdrop = Some((bounds, gpui::rgb(surround).into()));
            job.tiles.push(quad);
            // Re-aim the prefetch queue at wherever the view is right
            // now, on-screen tiles first: mid-gesture nothing else
            // composites them, and a queue left pointing at where the
            // gesture started would warm the wrong neighbourhood.
            let sf = scale_factor.max(0.01);
            let w = (f32::from(bounds.size.width) * sf).round().max(1.0) as usize;
            let h = (f32::from(bounds.size.height) * sf).round().max(1.0) as usize;
            let visible = self.visible_doc_rect(w, h, sf, canvas_rect);
            self.rebuild_prefetch_queue(canvas_rect, visible, true);
        } else if let Some(quad) = self.assemble_viewport(bounds, scale_factor, cx) {
            // A pending browser frame keeps the old texture at the current
            // transform. Its edges can expose surround after zooming out.
            job.backdrop = Some((bounds, gpui::rgb(self.canvas_surround()).into()));
            job.tiles.push(quad);
        }
        // End the temporary edit before any overlays inspect the document.
        if let Some((restore, doc)) = restore.zip(self.doc.as_mut()) {
            restore.finish(doc);
        }

        // Animation playback and onion skins, over the artwork. Sized to
        // the document as displayed, so zooming out does not composite
        // more than the screen can show.
        let display_edge =
            (canvas_rect.width().max(canvas_rect.height()) as f32 * zoom * scale_factor).ceil();
        for image in self.animation_overlays(display_edge.max(1.0) as u32) {
            job.tiles.push((snapped_bounds(canvas_rect), image));
        }

        job.retired.extend(std::mem::take(&mut self.retired_images));

        // Document border. An axis-aligned rectangle cannot follow a
        // rotated view, so when the view is turned it is drawn as a path
        // through `to_screen` instead.
        if self.rotation == 0.0 {
            job.outlines
                .push((snapped_bounds(canvas_rect), gpui::rgb(0x000000).into()));
        } else {
            let corners = [
                (canvas_rect.left as f32, canvas_rect.top as f32),
                (canvas_rect.right as f32, canvas_rect.top as f32),
                (canvas_rect.right as f32, canvas_rect.bottom as f32),
                (canvas_rect.left as f32, canvas_rect.bottom as f32),
                (canvas_rect.left as f32, canvas_rect.top as f32),
            ];
            job.polylines.push((
                corners.iter().map(|(x, y)| to_screen(*x, *y)).collect(),
                gpui::rgb(0x000000).into(),
            ));
        }

        // Grid, then guides: both are view chrome, hidden by ⌘H. They are
        // drawn as thin axis-aligned quads, so a rotated view hides them
        // rather than showing them pointing the wrong way.
        if self.view.extras && self.rotation == 0.0 {
            let view = self.view.clone();
            let canvas_w = canvas_rect.width() as f32;
            let canvas_h = canvas_rect.height() as f32;
            let hair = (1.0 / scale_factor.max(0.01)).max(0.5);
            if view.grid && view.grid_spacing > 0.5 {
                let spacing_px = view.grid_spacing * zoom;
                // Skip the grid when it would alias into a solid block.
                if spacing_px >= 4.0 {
                    let mut x = 0.0;
                    while x <= canvas_w {
                        let sx = snap_x(x);
                        job.lines.push((
                            Bounds {
                                origin: point(px(sx), px(snap_y(0.0))),
                                size: size(px(hair), px(snap_y(canvas_h) - snap_y(0.0))),
                            },
                            gpui::rgba(0x8899AA55).into(),
                        ));
                        x += view.grid_spacing;
                    }
                    let mut y = 0.0;
                    while y <= canvas_h {
                        let sy = snap_y(y);
                        job.lines.push((
                            Bounds {
                                origin: point(px(snap_x(0.0)), px(sy)),
                                size: size(px(snap_x(canvas_w) - snap_x(0.0)), px(hair)),
                            },
                            gpui::rgba(0x8899AA55).into(),
                        ));
                        y += view.grid_spacing;
                    }
                }
            }
            if view.guides {
                for guide in guides.iter() {
                    if guide.horizontal {
                        job.lines.push((
                            Bounds {
                                origin: point(px(snap_x(0.0)), px(snap_y(guide.position))),
                                size: size(px(snap_x(canvas_w) - snap_x(0.0)), px(hair.max(1.0))),
                            },
                            gpui::rgb(0x00A0FF).into(),
                        ));
                    } else {
                        job.lines.push((
                            Bounds {
                                origin: point(px(snap_x(guide.position)), px(snap_y(0.0))),
                                size: size(px(hair.max(1.0)), px(snap_y(canvas_h) - snap_y(0.0))),
                            },
                            gpui::rgb(0x00A0FF).into(),
                        ));
                    }
                }
            }
        }

        // Marching ants: the selection's actual boundary, traced from the
        // coverage mask and cached until the selection changes.
        if has_selection && self.view.extras {
            let outline = self.selection_outline(selection_generation);
            for run in outline.iter() {
                let pts: Vec<Point<Pixels>> = run.iter().map(|&(x, y)| to_screen(x, y)).collect();
                push_ants(&mut job.ants, &pts, ant_phase);
            }
        }

        // Active tool overlays.
        for overlay in overlays {
            match overlay {
                Overlay::Rect(r) => {
                    job.outlines.push((
                        Bounds {
                            origin: to_screen(r.left as f32, r.top as f32),
                            size: size(px(r.width() as f32 * zoom), px(r.height() as f32 * zoom)),
                        },
                        gpui::rgb(0x44AAFF).into(),
                    ));
                }
                Overlay::Highlight(r) => {
                    job.highlights.push(Bounds {
                        origin: to_screen(r.left as f32, r.top as f32),
                        size: size(px(r.width() as f32 * zoom), px(r.height() as f32 * zoom)),
                    });
                }
                Overlay::AntsRect(r) => {
                    let (l, t) = (r.left as f32, r.top as f32);
                    let (rt, b) = (r.right as f32, r.bottom as f32);
                    // Closed: the last point repeats the first so the
                    // dashes carry round the final corner.
                    let pts: Vec<Point<Pixels>> = [(l, t), (rt, t), (rt, b), (l, b), (l, t)]
                        .iter()
                        .map(|&(x, y)| to_screen(x, y))
                        .collect();
                    push_ants(&mut job.ants, &pts, ant_phase);
                }
                Overlay::AntsPolygon(points) => {
                    let pts: Vec<Point<Pixels>> =
                        points.iter().map(|&(x, y)| to_screen(x, y)).collect();
                    push_ants(&mut job.ants, &pts, ant_phase);
                }
                Overlay::Line { x1, y1, x2, y2 } => {
                    job.polylines.push((
                        vec![to_screen(x1, y1), to_screen(x2, y2)],
                        gpui::rgb(0xFFFFFF).into(),
                    ));
                }
                Overlay::GuideLine { x1, y1, x2, y2 } => {
                    job.guidelines.push([to_screen(x1, y1), to_screen(x2, y2)]);
                }
                Overlay::Caret {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                } => {
                    let [r, g, b, _] = color.to_u8();
                    job.carets.push((
                        vec![to_screen(x1, y1), to_screen(x2, y2)],
                        gpui::rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32).into(),
                    ));
                }
                Overlay::Circle { cx: ccx, cy, r } => {
                    let d = r * 2.0 * zoom;
                    job.circles.push(Bounds {
                        origin: to_screen(ccx - r, cy - r),
                        size: size(px(d), px(d)),
                    });
                }
                Overlay::Stroke { dabs } => {
                    job.strokes.push(
                        dabs.iter()
                            .map(|&(x, y, r)| (to_screen(x, y), px(r * zoom)))
                            .collect(),
                    );
                }
                Overlay::NoteMarker {
                    x,
                    y,
                    color,
                    selected,
                } => {
                    // Sized in screen pixels rather than document ones, so
                    // a note stays the same readable dot at 5% and 1600%.
                    let r = schist_tools_doc::NOTE_MARKER_R;
                    let centre = to_screen(x, y);
                    let [cr, cg, cb, _] = color.to_u8();
                    job.markers.push(Marker {
                        bounds: Bounds {
                            origin: point(centre.x - px(r), centre.y - px(r)),
                            size: size(px(r * 2.0), px(r * 2.0)),
                        },
                        fill: gpui::rgb(((cr as u32) << 16) | ((cg as u32) << 8) | cb as u32)
                            .into(),
                        selected,
                    });
                }
            }
        }
        self.paint_filter_canvas(&mut job, &to_screen);
        job
    }

    /// The pointer shape for the active tool, so the canvas says what a
    /// click will do before it happens.
    pub(super) fn canvas_cursor(&self) -> gpui::CursorStyle {
        use gpui::CursorStyle;
        if self.design_mode() {
            use crate::design::DesignTool;
            if self.design.pan.is_some() {
                return CursorStyle::ClosedHand;
            }
            if self.space_held || self.design.tool == DesignTool::Hand {
                return CursorStyle::OpenHand;
            }
            return match self.design.tool {
                DesignTool::Select | DesignTool::DirectSelect => CursorStyle::Arrow,
                DesignTool::TextFrame => CursorStyle::IBeam,
                _ => CursorStyle::Crosshair,
            };
        }
        // Space-to-pan overrides whatever tool is active, and a pan in
        // progress grabs.
        if self.space_held || self.pan_last.is_some() {
            return if self.pan_last.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            };
        }
        match self.editor.active_tool {
            "hand" => CursorStyle::OpenHand,
            "zoom" => CursorStyle::Crosshair,
            "type" => CursorStyle::IBeam,
            // Everything that targets a point rather than a region: a
            // crosshair is what Photoshop shows for these.
            "eyedropper" | "crop" | "marquee.rect" | "marquee.ellipse" | "lasso.free"
            | "lasso.polygonal" | "lasso.magnetic" | "wand" | "quick_select" | "object_select"
            | "gradient" | "shape.rect" | "shape.ellipse" | "shape.line" | "shape.polygon"
            | "pen" | "pen.freeform" | "pen.curvature" => CursorStyle::Crosshair,
            _ => CursorStyle::Arrow,
        }
    }

    /// A grid-only photo view has no canvas. Keep fields, modals and
    /// photo navigation usable in both routes through the editor.
    pub(crate) fn editor_field_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // An open dropdown is the innermost thing there is: its
        // keys go to it before a modal's fields or a tool.
        if self.dropdown_key(ev, cx)
            || self.layer_rename_key(ev, cx)
            || self.note_edit_key(ev, cx)
            || self.ai_model_menu_key(ev, cx)
            || self.ai_input_key(ev, cx)
        {
            cx.stop_propagation();
            return true;
        }
        // A modal owns the keyboard while it is up. Without this
        // the key fell through to `tool_key` whenever no field
        // was focused, so opening a dialog on top of a text
        // session typed into the layer behind it.
        if self.filter_canvas_key(ev, cx) {
            cx.stop_propagation();
            return true;
        }
        if self.modal_key(ev, window, cx) {
            return true;
        }
        if self.photo_key(ev, cx)
            || self.type_field_key(ev, cx)
            || self.field_key(
                &ev.keystroke.key,
                ev.keystroke.key_char.as_deref(),
                ev.keystroke.modifiers,
                cx,
            )
        {
            cx.notify();
            cx.stop_propagation();
            return true;
        }
        false
    }

    pub fn render_canvas(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let capture = entity.clone();
        div()
            .id("canvas")
            .flex_grow()
            .size_full()
            .overflow_hidden()
            .bg(gpui::rgb(self.canvas_surround()))
            // The pointer never changed shape anywhere in the app: the
            // canvas showed an arrow whether the active tool was the
            // hand, the zoom, the eyedropper, a brush or the crop.
            .cursor(self.canvas_cursor())
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, ev, w, cx| ws.on_mouse_down(ev, w, cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|ws, ev, w, cx| ws.on_mouse_down(ev, w, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, ev: &MouseDownEvent, _w, cx| {
                    ws.open_context_menu(ContextTarget::Canvas, ev.position, cx);
                }),
            )
            .on_mouse_move(cx.listener(|ws, ev, w, cx| ws.on_mouse_move(ev, w, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ws, ev, w, cx| ws.on_mouse_up(ev, w, cx)),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|ws, ev, w, cx| ws.on_mouse_up(ev, w, cx)),
            )
            .on_scroll_wheel(cx.listener(|ws, ev, w, cx| ws.on_scroll(ev, w, cx)))
            .on_pinch(cx.listener(|ws, ev, w, cx| ws.on_pinch(ev, w, cx)))
            .on_key_down(cx.listener(|ws, ev: &gpui::KeyDownEvent, window, cx| {
                if ws.editor_field_key(ev, window, cx) {
                    return;
                }
                // Design Mode claims its own keys -- tool shortcuts and
                // typing into a frame -- before the raster tools, which
                // have no meaning here and would eat the keystrokes.
                if ws.design_mode() {
                    if ws.design_key_down(ev, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                if ws.tool_key(ev) {
                    ws.after_change(cx);
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key == "space" && !ev.is_held {
                    ws.space_held = true;
                    cx.notify();
                }
            }))
            .on_key_up(cx.listener(|ws, ev: &gpui::KeyUpEvent, _w, cx| {
                if ev.keystroke.key == "space" {
                    ws.space_held = false;
                    if ws.pan_last.take().is_some() {
                        ws.end_view_gesture(cx);
                    }
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale = window.scale_factor();
                        entity.update(cx, |ws, cx| {
                            ws.prepare_canvas_paint(bounds, scale, window, cx)
                        })
                    },
                    move |_bounds, job: PaintJob, window, cx| {
                        // Design Mode has no filtered canvas to capture,
                        // and asking for one would rasterise a page.
                        if job.design.is_none() {
                            capture.update(cx, |ws, cx| ws.capture_filter_canvas(window, cx));
                        }
                        if let Some(frame) = &job.design {
                            crate::design::paint_pasteboard(frame, window);
                            return;
                        }
                        if let Some((bounds, color)) = job.backdrop {
                            window.paint_quad(gpui::fill(bounds, color));
                        }
                        for (bounds, img) in job.tiles {
                            let _ =
                                window.paint_image(bounds, gpui::Corners::default(), img, 0, false);
                        }
                        // Release the atlas slots of images this frame
                        // replaced, so repainting doesn't grow the atlas.
                        for old in job.retired {
                            let _ = window.drop_image(old);
                        }
                        // Grid lines and guides sit above the artwork but
                        // below selection ants and tool overlays.
                        for (bounds, color) in job.lines {
                            window.paint_quad(gpui::fill(bounds, color));
                        }
                        for bounds in job.highlights {
                            window.paint_quad(gpui::fill(bounds, gpui::rgba(0x3399FF66)));
                        }
                        // Strokes waiting to be removed, in Photoshop's
                        // translucent pink. One non-zero path per stroke,
                        // so where its discs and joins overlap the tint
                        // does not double up.
                        for dabs in job.strokes {
                            if let Ok(path) = stroke_path(&dabs).build() {
                                window.paint_path(path, gpui::rgba(0xFF3D8A70));
                            }
                        }
                        for (bounds, color) in job.outlines {
                            window.paint_quad(gpui::outline(
                                bounds,
                                color,
                                gpui::BorderStyle::Solid,
                            ));
                        }
                        for (segments, color) in [
                            (job.ants.light, gpui::rgb(0xFFFFFF)),
                            (job.ants.dark, gpui::rgb(0x000000)),
                        ] {
                            if segments.is_empty() {
                                continue;
                            }
                            // One path per colour: a traced selection can be
                            // thousands of dashes.
                            let mut pb = PathBuilder::stroke(px(1.0));
                            for [a, b] in segments {
                                pb.move_to(a);
                                pb.line_to(b);
                            }
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, color);
                            }
                        }
                        for (pts, color) in job.polylines {
                            if pts.len() < 2 {
                                continue;
                            }
                            let mut pb = PathBuilder::stroke(px(1.0));
                            pb.move_to(pts[0]);
                            for p in &pts[1..] {
                                pb.line_to(*p);
                            }
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, color);
                            }
                        }
                        for [a, b] in job.guidelines {
                            for (width, color) in [(3.0, 0x202020), (1.0, 0x44AAFF)] {
                                let mut pb = PathBuilder::stroke(px(width));
                                pb.move_to(a);
                                pb.line_to(b);
                                if let Ok(path) = pb.build() {
                                    window.paint_path(path, gpui::rgb(color));
                                }
                            }
                        }
                        for (pts, color) in job.carets {
                            let mut pb = PathBuilder::stroke(px(1.0));
                            pb.move_to(pts[0]);
                            for p in &pts[1..] {
                                pb.line_to(*p);
                            }
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, color);
                            }
                        }
                        for bounds in job.circles {
                            let r = bounds.size.width / 2.0;
                            window.paint_quad(gpui::quad(
                                bounds,
                                r,
                                gpui::transparent_black(),
                                px(1.0),
                                gpui::rgb(0xEEEEEE),
                                gpui::BorderStyle::Solid,
                            ));
                        }
                        // Notes last, so a pin is never buried under the
                        // ants or a tool's handles.
                        for marker in job.markers {
                            let r = marker.bounds.size.width / 2.0;
                            // Filled and outlined: the fill is the note's
                            // colour, which the user chose and may well
                            // have matched to the artwork, so a dark rim
                            // is what keeps it visible against it. The
                            // selected note wears a white one instead.
                            window.paint_quad(gpui::quad(
                                marker.bounds,
                                r,
                                marker.fill,
                                px(if marker.selected { 2.0 } else { 1.0 }),
                                if marker.selected {
                                    gpui::rgb(0xFFFFFF)
                                } else {
                                    gpui::rgb(0x202020)
                                },
                                gpui::BorderStyle::Solid,
                            ));
                        }
                    },
                )
                .size_full(),
            )
    }
}

/// A painted stroke as one filled outline: a disc at every sample and a
/// tapered quad joining each pair. Filled non-zero with every piece
/// wound the same way, so overlaps add to one coverage instead of
/// cancelling out as they would even-odd.
fn stroke_path(dabs: &[(Point<Pixels>, Pixels)]) -> PathBuilder {
    let mut pb =
        PathBuilder::fill().with_style(gpui::PathStyle::Fill(gpui::FillOptions::non_zero()));
    let mut polygon = |mut pts: Vec<(f32, f32)>| {
        let area: f32 = pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
            .sum();
        if area.abs() < 1e-3 {
            return;
        }
        if area < 0.0 {
            pts.reverse();
        }
        pb.move_to(point(px(pts[0].0), px(pts[0].1)));
        for &(x, y) in &pts[1..] {
            pb.line_to(point(px(x), px(y)));
        }
        pb.close();
    };
    for &(c, r) in dabs {
        let (cx, cy, r) = (f32::from(c.x), f32::from(c.y), f32::from(r).max(0.5));
        let n = (r * 0.5).clamp(12.0, 64.0) as usize;
        polygon(
            (0..n)
                .map(|i| {
                    let a = i as f32 / n as f32 * std::f32::consts::TAU;
                    (cx + r * a.cos(), cy + r * a.sin())
                })
                .collect(),
        );
    }
    for pair in dabs.windows(2) {
        let ((a, ra), (b, rb)) = (pair[0], pair[1]);
        let (ax, ay, bx, by) = (
            f32::from(a.x),
            f32::from(a.y),
            f32::from(b.x),
            f32::from(b.y),
        );
        let len = (bx - ax).hypot(by - ay);
        if len < 1e-3 {
            continue;
        }
        let (nx, ny) = (-(by - ay) / len, (bx - ax) / len);
        let (ra, rb) = (f32::from(ra), f32::from(rb));
        polygon(vec![
            (ax + nx * ra, ay + ny * ra),
            (bx + nx * rb, by + ny * rb),
            (bx - nx * rb, by - ny * rb),
            (ax - nx * ra, ay - ny * ra),
        ]);
    }
    pb
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Movie frames are transient. Release their atlas slots in either
        // room, including the final frame after closing the video viewer.
        #[cfg(not(target_arch = "wasm32"))]
        for image in self.library.video_retired.lock().unwrap().drain(..) {
            let _ = window.drop_image(image);
        }
        // Every colour below comes from the palette, so the theme must be
        // selected before any child renders.
        let light = matches!(
            window.appearance(),
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        );
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        let light = match self.view.theme {
            Theme::System => light,
            Theme::Dark => false,
            Theme::Light => true,
        };
        crate::ui::set_light(light);
        let chrome = self.screen_mode == ScreenMode::Standard;
        self.backdrop.sync(
            window,
            chrome && !self.slideshow_on_screen(),
            self.view.window_opacity(),
        );
        // Whichever dropdown renders open this frame registers itself.
        crate::ui::reset_open_dropdown();
        if !self.focused_once {
            // The focus handle only exists in the dispatch tree once we've
            // rendered, so this can't happen at construction time.
            self.focused_once = true;
            window.focus(&self.focus);
        }
        #[cfg(not(sandboxed))]
        if let Some((id, enabled)) = self.pending_plugin_toggle.take() {
            self.set_plugin_enabled(id, enabled, cx);
        }
        if self.modal.is_some() {
            self.dismiss_spotlight(window, cx);
        }
        // Auto-sized frames follow whatever the last action did to their
        // text before anything is drawn or hit.
        if self.design_mode() {
            self.design.settle();
        }
        // Three mutually exclusive input states. A single "is something
        // capturing keys" flag was not enough: the document commands were
        // bound against plain "Workspace", which matches in every state, so
        // only the unmodified single-letter bindings were ever suppressed.
        let key_context = if self.spotlight.open {
            "Workspace spotlight text_entry"
        } else if self.modal.is_some() {
            "Workspace modal"
        } else if self.design_mode()
            && (self.focused_field.is_some() || self.design.typing.is_some())
        {
            "Workspace design text_entry"
        } else if self.design_mode() {
            "Workspace design"
        } else if self.tool_captures_keys()
            || self.focused_field.is_some()
            || self.dropdown_open()
            || self.layer_rename.is_some()
            || self.note_edit.is_some()
            || self.ai.input.active
            || self.ai.model_menu
            || self.gallery_typing()
        {
            "Workspace text_entry"
        } else if self.gallery_open() && !self.cloud.show {
            // GPUI bindings run before raw keys: keep the local gallery's
            // ratings and flags out of the editor's tool/opacity bindings.
            "Workspace gallery"
        } else {
            "Workspace editable"
        };
        // A caret somewhere needs the blink timer running; it retires
        // itself once every field lets go of the keyboard.
        #[cfg(not(target_arch = "wasm32"))]
        if self.caret_somewhere() {
            self.ensure_caret_blinker(cx);
        }
        // What system UI covers: the status bar, home indicator and
        // keyboard on iOS, nothing anywhere else. The window runs edge to
        // edge under them and the root pads by this much instead.
        let insets = window.safe_area_insets();
        self.visible_height = f32::from(window.viewport_size().height - insets.top - insets.bottom);
        // On macOS the menus live in the system bar, not in the window.
        crate::native_menu::sync(self, cx);
        // On macOS the menus live in the system bar, and iPadOS has a
        // system bar of its own; the phone has neither.
        // A slideshow that took the window fullscreen gives it back.
        #[cfg(not(target_arch = "wasm32"))]
        if std::mem::take(&mut self.library.fullscreen_restore) && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        let in_window_menus = chrome
            && !cfg!(target_os = "macos")
            && !crate::ui::ipad()
            && !self.slideshow_on_screen();
        let modal = crate::dialogs::render(self, cx);
        // The software keyboard's way in, while a field has the caret.
        #[cfg(any(target_os = "ios", target_os = "android"))]
        let text_input_bridge = self.text_input_bridge(window, cx);
        let spotlight = self.render_spotlight(window, cx);
        let context_menu = panels::context_menu(self, window.viewport_size(), cx);
        let tool_flyout = panels::tool_flyout(self, cx);
        // Two bodies share the shell (menu bar, action handlers, modal
        // overlay): the gallery when it is open, otherwise the editor.
        let gallery = self.gallery_open();
        let editor_chrome = !gallery && chrome;
        let photo = self.photo_workspace();
        self.cloud.strip_wanted.clear();
        // Browser-only mode has no canvas paint job to release retired images.
        if photo && !gallery {
            for image in std::mem::take(&mut self.retired_images) {
                let _ = window.drop_image(image);
            }
        }
        let body: gpui::AnyElement = if gallery {
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.render_gallery(window, cx).into_any_element()
            }
            #[cfg(target_arch = "wasm32")]
            {
                self.gallery_compact = crate::ui::compact(window);
                if self.browser_tethered.open {
                    super::library_tethered::render(self, cx)
                } else {
                    super::cloud_view::browser_gallery(self, cx)
                }
            }
        } else if photo && chrome {
            panels::photo::workspace(self, window, cx)
        } else {
            // The panel column sits beside the canvas, except on a
            // phone-width touch window, where there is no room for both:
            // there the options bar's toggle switches the whole body
            // between the canvas (with its toolbar) and the panels.
            let panels = chrome && self.side_panels_shown(window);
            let panels_page = panels && crate::ui::compact(window);
            if panels_page {
                div()
                    .flex()
                    .flex_row()
                    .flex_grow()
                    .min_h(px(0.0))
                    .child(panels::side_panels(self, cx).w_full().border_l_0())
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_row()
                    .flex_grow()
                    .min_h(px(0.0))
                    .children(chrome.then(|| panels::toolbar(self, cx)))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_grow()
                            .size_full()
                            .child(self.render_canvas(cx))
                            .children(
                                (chrome && self.view.rulers).then(|| panels::rulers(self, cx)),
                            ),
                    )
                    .children(panels.then(|| panels::side_panels(self, cx)))
                    .children(if chrome {
                        panels::ai_sidebar(self, cx)
                    } else {
                        None
                    })
                    .into_any_element()
            }
        };
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .pt(insets.top)
            .pb(insets.bottom)
            .pl(insets.left)
            .pr(insets.right)
            .bg(self.backdrop.base(crate::ui::palette().window_bg))
            .text_color(gpui::rgb(crate::ui::palette().text))
            .text_size(px(crate::ui::metrics().text))
            // While a tool is capturing typing the context loses "editable",
            // which is what single-letter shortcuts are bound against — so
            // letters reach the tool instead of switching tools.
            .key_context(key_context)
            // Files dragged in from the OS: anywhere in the window works.
            .on_drop(cx.listener(|ws, paths: &ExternalPaths, _w, cx| {
                ws.handle_dropped_paths(paths.paths().to_vec(), cx);
            }))
            .on_action(cx.listener(|ws, _: &ShowSearch, window, cx| {
                ws.show_spotlight(window, cx);
            }))
            .on_action(cx.listener(|ws, action: &RunCommand, _w, cx| {
                ws.run_command(&action.id.clone(), cx);
            }))
            .on_action(cx.listener(|ws, action: &RunDesignCommand, _w, cx| {
                ws.run_layout_command(action.command, cx);
            }))
            .on_action(cx.listener(|ws, action: &ActivateTool, _w, cx| {
                ws.activate_tool(&action.id.clone(), cx);
            }))
            .on_action(cx.listener(|ws, action: &RunAppItem, window, cx| {
                panels::run_app_item(ws, action.item, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &ToggleSidePanels, window, cx| {
                ws.toggle_side_panels(window, cx);
            }))
            .on_action(cx.listener(|ws, action: &OpenFilter, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                // The dialog holds the filter's id for the life of the
                // modal, so it needs the registry's 'static one.
                let id = ws
                    .registry
                    .filters()
                    .find(|f| f.id() == action.id)
                    .map(|f| f.id());
                if let Some(id) = id {
                    ws.open_filter_dialog(id, cx);
                }
            }))
            .on_action(cx.listener(|ws, action: &CycleToolGroup, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                // The group ids are 'static strings from the registry; find
                // the matching one rather than leaking a new allocation.
                let group = ws
                    .tool_groups
                    .iter()
                    .map(|(g, _)| *g)
                    .find(|g| *g == action.group);
                if let Some(group) = group {
                    ws.cycle_tool_group(group, cx);
                }
            }))
            .on_action(cx.listener(|ws, action: &SetToolOpacity, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                ws.editor.tool_opacity = action.percent as f32 / 100.0;
                ws.status = tf!("workspace.canvas.opacity_percent", n = action.percent).into();
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &NewFile, _w, cx| {
                if ws.design_mode() {
                    ws.request_design_transition(crate::design::lifecycle::Transition::New, cx);
                    return;
                }
                ws.open_new_file_picker(cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenFile, window, cx| {
                keymap::open_file_dialog(ws, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &SaveFile, window, cx| {
                ws.save_current(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &SaveFileAs, window, cx| {
                keymap::save_file_dialog(ws, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &ZoomIn, _w, cx| {
                ws.zoom_by(1.25, None);
                // Damp like wheel zoom: a burst of key presses stretches the
                // previous image and rebuilds once settled, instead of
                // rebuilding a window-sized atlas image per press.
                ws.view_gesture_event(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &ZoomOut, _w, cx| {
                ws.zoom_by(0.8, None);
                ws.view_gesture_event(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &ZoomFit, _w, cx| {
                ws.fit_to_view();
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &ZoomActual, _w, cx| {
                if ws.design_mode() {
                    ws.set_zoom(1.0);
                } else {
                    ws.zoom = 1.0;
                    ws.editor.zoom = 1.0;
                    ws.center();
                }
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &BrushSmaller, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                ws.editor.brush_size = (ws.editor.brush_size / 1.25).max(1.0);
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &BrushLarger, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                ws.editor.brush_size = (ws.editor.brush_size * 1.25).min(500.0);
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &SwapColors, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                std::mem::swap(&mut ws.editor.foreground, &mut ws.editor.background);
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &DefaultColors, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                ws.editor.foreground = schist_color::Rgba::BLACK;
                ws.editor.background = schist_color::Rgba::WHITE;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &CancelGesture, window, cx| {
                if ws.dismiss_spotlight(window, cx) {
                    return;
                }
                // Escape leaves the active gallery field or viewer first.
                if ws.gallery_escape(cx) {
                    return;
                }
                ws.cancel_gesture(cx);
            }))
            .on_action(cx.listener(|ws, _: &CommitGesture, _w, cx| {
                // Enter in the gallery opens the selected photo — the
                // binding takes the keystroke before any key listener
                // could, so the branch lives here.
                if ws.gallery_enter(cx) {
                    return;
                }
                ws.commit_gesture(cx);
            }))
            .on_action(cx.listener(|ws, _: &ShowImageSize, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                if let Some(doc) = ws.doc.as_ref() {
                    let modal = Modal::ImageSize {
                        width: doc.width,
                        height: doc.height,
                        resample: schist_tools_transform::Resample::Classic(ws.editor.resample),
                        link: true,
                    };
                    ws.open_modal(modal, cx);
                }
            }))
            .on_action(cx.listener(|ws, action: &AddAdjustment, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                match adjustment_from_id(&action.kind) {
                    Some(kind) => ws.add_adjustment(kind, cx),
                    None => log::warn!("unknown adjustment {}", action.kind),
                }
            }))
            .on_action(cx.listener(|ws, _: &ToggleRulers, _w, cx| ws.toggle_rulers(cx)))
            .on_action(cx.listener(|ws, action: &ViewOverlay, window, cx| {
                ws.run_view_overlay(&action.id.clone(), window, cx);
            }))
            .on_action(cx.listener(|ws, _: &ToggleGrid, _w, cx| ws.toggle_grid(cx)))
            .on_action(cx.listener(|ws, _: &ToggleGuides, _w, cx| ws.toggle_guides(cx)))
            .on_action(cx.listener(|ws, _: &ToggleNotes, _w, cx| ws.toggle_notes(cx)))
            .on_action(cx.listener(|ws, _: &ToggleExtras, _w, cx| ws.toggle_extras(cx)))
            .on_action(cx.listener(|ws, _: &ToggleSnap, _w, cx| ws.toggle_snap(cx)))
            .on_action(cx.listener(|ws, _: &ClearGuides, _w, cx| ws.clear_guides(cx)))
            .on_action(cx.listener(|ws, _: &CycleScreenMode, _w, cx| ws.cycle_screen_mode(cx)))
            .on_action(cx.listener(|ws, _: &TogglePanels, _w, cx| ws.cycle_screen_mode(cx)))
            .on_action(cx.listener(|ws, _: &ToggleAiPanel, _w, cx| ws.toggle_ai_panel(cx)))
            .on_action(cx.listener(|_ws, _: &ToggleGallery, _w, _cx| {
                #[cfg(not(target_arch = "wasm32"))]
                _ws.toggle_gallery(_cx);
            }))
            .on_action(cx.listener(|ws, _: &ShowLayerStyle, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                if let Some(id) = ws.doc.as_ref().and_then(|d| d.active_layer) {
                    ws.show_layer_style(id, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &ShowPreferences, _w, cx| {
                ws.snapshot_preferences();
                ws.open_modal(Modal::Preferences, cx);
            }))
            .on_action(cx.listener(|ws, _: &ShowCanvasSize, _w, cx| {
                if ws.design_mode() {
                    return;
                }
                if let Some(doc) = ws.doc.as_ref() {
                    let modal = Modal::CanvasSize {
                        width: doc.width,
                        height: doc.height,
                        anchor: (0.5, 0.5),
                    };
                    ws.open_modal(modal, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &CloseTab, _w, cx| {
                ws.request_close_tab(ws.active_tab(), cx);
            }))
            .on_action(cx.listener(|ws, _: &NextTab, _w, cx| ws.cycle_tab(1, cx)))
            .on_action(cx.listener(|ws, _: &PrevTab, _w, cx| ws.cycle_tab(-1, cx)))
            // With AppKit's title bar transparent, this row occupies the
            // native drag/traffic-light area and follows the app theme.
            // Other platforms retain their native window decorations.
            .children((chrome && cfg!(target_os = "macos")).then(|| panels::title_bar(self)))
            .children(in_window_menus.then(|| panels::menu_bar(self, window, cx)))
            .children(
                (editor_chrome
                    && (!photo
                        || (self.photo_view.tool_options
                            && self.photo_layout().display
                                != schist_app_settings::workspaces::PhotoDisplay::Browser)))
                    .then(|| panels::tool_options_bar(self, window, cx)),
            )
            .children((editor_chrome && !photo).then(|| panels::tab_bar(self, cx)))
            .child(body)
            .children(editor_chrome.then(|| panels::status_bar(self, cx)))
            .children(tool_flyout)
            .children(context_menu)
            // A dialog's overlay is absolute, so the root's inset padding
            // does not reach it; a box inset the same way keeps the
            // dialog clear of the status bar and, on a touch screen, above
            // the software keyboard rather than half under it.
            .children(modal.map(|modal| {
                div()
                    .absolute()
                    .top(insets.top)
                    .bottom(insets.bottom)
                    .left(insets.left)
                    .right(insets.right)
                    .child(modal)
            }))
            .children(spotlight);
        #[cfg(any(target_os = "ios", target_os = "android"))]
        let root = root.children(text_input_bridge);
        #[cfg(target_os = "ios")]
        let root = {
            use gpui::Styled as _;
            let mut root = root;
            // The symbols the chrome uses as text (the cloud on cloud
            // rows, the star on smart buckets, the ✕ on chips) are not
            // in the iOS system font, and CoreText's own cascade reaches
            // for the emoji font first, which draws them as emoji on a
            // device and as the missing-glyph box in the Simulator.
            // Naming the fonts that hold them as text puts them first.
            root.text_style()
                .get_or_insert_with(Default::default)
                .font_fallbacks = Some(gpui::FontFallbacks::from_fonts(vec![
                "Apple Symbols".into(),
                "Zapf Dingbats".into(),
            ]));
            root
        };
        root
    }
}
