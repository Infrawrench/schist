//! The People album on screen: the sidebar's rows, the viewer with its
//! face boxes and people panel, and the person rename dialog. Drawn on the gallery's palette, like
//! the rest of the room.

use super::gallery_chrome::{self as chrome, gallery_button, pal, sidebar_caption};
use super::library::{FaceView, GalleryContext, PersonFilter, AVATAR_PX};
use super::library_people::PEOPLE_MODELS;
use super::library_view::bucket_field;
use super::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{img, StatefulInteractiveElement as _};
use schist_gallery::FaceRect;
use schist_i18n::{t, tf};
use schist_ui::{Badge, Button, ButtonColors, ProgressBar, TextInput};
use std::path::Path;

/// The colour of a face box by its state: named, picked, guessed, or
/// merely found.
fn box_color(face: &FaceView, picked: bool) -> u32 {
    if picked {
        pal().select_border
    } else if face.person.is_some() {
        pal().green
    } else if face.suggestion.is_some() {
        0xE0A030
    } else {
        0xFFFFFF
    }
}

/// A round avatar, or a grey disc while the cut is on its way.
fn avatar(image: Option<Arc<RenderImage>>, size: f32) -> gpui::AnyElement {
    let frame = div()
        .w(px(size))
        .h(px(size))
        .flex_none()
        .rounded_full()
        .overflow_hidden()
        .bg(gpui::rgb(pal().cell_edge));
    match image {
        Some(image) => frame
            .child(img(image).w(px(size)).h(px(size)))
            .into_any_element(),
        None => frame.into_any_element(),
    }
}

/// One sidebar row's worth of a person: index, name, photo count, and
/// the face the avatar is cut from.
type PersonRow = (usize, String, usize, Option<(PathBuf, FaceRect)>);

/// The sidebar's PEOPLE section: a row per person, the unnamed faces,
/// and — until the models are here — the way to get them.
pub(super) fn people_rows(
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Vec<gpui::AnyElement> {
    let mut rows: Vec<gpui::AnyElement> =
        vec![sidebar_caption(t("library.sidebar.people")).into_any_element()];
    let detector = schist_neural::installed("face");
    let recogniser = schist_neural::installed("face-embed");
    // Their photos in the bucket or folder on show, not in the world:
    // the number beside a name answers "how many of these are hers".
    // Counted once per change, not per frame.
    let summary = ws.library.people_summary();
    let people: Vec<PersonRow> = ws
        .library
        .people
        .iter()
        .enumerate()
        .map(|(i, p)| {
            (
                i,
                super::library::Library::person_label(p),
                summary.photo_counts.get(i).copied().unwrap_or(0),
                p.faces.first().map(|f| (f.photo.clone(), f.rect)),
            )
        })
        .collect();
    let viewing = ws.library.person_filter;
    let any_people = !people.is_empty();
    let mut groups: [Vec<PersonRow>; 3] = Default::default();
    for row in people {
        let p = &ws.library.people[row.0];
        groups[if p.hidden {
            2
        } else if p.name.is_empty() {
            1
        } else {
            0
        }]
        .push(row);
    }
    for (group, members) in groups.into_iter().enumerate() {
        if group > 0 && !members.is_empty() {
            let expanded = ws.library.expanded_people[group - 1];
            rows.push(super::cloud_people::disclosure(
                group - 1,
                expanded,
                members.len(),
                false,
                cx,
            ));
            if !expanded {
                continue;
            }
        }
        for (index, name, count, face) in members {
            let image = face.and_then(|(path, rect)| ws.face_avatar(&path, &rect, cx));
            let selected = viewing == Some(PersonFilter::Person(index));
            rows.push(
                div()
                    .id(SharedString::from(format!("person-{index}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(px(26.0))
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(gpui::rgb(pal().sidebar_selected)))
                    .hover(|s| s.bg(gpui::rgb(pal().sidebar_selected)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ws, _e: &MouseDownEvent, _w, cx| {
                            let next =
                                if ws.library.person_filter == Some(PersonFilter::Person(index)) {
                                    None
                                } else {
                                    Some(PersonFilter::Person(index))
                                };
                            ws.show_person(next, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |ws, ev: &MouseDownEvent, _w, cx| {
                            ws.library.context = Some((ev.position, GalleryContext::Person(index)));
                            ws.cloud.context = None;
                            cx.notify();
                        }),
                    )
                    .child(avatar(image, 20.0))
                    .child(div().flex_grow().truncate().child(SharedString::from(name)))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(gpui::rgb(pal().text_dim))
                            .child(format!("{count}")),
                    )
                    .into_any_element(),
            );
        }
    }
    let unnamed = summary.unnamed_faces;
    if unnamed > 0 || viewing == Some(PersonFilter::Unnamed) {
        let selected = viewing == Some(PersonFilter::Unnamed);
        rows.push(
            div()
                .id("person-unnamed")
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .h(px(26.0))
                .text_size(px(12.0))
                .cursor_pointer()
                .when(selected, |d| d.bg(gpui::rgb(pal().sidebar_selected)))
                .hover(|s| s.bg(gpui::rgb(pal().sidebar_selected)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ws, _e: &MouseDownEvent, _w, cx| {
                        let next = if ws.library.person_filter == Some(PersonFilter::Unnamed) {
                            None
                        } else {
                            Some(PersonFilter::Unnamed)
                        };
                        ws.show_person(next, cx);
                    }),
                )
                .child(
                    Badge::new("?")
                        .outlined()
                        .colors(pal().text_dim, pal().text_dim),
                )
                .child(
                    div()
                        .flex_grow()
                        .truncate()
                        .child(t("library.sidebar.unnamed_faces")),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(gpui::rgb(pal().text_dim))
                        .child(format!("{unnamed}")),
                )
                .into_any_element(),
        );
    }
    let link = |label: &'static str, cx: &mut Context<Workspace>| {
        chrome::sidebar_link(label, |ws, _w, cx| ws.download_people_models(cx), cx)
            .into_any_element()
    };
    if people_models_downloading(ws) {
        rows.push(people_download_progress(ws).into_any_element());
    } else if !detector {
        rows.push(link(t("library.sidebar.retry_face_model"), cx));
    } else if !recogniser {
        rows.push(link(t("library.sidebar.retry_recognition_model"), cx));
    } else if !any_people && unnamed == 0 {
        let (looked, total) = ws.library.faces_progress();
        rows.push(
            div()
                .px_2()
                .py_1()
                .text_size(px(11.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(if looked < total {
                    tf!(
                        "library.sidebar.looking_for_faces",
                        looked = looked,
                        total = total
                    )
                } else {
                    t("library.sidebar.faces_appear").to_string()
                })
                .into_any_element(),
        );
    }
    rows
}

/// Whether either People model is on its way down.
pub(super) fn people_models_downloading(ws: &Workspace) -> bool {
    ws.model_downloads
        .iter()
        .any(|d| PEOPLE_MODELS.contains(&d.id))
}

/// The People models' download as a bar in the sidebar, the search
/// bar's twin: the two files counted as one, an installed one wholly
/// got, so the bar runs once from nothing to done.
fn people_download_progress(ws: &Workspace) -> impl IntoElement {
    let mut got = 0u64;
    let mut total = 0u64;
    for id in PEOPLE_MODELS {
        let Some(spec) = schist_neural::spec(id) else {
            continue;
        };
        total += spec.bytes as u64;
        got += if schist_neural::installed(id) {
            spec.bytes as u64
        } else {
            ws.model_downloads
                .iter()
                .find(|d| d.id == id)
                .map(|d| d.got.load(std::sync::atomic::Ordering::Relaxed))
                .unwrap_or(0)
        };
    }
    let mb = |bytes: u64| bytes as f64 / (1 << 20) as f64;
    let ratio = if total == 0 {
        0.0
    } else {
        (got as f64 / total as f64).clamp(0.0, 1.0) as f32
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .px_2()
        .py_1()
        .child(
            div()
                .text_size(px(10.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(SharedString::from(tf!(
                    "library.sidebar.downloading_face_models",
                    got = format!("{:.0}", mb(got)),
                    total = format!("{:.0}", mb(total))
                ))),
        )
        .child(ProgressBar::new(ratio).colors(chrome::track_colors()))
}

/// The viewer: one photo, big, its faces boxed, and the people panel
/// beside it. Replaces the grid while a photo is on show.
pub(super) fn viewer(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    let Some(v) = &ws.library.viewer else {
        return div().into_any_element();
    };
    let path = v.path.clone();
    let loading = v.loading;
    let image = v
        .image
        .as_ref()
        .map(|i| (i.width, i.height, i.render.clone()));
    let area = v.area;
    let drawing = v.drawing;
    let pick = v.pick;
    let faces = ws.library.faces_in(&path);
    let names: Vec<String> = ws
        .library
        .people
        .iter()
        .map(super::library::Library::person_label)
        .collect();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let position = v
        .position
        .map(|(at, of)| tf!("common.n_of_m", n = at + 1, m = of))
        .unwrap_or_default();
    let edit_path = path.clone();
    let version_path = path.clone();
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .h(px(36.0))
        .flex_none()
        .px_2()
        .bg(gpui::rgb(pal().chrome_bg))
        .border_b_1()
        .border_color(gpui::rgb(pal().chrome_edge))
        .child(gallery_button(
            t("library.viewer.back"),
            false,
            |ws, _w, cx| ws.close_viewer(cx),
            cx,
        ))
        .child(gallery_button(
            "\u{25c0}",
            false,
            |ws, _w, cx| ws.viewer_step(-1, cx),
            cx,
        ))
        .child(gallery_button(
            "\u{25b6}",
            false,
            |ws, _w, cx| ws.viewer_step(1, cx),
            cx,
        ))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(gpui::rgb(pal().text))
                .truncate()
                .child(file_name),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(position),
        )
        .child(div().flex_grow())
        .child(gallery_button(
            t("versions.open"),
            false,
            move |ws, _w, cx| ws.open_version_history(version_path.clone(), cx),
            cx,
        ))
        .child(gallery_button(
            t("common.edit"),
            true,
            move |ws, _w, cx| ws.open_from_gallery(edit_path.clone(), cx),
            cx,
        ));
    // The picture fits its room, which was measured last paint; the
    // first frame has no room yet and shows nothing for one frame.
    let picture_entity = cx.entity();
    let mut picture = div()
        .flex_grow()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .bg(gpui::rgb(if crate::ui::is_light() {
            0xDADAD4
        } else {
            0x161616
        }))
        .child(
            canvas(
                move |bounds, _window, cx| {
                    picture_entity.update(cx, |ws, _| {
                        if let Some(viewer) = &mut ws.library.viewer {
                            viewer.area = bounds;
                        }
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
    match image {
        Some((width, height, render)) => {
            let (aw, ah) = (f32::from(area.size.width), f32::from(area.size.height));
            if aw > 0.0 && ah > 0.0 {
                let scale = ((aw - 16.0) / width as f32).min((ah - 16.0) / height as f32);
                let scale = scale.clamp(0.01, 1.0);
                let (fw, fh) = (width as f32 * scale, height as f32 * scale);
                let overlay = ws.gallery_overlay(&render, fw.max(fh));
                picture = picture.child(picture_element(
                    fw, fh, render, overlay, &faces, &names, pick, drawing, cx,
                ));
            }
        }
        None => {
            picture = picture.child(
                div()
                    .text_size(px(12.0))
                    .text_color(gpui::rgb(pal().text_dim))
                    .child(if loading {
                        t("common.loading")
                    } else {
                        t("library.viewer.could_not_decode")
                    }),
            );
        }
    }
    let panel = people_panel(ws, &path, &faces, pick, cx);
    div()
        .flex()
        .flex_col()
        .flex_grow()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(header)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_grow()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .child(picture)
                .child(panel),
        )
        .into_any_element()
}

/// The photo itself, sized to fit, with a box per face and the box
/// being drawn. Presses on it pick faces or start boxes.
#[allow(clippy::too_many_arguments)]
fn picture_element(
    fw: f32,
    fh: f32,
    render: Arc<RenderImage>,
    overlay: Option<Arc<RenderImage>>,
    faces: &[FaceView],
    names: &[String],
    pick: Option<FaceRect>,
    drawing: Option<((f32, f32), (f32, f32))>,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let bounds_entity = cx.entity();
    let mut el = div()
        .w(px(fw))
        .h(px(fh))
        .relative()
        .flex_none()
        .cursor(gpui::CursorStyle::Crosshair)
        .child(img(render).w(px(fw)).h(px(fh)))
        // Clipping and focus peaking, stretched over the photo exactly.
        .children(overlay.map(|layer| img(layer).absolute().top_0().left_0().w(px(fw)).h(px(fh))))
        .child(
            canvas(
                move |bounds, _window, cx| {
                    bounds_entity.update(cx, |ws, _| {
                        if let Some(viewer) = &mut ws.library.viewer {
                            viewer.image_bounds = bounds;
                        }
                    });
                },
                |_, _, _, _| {},
            )
            // Pinned: an absolute element with no offsets sits at its
            // static position — after the picture, in flow — and this
            // one recorded its bounds a whole picture too low.
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|ws, ev: &MouseDownEvent, _w, cx| {
                ws.viewer_mouse_down(ev.position, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                ws.viewer_face_menu(ev.position, cx);
            }),
        )
        .on_mouse_move(cx.listener(|ws, ev: &gpui::MouseMoveEvent, _w, cx| {
            ws.viewer_mouse_move(
                ev.position,
                ev.pressed_button == Some(MouseButton::Left),
                cx,
            );
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|ws, _ev: &gpui::MouseUpEvent, _w, cx| ws.viewer_mouse_up(cx)),
        );
    for face in faces {
        let picked = pick.is_some_and(|p| p.same_face(&face.rect));
        let color = box_color(face, picked);
        let label = match (face.person, face.suggestion) {
            (Some(i), _) if face.auto => names
                .get(i)
                .map(|n| tf!("library.viewer.label_auto", name = n)),
            (Some(i), _) => names.get(i).cloned(),
            (None, Some((i, _))) => names
                .get(i)
                .map(|n| tf!("library.viewer.label_guess", name = n)),
            (None, None) => None,
        };
        let (x, y, w, h) = (
            face.rect.x * fw,
            face.rect.y * fh,
            face.rect.w * fw,
            face.rect.h * fh,
        );
        let mut boxed = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .border_2()
            .border_color(gpui::rgb(color))
            .rounded_sm();
        if let Some(label) = label {
            boxed = boxed.child(
                div()
                    .absolute()
                    .top(px(h))
                    .left(px(-2.0))
                    .px_1()
                    .rounded_b_sm()
                    .bg(gpui::rgb(color))
                    .text_size(px(10.0))
                    .text_color(gpui::rgb(if color == 0xFFFFFF {
                        0x000000
                    } else {
                        0xFFFFFF
                    }))
                    .whitespace_nowrap()
                    .child(SharedString::from(label)),
            );
        }
        el = el.child(boxed);
    }
    // A hand-drawn face that is not yet a tag shows as the picked box.
    if let Some(rect) = pick.filter(|p| !faces.iter().any(|f| f.rect.same_face(p))) {
        el = el.child(
            div()
                .absolute()
                .left(px(rect.x * fw))
                .top(px(rect.y * fh))
                .w(px(rect.w * fw))
                .h(px(rect.h * fh))
                .border_2()
                .border_color(gpui::rgb(pal().select_border))
                .rounded_sm(),
        );
    }
    if let Some(((x0, y0), (x1, y1))) = drawing {
        let (l, t) = (x0.min(x1) * fw, y0.min(y1) * fh);
        let (w, h) = ((x1 - x0).abs() * fw, (y1 - y0).abs() * fh);
        el = el.child(
            div()
                .absolute()
                .left(px(l))
                .top(px(t))
                .w(px(w))
                .h(px(h))
                .border_1()
                .border_dashed()
                .border_color(gpui::rgb(0xFFFFFF)),
        );
    }
    el.into_any_element()
}

/// The panel beside the picture: every face in it, with its name, the
/// recogniser's guess, or a field to type into.
fn people_panel(
    ws: &mut Workspace,
    path: &Path,
    faces: &[FaceView],
    pick: Option<FaceRect>,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let detector = schist_neural::installed("face");
    let looked = ws.library.detected_faces(path).is_some();
    let mut col = div()
        .id("people-panel")
        .w(px(240.0))
        .flex_none()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .bg(gpui::rgb(pal().chrome_bg))
        .border_l_1()
        .border_color(gpui::rgb(pal().chrome_edge))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(t("library.viewer.people_heading")),
        );
    if people_models_downloading(ws) {
        col = col.child(people_download_progress(ws));
    } else if !detector {
        col = col
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(gpui::rgb(pal().text))
                    .child(t("library.viewer.faces_intro")),
            )
            .child(gallery_button(
                t("library.sidebar.retry_face_model"),
                true,
                |ws, _w, cx| ws.download_people_models(cx),
                cx,
            ));
    } else if !looked {
        col = col.child(
            div()
                .text_size(px(12.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(t("library.viewer.looking_for_faces")),
        );
    } else if faces.is_empty() && pick.is_none() {
        col = col.child(
            div()
                .text_size(px(12.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(t("library.viewer.no_faces")),
        );
    }
    for (index, face) in faces.iter().enumerate() {
        let picked = pick.is_some_and(|p| p.same_face(&face.rect));
        col = col.child(face_row(ws, index, face, picked, cx));
    }
    // A box just drawn, not yet a face anyone knows.
    if let Some(rect) = pick.filter(|p| !faces.iter().any(|f| f.rect.same_face(p))) {
        let fresh = FaceView {
            rect,
            person: None,
            auto: false,
            suggestion: None,
            detected: false,
        };
        col = col.child(face_row(ws, faces.len(), &fresh, true, cx));
    }
    col = col.child(
        div()
            .pt_2()
            .text_size(px(11.0))
            .text_color(gpui::rgb(pal().text_dim))
            .child(t("library.viewer.help")),
    );
    col.into_any_element()
}

/// A small text button on the gallery palette. It swallows its press,
/// so one inside a face row does not also pick the face; it fires on
/// release. Its label is its id, so a row must not hold two alike.
fn small_button(
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let label = label.into();
    Button::new(label.clone(), label)
        .colors(ButtonColors {
            bg: Some(if primary {
                pal().green
            } else {
                pal().button_bg
            }),
            hover: if primary {
                pal().green_hover
            } else {
                pal().button_hover
            },
            text: if primary { 0xFFFFFF } else { pal().text },
            border: None,
        })
        .h(px(20.0))
        .px_2()
        .text_size(px(11.0))
        .consume_press()
        .on_click(cx.listener(move |ws, _e, _w, cx| on_click(ws, cx)))
}

/// One face in the panel: its crop, and its name, guess, or field.
/// `index` is its place in the panel, which scopes its buttons' ids:
/// every row has a Save and a Cancel.
fn face_row(
    ws: &mut Workspace,
    index: usize,
    face: &FaceView,
    picked: bool,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let crop = ws.viewer_crop(&face.rect);
    let rect = face.rect;
    let named = face
        .person
        .and_then(|i| ws.library.people.get(i))
        .map(super::library::Library::person_label);
    let guess = face
        .suggestion
        .and_then(|(i, _)| ws.library.people.get(i).map(|p| (i, p.name.clone())));
    let mut row = div()
        .id(("face-row", index))
        .flex()
        .flex_col()
        .gap_1()
        .p_1()
        .rounded_md()
        .bg(gpui::rgb(if picked {
            pal().sidebar_selected
        } else {
            pal().button_bg
        }));
    let pick_rect = rect;
    let mut top = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, _e: &MouseDownEvent, _w, cx| {
                ws.viewer_pick(pick_rect);
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |ws, _: &MouseDownEvent, _, cx| {
                ws.viewer_pick(rect);
                cx.notify();
            }),
        )
        .child(avatar(crop, AVATAR_PX as f32 * 0.75));
    if picked {
        top = top.child(name_field(ws, cx));
        row = row.child(top);
        if let Some(path) = ws.library.viewer.as_ref().map(|v| v.path.clone()) {
            row = row.child(face_actions(ws, path, rect, cx));
        }
        // Completions: the names that begin with what is typed, so a
        // known person is one click, not a whole name.
        let typed = ws.field_buffer.clone();
        let completions: Vec<(usize, String)> = ws
            .library
            .names_starting(&typed)
            .into_iter()
            .filter(|(_, n)| !n.eq_ignore_ascii_case(typed.trim()))
            .take(5)
            .collect();
        for (index, name) in completions {
            row = row.child(
                Button::new(("completion", index), name)
                    .colors(ButtonColors {
                        bg: None,
                        hover: pal().button_hover,
                        text: pal().header,
                        border: None,
                    })
                    .h(px(20.0))
                    .pl(px(56.0))
                    .pr_0()
                    .justify_start()
                    .rounded_none()
                    .consume_press()
                    .on_click(cx.listener(move |ws, _e, _w, cx| {
                        ws.viewer_name_as(rect, index, cx);
                    })),
            );
        }
        let mut actions = div()
            .flex()
            .flex_row()
            .gap_1()
            .pl(px(56.0))
            .child(small_button(
                t("common.save"),
                true,
                |ws, cx| ws.viewer_commit_name(cx),
                cx,
            ));
        if named.is_some() {
            actions = actions.child(small_button(
                if face.auto {
                    t("library.viewer.not_them")
                } else {
                    t("library.viewer.remove_name")
                },
                false,
                move |ws, cx| ws.viewer_untag(rect, cx),
                cx,
            ));
        } else if face.detected {
            actions = actions.child(small_button(
                t("library.viewer.not_a_face"),
                false,
                move |ws, cx| ws.viewer_ignore(rect, cx),
                cx,
            ));
        }
        actions = actions.child(small_button(
            t("common.cancel"),
            false,
            |ws, cx| {
                ws.viewer_unpick();
                cx.notify();
            },
            cx,
        ));
        row = row.child(actions);
    } else {
        match (named, guess) {
            (Some(name), _) => {
                top = top.child(
                    div()
                        .flex_grow()
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(gpui::rgb(pal().text))
                        .child(SharedString::from(name)),
                );
                if face.auto {
                    // The recogniser's doing: say so, and offer the
                    // one-click "no" a guess deserves.
                    top = top
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(gpui::rgb(pal().text_dim))
                                .child(t("library.viewer.auto")),
                        )
                        .child(small_button(
                            t("library.viewer.not_them"),
                            false,
                            move |ws, cx| ws.viewer_untag(rect, cx),
                            cx,
                        ));
                }
            }
            (None, Some((index, name))) => {
                top = top.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_grow()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(gpui::rgb(pal().text))
                                .child(SharedString::from(tf!(
                                    "library.viewer.is_this",
                                    name = name
                                ))),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_1()
                                .child(small_button(
                                    t("common.yes"),
                                    true,
                                    move |ws, cx| ws.viewer_name_as(rect, index, cx),
                                    cx,
                                ))
                                .child(small_button(
                                    t("library.viewer.someone_else"),
                                    false,
                                    move |ws, cx| {
                                        ws.viewer_pick(rect);
                                        cx.notify();
                                    },
                                    cx,
                                )),
                        ),
                );
            }
            (None, None) => {
                top = top.child(
                    div()
                        .flex_grow()
                        .text_size(px(12.0))
                        .text_color(gpui::rgb(pal().text_dim))
                        .child(t("library.viewer.add_name")),
                );
            }
        }
        row = row.child(top);
    }
    row.into_any_element()
}

/// The name field in the people panel: the search box's caret and
/// palette, the dialog fields' buffer.
fn name_field(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let focused = ws.focused_field == Some("face-name");
    let current = ws
        .library
        .viewer
        .as_ref()
        .map(|v| v.name.clone())
        .unwrap_or_default();
    let typed = if focused {
        ws.field_buffer.clone()
    } else {
        current.clone()
    };
    let cursor = ws.field_cursor.min(typed.len());
    let caret_on = ws.caret_on();
    TextInput::new("face-name", typed)
        .on_change(cx.listener(crate::workspace::Workspace::field_changed))
        .cursor(cursor)
        .selection(ws.field_selection())
        .active(focused)
        .caret_on(caret_on)
        .placeholder(t("library.viewer.who_is_this"))
        .colors(chrome::text_input_colors())
        .flex_grow()
        .h(px(24.0))
        .px_2()
        .rounded_md()
        .on_focus(
            cx.listener(move |ws, press: &crate::ui::TextPress, _w, cx| {
                cx.stop_propagation();
                ws.press_field("face-name", current.clone(), press);
                cx.notify();
            }),
        )
        .on_select_to(cx.listener(|ws, offset: &usize, _w, cx| {
            ws.drag_field("face-name", *offset);
            cx.notify();
        }))
}

/// Name a new face or rename an existing person.
pub(crate) fn person_name_dialog(
    ws: &mut Workspace,
    target: PersonNameTarget,
    name: String,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let index = match target {
        PersonNameTarget::Rename(i) => Some(i),
        PersonNameTarget::Face { .. } => None,
    };
    let field = bucket_field("person-name", name, t("common.name").to_string(), ws, cx);
    let live = field.value().trim();
    let merges = ws
        .library
        .people
        .iter()
        .enumerate()
        .any(|(i, p)| Some(i) != index && p.name.eq_ignore_ascii_case(live));
    let message = if merges {
        tf!("library.people.merge_warning", name = live)
    } else {
        t("library.people.merge_note").to_owned()
    };
    let extra = match target {
        PersonNameTarget::Face { path, rect } => Some(face_actions(ws, path, rect, cx)),
        _ => None,
    };
    let body = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(crate::ui::field_row(t("common.name"), field))
        .children(extra)
        .children(index.map(|_| {
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(message)
        }));
    let actions = div()
        .flex()
        .flex_row()
        .gap_2()
        .child(crate::ui::button(
            t("common.cancel"),
            false,
            |ws, _w, cx| ws.close_modal(cx),
            cx,
        ))
        .child(crate::ui::button(
            t("common.save"),
            true,
            |ws, _w, cx| {
                ws.commit_focused_field();
                if let Some(Modal::PersonName { target, name }) = ws.modal.clone() {
                    match target {
                        PersonNameTarget::Rename(index) => {
                            ws.library.rename_person(index, &name);
                        }
                        PersonNameTarget::Face { path, rect } => {
                            if name.trim().is_empty() {
                                ws.focus_field("person-name", name);
                                return;
                            }
                            ws.library.tag_face(&path, rect, &name);
                        }
                    }
                }
                ws.close_modal(cx);
            },
            cx,
        ));
    let title = if index.is_some() {
        t("library.people.rename_title")
    } else {
        t("cloud.dialog.face_name_title")
    };
    crate::ui::modal_frame(title, 420.0, body, actions)
}

fn face_actions(
    ws: &mut Workspace,
    path: std::path::PathBuf,
    rect: FaceRect,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let person = ws
        .library
        .person_of(&path, &rect)
        .and_then(|i| ws.library.people.get(i));
    let hidden = person.is_some_and(|p| p.hidden);
    let mut buttons = div().flex().flex_col().gap_1();
    for action in [0, 1] {
        if action == 0 && person.is_some_and(|p| !p.name.is_empty()) {
            continue;
        }
        let label = if action == 0 {
            if person.is_some() {
                t("cloud.people.restore")
            } else {
                t("cloud.people.skip")
            }
        } else if hidden {
            t("cloud.people.show")
        } else {
            t("cloud.people.hide")
        };
        let path = path.clone();
        buttons = buttons.child(small_button(
            label,
            false,
            move |ws, cx| {
                if let Some(index) = ws.library.person_of(&path, &rect) {
                    if action == 0 {
                        ws.library.delete_person(index);
                    } else {
                        ws.library.set_hidden(index, !hidden);
                    }
                } else {
                    ws.library.leave_unnamed(&path, rect, action == 1);
                }
                if matches!(ws.modal, Some(Modal::PersonName { .. })) {
                    ws.close_modal(cx);
                }
                if ws.library.viewer.is_some() {
                    ws.viewer_unpick();
                    if action == 1 && !hidden {
                        ws.close_viewer(cx);
                    }
                }
                ws.retain_gallery_selection();
                cx.notify();
            },
            cx,
        ));
    }
    buttons.into_any_element()
}
