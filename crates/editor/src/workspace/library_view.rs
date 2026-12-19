//! The gallery view, laid out the way Picasa laid out its library: a
//! folder list on the left, a grid of thumbnails grouped under blue
//! folder headers, and a tray along the bottom with the green action
//! button and the thumbnail-size slider.
//!
//! The chrome — palette, strip, tray, sidebar rows, grid frame, cells —
//! lives in `gallery_chrome`, shared with the Schist Cloud gallery,
//! which is the same room showing a remote library. This file is the
//! local half: watched folders, the photo search, the local buckets.

use super::gallery_chrome::{
    self as chrome, cell_frame, empty_note, gallery_button, grid_column, grid_frame, group_chips,
    lead_probe, pal, search_field, section_header, sidebar_caption, sidebar_column, DragGhost,
    GroupBy, PressExt as _, TrayInfo,
};
use super::*;
use gpui::{
    img, prelude::FluentBuilder as _, AppContext as _, StatefulInteractiveElement as _,
    StyledImage as _,
};
use schist_i18n::{t, tf, tn};
use schist_ui::{
    menu_separator, Badge, Button, ButtonColors, Chip, Divider, Link, ListItem, MenuItem,
    ProgressBar, TextInput,
};

impl Workspace {
    pub(super) fn render_gallery(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let cloud = self.cloud.show;
        // A slideshow takes the whole window: no strip, no sidebar, no
        // tray. It keeps the gallery's focus and keys.
        if !cloud && self.slideshow_active() {
            return super::library_slideshow::render(self, window, cx);
        }
        let compact = crate::ui::compact(window);
        self.gallery_compact = compact;
        #[cfg(not(target_arch = "wasm32"))]
        let video = self.library.video.is_some() && !cloud;
        #[cfg(target_arch = "wasm32")]
        let video = false;

        let tethered_open = self.library.tethered.open && !cloud;

        let body = if tethered_open {
            super::library_tethered::render(self, cx)
        } else if video {
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.render_video(window, cx)
            }
            #[cfg(target_arch = "wasm32")]
            {
                div().into_any_element()
            }
        } else if self.library.folders.is_empty() && self.cloud.account.is_none() {
            gallery_empty_state(cx).into_any_element()
        } else {
            let content = if !cloud && self.library.comparison.is_some() {
                super::library_culling::comparison(self, cx)
            } else if self.library.map_view {
                world_map(self, cx).into_any_element()
            } else if cloud {
                super::cloud_view::grid(self, cx)
            } else if self.library.viewer.is_some() {
                super::library_people_view::viewer(self, cx)
            } else if self.library.similar.open {
                super::library_similar::render(self, cx)
            } else {
                grid(self, cx).into_any_element()
            };
            if compact {
                // A phone has no width for a sidebar beside the grid: the
                // grid takes it all, and the sidebar is a drawer over its
                // left edge, swiped in and out (or toggled from the strip).
                let drawer_open = self.gallery_drawer_open;
                div()
                    .relative()
                    .flex()
                    .flex_row()
                    .flex_grow()
                    .min_h(px(0.0))
                    .on_scroll_wheel(cx.listener(|ws, ev: &gpui::ScrollWheelEvent, _w, cx| {
                        ws.gallery_swipe_event(ev, cx);
                    }))
                    .child(content)
                    .children(drawer_open.then(|| {
                        gpui::deferred(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .flex()
                                .flex_row()
                                // The overlay covers the wrapper's hitbox, so
                                // it reads the swipe itself: a leftward one
                                // over the drawer or the scrim closes it.
                                .occlude()
                                .on_scroll_wheel(cx.listener(
                                    |ws, ev: &gpui::ScrollWheelEvent, _w, cx| {
                                        ws.gallery_swipe_event(ev, cx);
                                    },
                                ))
                                // The scrim: a tap on the grid closes the drawer.
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .bg(gpui::rgba(0x00000080))
                                        .on_press(cx, |ws, _e, _w, cx| {
                                            ws.gallery_drawer_open = false;
                                            cx.notify();
                                        }),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex()
                                        .h_full()
                                        .shadow_lg()
                                        .child(sidebar(self, cx)),
                                ),
                        )
                    }))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_row()
                    .flex_grow()
                    .min_h(px(0.0))
                    .child(sidebar(self, cx))
                    .child(content)
                    // The same AI panel the editor has, on its own switch
                    // (View ▸ AI Panel here too): the conversation, harness
                    // and model carry over, the prompt says which room.
                    .children(crate::panels::ai_sidebar(self, cx))
                    .into_any_element()
            }
        };
        // Both rooms list both kinds of row, so either menu can be up
        // in either room; opening one closes the other.
        let context_menu =
            super::cloud_view::context_menu(self, cx).or_else(|| gallery_context_menu(self, cx));

        let root = div()
            .flex()
            .flex_col()
            .flex_grow()
            .min_h(px(0.0))
            .bg(gpui::rgb(pal().grid_bg))
            .text_color(gpui::rgb(pal().text))
            // The focus handle has to stay in the tree for keybindings
            // (⌘K preferences, ⌘⇧G back to the editor, ⌘O open) to
            // dispatch, exactly as the canvas and start screen keep it.
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|ws, ev: &gpui::KeyDownEvent, window, cx| {
                // A dialog over the gallery owns the keyboard, exactly
                // as the editor body arranges for its own dialogs:
                // multiline field shortcuts stay with their field.
                if ws.modal_key(ev, window, cx) {
                    return;
                }
                if ws.gallery_key(ev, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(chrome::top_strip(self, cx))
            .children(
                (!cloud && !video)
                    .then(|| self.library.culling_error.clone())
                    .flatten()
                    .map(|error| div().px_2().py_1().text_size(px(11.0)).child(error)),
            )
            .children(
                (crate::feature_enabled("schist-cloud")
                    && self.cloud.account.is_none()
                    && self.cloud.message != schist_i18n::t("cloud.msg.not_signed_in"))
                .then(|| {
                    div()
                        .px_3()
                        .py_2()
                        .text_size(px(12.0))
                        .child(self.cloud.message.clone())
                }),
            )
            .child(body)
            .children((!video && !tethered_open).then(|| chrome::tray(self, cx)))
            .children(context_menu)
            .children(chrome::gallery_more_menu(self, cx))
            .child(drag_out_listener(cx));
        if cloud {
            self.cloud_reveal_tick(cx);
        } else {
            // Each cell's paint-time probe is what queues its thumbnail;
            // mark the frame so those probes stamp as "current" (the age
            // eviction refuses), and make sure a loader is running for
            // whatever the last frame asked for — and if decodes have been
            // failing for want of HEIC support, offer it.
            self.library.begin_thumb_frame();
            self.kick_thumb_loader(cx);
            // Smart buckets re-score whenever the index moved, so they
            // fill themselves as photos are indexed and imported — and a
            // search follows the bucket on show.
            self.refresh_smart_buckets(cx);
            self.gallery_search_rescope(cx);
            self.maybe_offer_heif(cx);
            self.gallery_reveal_tick(cx);
        }
        root.into_any_element()
    }
}

/// A drag that leaves for another window is a drag onto the desktop:
/// hand it to the platform's own drag-and-drop, which is what Finder,
/// Explorer and the file managers listen to. gpui's drag is internal
/// and would simply be lost out there, so it ends here.
///
/// Registered on the window rather than on an element: element mouse
/// listeners only fire while the pointer hovers their hitbox, and the
/// whole point is the pointer having left — under a held button every
/// platform keeps reporting its position past our edges, and this is
/// the only kind of listener that still hears those reports.
fn drag_out_listener(cx: &mut Context<Workspace>) -> impl IntoElement {
    let entity = cx.entity();
    canvas(
        |_, _, _| {},
        move |_bounds, _state, window, _cx| {
            let moves = entity.clone();
            window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, window, cx| {
                if phase != gpui::DispatchPhase::Bubble {
                    return;
                }
                let paths = moves.update(cx, |ws, _| {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        // The button came up somewhere we never heard about.
                        ws.library.dragging = None;
                    }
                    ws.library.dragging.clone()
                });
                let Some(paths) = paths else { return };
                // Only desktops have another window to drop on.
                #[cfg(not(sandboxed))]
                {
                    if !crate::drag_out::over_foreign_window(window) {
                        return;
                    }
                    moves.update(cx, |ws, _| ws.library.dragging = None);
                    if crate::drag_out::start(&paths, window) {
                        // The platform owns the drag now; two ghosts
                        // following one pointer is one too many.
                        cx.stop_active_drag(window);
                    }
                }
                #[cfg(sandboxed)]
                let _ = (paths, window);
            });
            let ups = entity.clone();
            window.on_mouse_event(move |_ev: &gpui::MouseUpEvent, phase, _window, cx| {
                if phase == gpui::DispatchPhase::Bubble {
                    ups.update(cx, |ws, _| ws.library.dragging = None);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// Local filter chips and search inside the shared toolbar.
pub(super) fn local_strip_search(
    strip: gpui::Div,
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    strip
        .children(ws.library.map_filter_label().map(|label| {
            chrome::filter_chip(
                tf!("library.strip.map_filter_chip", name = label),
                |ws, cx| ws.open_map_filter(cx),
                |ws, cx| ws.clear_map_filter(cx),
                cx,
            )
        }))
        .child(search_slot(ws, cx))
}

/// The touch strip's middle: the search box once it can run and the
/// download's progress while it is on its way. The offer to install
/// the models is a row of the strip's "⋯" menu instead, so the strip
/// stays one row.
pub(super) fn touch_strip_search(
    strip: gpui::Div,
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let middle = if schist_neural::embed::ready() || !ws.library.people.is_empty() {
        Some(search_box(ws, cx).into_any_element())
    } else if search_models_downloading(ws) {
        Some(search_download_progress(ws).into_any_element())
    } else {
        None
    };
    strip
        .children(ws.library.map_filter_label().map(|label| {
            chrome::filter_chip(
                tf!("library.strip.map_filter_chip", name = label),
                |ws, cx| ws.open_map_filter(cx),
                |ws, cx| ws.clear_map_filter(cx),
                cx,
            )
        }))
        .children(middle)
}

/// Whether photo search still needs its models, and no download of
/// them is running: when the strip should offer to install them.
pub(super) fn search_offer_needed(ws: &Workspace) -> bool {
    !schist_neural::embed::ready() && !search_models_downloading(ws)
}

/// The search box: type a description, photos rank by it. Takes the
/// keyboard while active (the key context flips to text entry, so
/// letters stop being tool shortcuts). Without the two Search models it
/// is a doorway to Manage Models instead of a lie.
/// What sits in the middle of the top strip: the search box once photo
/// search can run, and before that the offer to install it — a single
/// button for both models, which becomes a progress bar while they
/// download and gives way to the box when they land.
fn search_slot(ws: &mut Workspace, cx: &mut Context<Workspace>) -> gpui::AnyElement {
    if schist_neural::embed::ready() {
        return search_box(ws, cx).into_any_element();
    }
    let offer = if search_models_downloading(ws) {
        search_download_progress(ws).into_any_element()
    } else {
        gallery_button(
            t("library.strip.enable_search"),
            false,
            |ws, _w, cx| ws.open_modal(Modal::SearchModels, cx),
            cx,
        )
        .into_any_element()
    };
    if ws.library.people.is_empty() {
        return offer;
    }
    // Without the towers the box still searches names and places, so
    // once anyone has been named it is worth having beside the offer.
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(search_box(ws, cx))
        .child(offer)
        .into_any_element()
}

/// The download of the two Search models, as a bar in the top strip.
fn search_download_progress(ws: &Workspace) -> impl IntoElement {
    let mut got = 0u64;
    let mut total = 0u64;
    for id in SEARCH_MODELS {
        let Some(spec) = schist_neural::spec(id) else {
            continue;
        };
        total += spec.bytes as u64;
        // A model already installed is wholly got; one downloading has
        // its counter; one not started yet has nothing.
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
        .justify_center()
        .gap_1()
        .w(px(260.0))
        .h(px(24.0))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(SharedString::from(tf!(
                    "library.strip.downloading_search",
                    got = format!("{:.0}", mb(got)),
                    total = format!("{:.0}", mb(total))
                ))),
        )
        .child(ProgressBar::new(ratio).colors(chrome::track_colors()))
}

/// The box itself, which only exists once the models behind it do —
/// `search_slot` is what decides that.
fn search_box(ws: &mut Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let (indexed, total) = ws.library.index_progress();
    let placeholder: SharedString = if !schist_neural::embed::ready() {
        t("library.search.placeholder_people_places").into()
    } else if indexed < total {
        tf!(
            "library.search.placeholder_indexing",
            indexed = indexed,
            total = total
        )
        .into()
    } else {
        t("library.search.placeholder").into()
    };
    let caret_on = ws.caret_on();
    search_field(
        &ws.library.search,
        placeholder,
        caret_on,
        |ws| &mut ws.library.search,
        |ws, cx| {
            ws.library.search.focus();
            // Focusing the box is the signal to start loading the
            // towers, so the first query answers quickly without
            // every gallery open paying their ~300 MB up front.
            ws.warm_search_engine(cx);
        },
        |ws, cx| {
            ws.gallery_search_clear(cx);
        },
        cx,
    )
}

/// Nothing watched yet, which for most people is the first launch:
/// welcome them, and offer all four ways in — the two that fill the
/// gallery, and the two that open the editor — since a fresh Schist
/// has no other screen to say hello from.
fn gallery_empty_state(cx: &mut Context<Workspace>) -> impl IntoElement {
    let caption = |text: &'static str| {
        div()
            .text_size(px(12.0))
            .text_color(gpui::rgb(pal().text_dim))
            .child(text)
    };
    // One column of a readable measure, centred on the screen, with
    // everything inside it set flush left: centred ragged prose reads
    // as a poster, and this is a page.
    let column = div()
        .flex()
        .flex_col()
        .items_start()
        .w(px(520.0))
        // A phone is narrower than the column; let it shrink to fit,
        // with a margin so the text does not touch the edge.
        .max_w(gpui::relative(1.0))
        .px_3()
        .gap_2()
        .child(
            div()
                .text_size(px(22.0))
                .text_color(gpui::rgb(pal().text))
                .child(t("library.welcome.title")),
        )
        .child(div().h(px(12.0)))
        .children(crate::feature_enabled("schist-cloud").then(|| {
            crate::ui::button(
                t("menu.cloud.sign_in"),
                false,
                |ws, _, cx| ws.cloud_sign_in(cx),
                cx,
            )
        }))
        .child(caption(if cfg!(target_os = "ios") {
            t("library.welcome.intro_ios")
        } else {
            t("library.welcome.intro")
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(gallery_button(
                    t("library.strip.add_folder"),
                    true,
                    |ws, window, cx| ws.gallery_add_folder(window, cx),
                    cx,
                ))
                .child(gallery_button(
                    if cfg!(target_os = "ios") {
                        t("menu.file.import_from_photos")
                    } else {
                        t("menu.file.import_from_camera")
                    },
                    false,
                    |ws, _w, cx| ws.gallery_import_camera(cx),
                    cx,
                )),
        )
        .child(div().h(px(4.0)))
        .child(
            // A hairline between the two ways in, the width of the
            // column rather than the whole window.
            Divider::horizontal().color(pal().cell_edge).my_2(),
        )
        .child(caption(t("library.welcome.or_open")))
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(gallery_button(
                    t("common.open_ellipsis"),
                    false,
                    crate::keymap::open_file_dialog,
                    cx,
                ))
                .child(gallery_button(
                    t("library.strip.new_file"),
                    false,
                    |ws, _w, cx| ws.open_new_file_picker(cx),
                    cx,
                )),
        )
        .child(div().h(px(8.0)))
        .child(caption(
            if cfg!(any(target_os = "macos", target_os = "ios")) {
                t("library.welcome.shortcut_mac")
            } else {
                t("library.welcome.shortcut")
            },
        ));
    div()
        // Its own id scope: the buttons here share labels (and so
        // element ids) with the top strip's.
        .id("gallery-empty-state")
        .flex()
        .flex_col()
        .flex_grow()
        .items_center()
        .justify_center()
        .child(column)
}

/// The folder list: Picasa's left column, minus the years. The local
/// folders and buckets first, then the Schist Cloud library beneath,
/// laid out the same way.
impl Workspace {
    /// A horizontal swipe across the gallery body opens the drawer
    /// (rightwards) or closes it (leftwards). Touch backends report a
    /// finger's travel as scroll deltas with start and end phases; the
    /// grid keeps its vertical scrolling, and only a mostly sideways
    /// travel of some length counts.
    pub(super) fn gallery_swipe_event(
        &mut self,
        ev: &gpui::ScrollWheelEvent,
        cx: &mut Context<Self>,
    ) {
        let gpui::ScrollDelta::Pixels(delta) = ev.delta else {
            return;
        };
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        match ev.touch_phase {
            gpui::TouchPhase::Started => {
                self.gallery_swipe = Some(super::GallerySwipe { dx, dy });
            }
            gpui::TouchPhase::Moved => {
                if let Some(swipe) = self.gallery_swipe.as_mut() {
                    swipe.dx += dx;
                    swipe.dy += dy;
                }
            }
            gpui::TouchPhase::Ended => {
                let Some(swipe) = self.gallery_swipe.take() else {
                    return;
                };
                let sideways = swipe.dx.abs() > 60.0 && swipe.dx.abs() > swipe.dy.abs() * 1.5;
                if !sideways {
                    return;
                }
                let open = swipe.dx > 0.0;
                if open != self.gallery_drawer_open {
                    self.gallery_drawer_open = open;
                    cx.notify();
                }
            }
        }
    }
}

fn sidebar(ws: &mut Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let cloud = ws.cloud.show;
    let similar = !ws.library.map_view
        && if cloud {
            ws.cloud.gallery.view == Some(super::cloud_gallery::View::Review)
        } else {
            ws.library.viewer.is_none() && ws.library.similar.open
        };
    let filter = ws.library.folder_filter.clone();
    let folders: Vec<(PathBuf, usize)> = ws
        .library
        .folders
        .iter()
        .map(|root| {
            let count = ws
                .library
                .sections
                .iter()
                .filter(|s| s.dir.starts_with(root))
                .flat_map(|s| &s.entries)
                .filter(|e| {
                    ws.library.passes_map(&e.path)
                        && !(ws.view.gallery_hide_nsfw && ws.library.is_flagged(&e.path))
                })
                .count();
            (root.clone(), count)
        })
        .collect();
    let total = ws
        .library
        .sections
        .iter()
        .flat_map(|s| &s.entries)
        .filter(|e| {
            ws.library.passes_map(&e.path)
                && !(ws.view.gallery_hide_nsfw && ws.library.is_flagged(&e.path))
        })
        .count();
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    rows.push(
        sidebar_row(
            t("library.sidebar.all_photos"),
            total,
            !cloud && ws.library.bucket_filter.is_none() && filter.is_none(),
            None,
            cx,
        )
        .into_any_element(),
    );
    for (root, count) in folders {
        let label = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        let selected = !cloud
            && ws.library.bucket_filter.is_none()
            && filter.as_deref() == Some(root.as_path());
        rows.push(sidebar_row(label, count, selected, Some(root), cx).into_any_element());
    }
    sidebar_column("gallery-sidebar")
        .child(sidebar_caption(t("library.sidebar.view")))
        .children(
            Some(())
                .map(|()| {
                    [
                        (false, t("common.photos")),
                        (true, t("library.sidebar.world_map")),
                    ]
                    .into_iter()
                    .map(|(map, label)| {
                        ListItem::new(label)
                            .h(px(26.0))
                            .px_2()
                            .selected(!similar && ws.library.map_view == map)
                            .text_color(gpui::rgb(pal().text))
                            .bg(gpui::rgb(if !similar && ws.library.map_view == map {
                                pal().sidebar_selected
                            } else {
                                pal().chrome_bg
                            }))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.close_similar_review();
                                ws.cloud.gallery.close();
                                ws.library.map_view = map;
                                cx.notify();
                            }))
                            .child(label)
                    })
                })
                .into_iter()
                .flatten(),
        )
        .children((!cloud || ws.cloud_review_available()).then(|| {
            ListItem::new("similar-review-open")
                .h(px(26.0))
                .px_2()
                .selected(similar)
                .text_color(gpui::rgb(pal().text))
                .bg(gpui::rgb(if similar {
                    pal().sidebar_selected
                } else {
                    pal().chrome_bg
                }))
                .child(t("library.similar.title"))
                .on_click(cx.listener(|ws, _, _, cx| {
                    if ws.cloud.show {
                        ws.cloud_review(false, cx);
                    } else {
                        ws.open_similar_review(cx);
                    }
                }))
        }))
        .child(group_chips(ws.gallery_group_by(), &GroupBy::ALL, cx))
        .child({
            let active = if cloud {
                ws.cloud.query.filters.bounds.is_some()
            } else {
                ws.library.map_filter.is_some()
            };
            Chip::new(
                "map-filter",
                if active {
                    t("library.sidebar.map_filter_on")
                } else {
                    t("library.sidebar.map_filter")
                },
            )
            .selected(active)
            .colors(chrome::chip_colors(pal().select_border, 0xFFFFFF))
            .mx_2()
            .mb_1()
            .h(px(22.0))
            .justify_between()
            .on_click(cx.listener(|ws, _e, _w, cx| ws.open_map_filter(cx)))
            .children(active.then(|| div().child("\u{25cf}")))
        })
        .child(sidebar_caption(t("library.sidebar.folders")))
        .children(rows)
        .children(super::cloud_view::folder_rows(ws, cx))
        .child(chrome::sidebar_menu_link(
            t("library.sidebar.add_folder"),
            |ws, at, window, cx| {
                // With a cloud signed in there are two kinds of folder
                // to add; without one there is only the local kind.
                if crate::feature_enabled("schist-cloud") && ws.cloud.account.is_some() {
                    ws.library.context = Some((at, super::library::GalleryContext::AddFolder));
                    ws.cloud.context = None;
                    cx.notify();
                } else {
                    ws.gallery_add_folder(window, cx);
                }
            },
            cx,
        ))
        .child(sidebar_caption(t("smart_album.section")))
        .children(smart_album_rows(ws, cx))
        .child(chrome::sidebar_menu_link(
            t("smart_album.new"),
            |ws, _at, _window, cx| ws.gallery_new_smart_album(cx),
            cx,
        ))
        .child(sidebar_caption(t("library.sidebar.buckets")))
        .children({
            let buckets: Vec<(usize, String, usize, bool)> = ws
                .library
                .buckets
                .iter()
                .enumerate()
                .filter(|(_, b)| !b.is_album())
                .map(|(i, b)| {
                    let count = b
                        .contents(|p| ws.library.is_flagged(p))
                        .iter()
                        .filter(|p| {
                            ws.library.entry_of(p).is_some()
                                && ws.library.passes_map(p)
                                && !(ws.view.gallery_hide_nsfw && ws.library.is_flagged(p))
                        })
                        .count();
                    (i, b.name.clone(), count, b.is_smart())
                })
                .collect();
            let viewing = if cloud {
                None
            } else {
                ws.library.bucket_filter
            };
            let mut rows: Vec<gpui::AnyElement> = Vec::new();
            for (i, name, count, smart) in buckets {
                rows.push(
                    bucket_row(i, name, count, smart, viewing == Some(i), cx).into_any_element(),
                );
            }
            rows
        })
        .children(super::cloud_view::bucket_rows(ws, cx))
        .child(chrome::sidebar_menu_link(
            t("library.sidebar.new_bucket"),
            |ws, at, _window, cx| {
                if crate::feature_enabled("schist-cloud") && ws.cloud.account.is_some() {
                    ws.library.context = Some((at, super::library::GalleryContext::NewBucket));
                    ws.cloud.context = None;
                    cx.notify();
                } else {
                    // Born holding the selection, so "new bucket
                    // from these" is the dialog's Create away.
                    let selected = ws.library.selected.clone();
                    ws.gallery_new_bucket(selected, cx);
                }
            },
            cx,
        ))
        .children(super::library_people_view::people_rows(ws, cx))
        .children(super::cloud_people::rows(ws, false, cx))
}

/// The SMART ALBUMS rows: the buckets defined by metadata rules, with
/// the same click, drop and menu as any bucket.
fn smart_album_rows(ws: &Workspace, cx: &mut Context<Workspace>) -> Vec<gpui::AnyElement> {
    let viewing = if ws.cloud.show {
        None
    } else {
        ws.library.bucket_filter
    };
    let albums: Vec<(usize, String, usize)> = ws
        .library
        .buckets
        .iter()
        .enumerate()
        .filter(|(_, b)| b.is_album())
        .map(|(i, b)| {
            let count = b
                .contents(|p| ws.library.is_flagged(p))
                .iter()
                .filter(|p| {
                    ws.library.entry_of(p).is_some()
                        && ws.library.passes_map(p)
                        && !(ws.view.gallery_hide_nsfw && ws.library.is_flagged(p))
                })
                .count();
            (i, b.name.clone(), count)
        })
        .collect();
    albums
        .into_iter()
        .map(|(i, name, count)| {
            bucket_row(i, name, count, true, viewing == Some(i), cx).into_any_element()
        })
        .collect()
}

/// One bucket in the sidebar: a drop target, a view of its contents on
/// click, and its own right-click menu for the group actions. Smart
/// buckets — the self-filling kind — wear a ✦.
fn bucket_row(
    index: usize,
    name: String,
    count: usize,
    smart: bool,
    viewing: bool,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    use super::library::{GalleryContext, GalleryDrag};
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px_2()
        .h(px(24.0))
        .text_size(px(12.0))
        .cursor_pointer()
        .bg(gpui::rgb(if viewing {
            pal().sidebar_selected
        } else {
            pal().chrome_bg
        }))
        .hover(|s| s.bg(gpui::rgb(pal().sidebar_selected)))
        .drag_over::<GalleryDrag>(|s, _, _, _| s.bg(gpui::rgb(pal().select_border)))
        .on_drop(cx.listener(move |ws, drag: &GalleryDrag, _w, cx| {
            ws.library.add_to_bucket(index, &drag.paths);
            cx.notify();
        }))
        .on_press(cx, move |ws, _e: &chrome::Press, _w, cx| {
            ws.cloud.show = false;
            ws.library.bucket_filter = if ws.library.bucket_filter == Some(index) {
                None
            } else {
                Some(index)
            };
            ws.library.folder_filter = None;
            cx.notify();
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |ws, ev: &MouseDownEvent, _w, cx| {
                ws.library.context = Some((ev.position, GalleryContext::Bucket(index)));
                ws.cloud.context = None;
                cx.notify();
            }),
        )
        .child(
            div()
                .flex_grow()
                .truncate()
                .child(SharedString::from(if smart {
                    format!("\u{2726} {name}")
                } else {
                    name
                })),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(format!("{count}")),
        )
}

fn sidebar_row(
    label: impl Into<SharedString>,
    count: usize,
    selected: bool,
    root: Option<PathBuf>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let filter = root.clone();
    let mut row = div()
        .id(SharedString::from(format!(
            "local-folder:{}",
            root.as_ref()
                .map(|p| p.to_string_lossy())
                .unwrap_or_default()
        )))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px_2()
        .h(px(24.0))
        .text_size(px(12.0))
        .cursor_pointer()
        .bg(gpui::rgb(if selected {
            pal().sidebar_selected
        } else {
            pal().chrome_bg
        }))
        .hover(|s| s.bg(gpui::rgb(pal().sidebar_selected)))
        .on_press(cx, move |ws, _e: &chrome::Press, _w, cx| {
            ws.cloud.show = false;
            ws.close_similar_review();
            ws.library.folder_filter = filter.clone();
            ws.library.bucket_filter = None;
            cx.notify();
        })
        .children(root.clone().map(|menu_root| {
            // The row's menu lives on a transparent overlay child so the
            // left click above keeps its own handler.
            div().absolute().size_full().on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ws, ev: &MouseDownEvent, _w, cx| {
                    ws.library.context = Some((
                        ev.position,
                        super::library::GalleryContext::LocalFolder(menu_root.clone()),
                    ));
                    ws.cloud.context = None;
                    cx.notify();
                }),
            )
        }))
        .child(div().flex_grow().truncate().child(label.into()))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(format!("{count}")),
        );
    if let Some(drop_root) = root.clone() {
        // Dragged photos land here as a move — files, sidecars,
        // versions and all.
        let drag_path = drop_root.clone();
        row = row
            .on_drag(
                super::cloud_view::LocalFolderDrag { path: drag_path },
                |drag, _, _, cx| {
                    cx.new(|_| {
                        super::cloud_view::DragLabel(
                            drag.path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        )
                    })
                },
            )
            .drag_over::<super::library::GalleryDrag>(|s, _, _, _| {
                s.bg(gpui::rgb(pal().select_border))
            })
            .on_drop(
                cx.listener(move |ws, drag: &super::library::GalleryDrag, _w, cx| {
                    ws.move_photos_to(drag.paths.clone(), drop_root.clone(), cx);
                }),
            );
    }
    if let Some(root) = root {
        // The quiet way out, matching Picasa's "Remove from Picasa":
        // stop watching, never delete.
        // A ghost button that swallows its press, so it does not
        // also select the row it sits in.
        row = row.child(
            Button::new(
                SharedString::from(format!("unwatch-{}", root.display())),
                "\u{2715}",
            )
            .colors(ButtonColors {
                bg: None,
                hover: pal().button_hover,
                text: pal().text_dim,
                border: None,
            })
            .h_auto()
            .px_1()
            .ml_1()
            .text_size(px(11.0))
            .tooltip(t("library.sidebar.stop_watching"), None)
            .consume_press()
            .on_click(cx.listener(move |ws, _e, _w, cx| {
                ws.gallery_remove_folder(&root.clone(), cx);
            })),
        );
    }
    row
}

/// One filtered snapshot for both gallery views.
pub(super) fn gallery_sections(
    ws: &Workspace,
) -> Vec<(String, String, Vec<super::library::Entry>)> {
    let hide_flagged = ws.view.gallery_hide_nsfw;
    // Owned snapshot: the cells below borrow the workspace mutably to
    // fetch thumbnails, so they cannot also iterate `sections` in place.
    let mut sections: Vec<(String, String, Vec<super::library::Entry>)> =
        if let Some(results) = &ws.library.search_results {
            // A search flattens the groups into one ranked strip. Made
            // while viewing a bucket, it was ranked within the bucket;
            // the strip also keeps to the bucket's current contents,
            // so a photo removed by hand leaves at once.
            let by_path: FxHashMap<&PathBuf, &super::library::Entry> = ws
                .library
                .sections
                .iter()
                .flat_map(|s| s.entries.iter())
                .map(|e| (&e.path, e))
                .collect();
            let bucket = ws
                .library
                .bucket_filter
                .and_then(|i| ws.library.buckets.get(i));
            let scope = ws.library.search_scope();
            let entries: Vec<super::library::Entry> = results
                .iter()
                .filter(|(path, _)| scope.as_ref().is_none_or(|s| s.contains(path)))
                .filter_map(|(path, _)| by_path.get(path).map(|e| (*e).clone()))
                .filter(|e| ws.library.passes_map(&e.path))
                .collect();
            let mut parts = vec![match bucket {
                Some(bucket) => tf!("library.search.results_in_bucket", name = bucket.name),
                None => t("library.search.results").to_string(),
            }];
            if let Some(place) = &ws.library.search_place {
                parts.push(tf!("library.search.near", place = place));
            }
            if !ws.library.search_people.is_empty() {
                parts.push(tf!(
                    "library.search.with",
                    names = ws.library.search_people.join(", ")
                ));
            }
            vec![(parts.join(" · "), String::new(), entries)]
        } else {
            ws.library.grouped()
        };
    // The content filter applies whatever the grouping.
    for (_, _, entries) in &mut sections {
        entries.retain(|e| !(hide_flagged && ws.library.is_flagged(&e.path)));
    }
    sections.retain(|(_, _, entries)| !entries.is_empty());
    sections
}

/// Browse the current gallery on a world map; the strip opens every photo
/// in a cluster, including photos with identical coordinates at maximum zoom.
/// A photo on the world map, from either room: the local library's
/// entry, or a Schist Cloud asset on the page.
#[derive(Clone)]
enum MapPhoto {
    Local(super::library::Entry),
    Cloud(Box<schist_cloud::Asset>),
}

/// The photos on show with a valid position.
type LocatedPhotos = Vec<(MapPhoto, (f64, f64))>;

impl MapPhoto {
    fn key(&self) -> String {
        match self {
            MapPhoto::Local(e) => e.path.display().to_string(),
            MapPhoto::Cloud(a) => a.id.clone(),
        }
    }
    fn name(&self, ws: &Workspace) -> String {
        match self {
            MapPhoto::Local(e) => ws
                .library
                .variant_names
                .get(&e.path)
                .cloned()
                .unwrap_or_else(|| {
                    e.path
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                }),
            MapPhoto::Cloud(a) => a.name.clone(),
        }
    }
}

/// The photos on show with a valid position, plus how many are still
/// being read (local EXIF probes) and how many have none.
fn map_photos(ws: &Workspace) -> (LocatedPhotos, usize, usize) {
    let mut located = Vec::new();
    let mut pending = 0;
    let mut unlocated = 0;
    if ws.cloud.show {
        // The whole scope's located photos, fetched separately from the
        // page; the page total says how many have no fix.
        for asset in &ws.cloud.map_assets {
            if let Some(l) = asset
                .location
                .as_ref()
                .filter(|l| super::library_geo::valid_position(l.latitude, l.longitude))
            {
                located.push((
                    MapPhoto::Cloud(Box::new(asset.clone())),
                    (l.latitude, l.longitude),
                ));
            }
        }
        let total = ws.cloud.total as usize;
        if ws.cloud.map_loading && ws.cloud.map_assets.is_empty() {
            pending = total;
        } else {
            unlocated = total.saturating_sub(located.len());
        }
    } else {
        for entry in gallery_sections(ws).into_iter().flat_map(|(_, _, e)| e) {
            if let Some(pos) = photo_position(ws, &entry.path) {
                located.push((MapPhoto::Local(entry), pos));
            } else if ws.library.positions.contains_key(&entry.path) {
                unlocated += 1;
            } else {
                pending += 1;
            }
        }
    }
    (located, pending, unlocated)
}

fn map_photo_selected(ws: &Workspace, photo: &MapPhoto) -> bool {
    match photo {
        MapPhoto::Local(e) => ws.library.is_selected(&e.path),
        MapPhoto::Cloud(a) => ws.cloud.selected.iter().any(|id| id == &a.id),
    }
}

/// The marker's photos the strip under the map shows.
fn map_strip_photos(ws: &Workspace) -> Vec<MapPhoto> {
    let (located, _, _) = map_photos(ws);
    let wanted: FxHashSet<String> = if ws.cloud.show {
        ws.cloud.map_photos.iter().cloned().collect()
    } else {
        ws.library
            .map_photos
            .iter()
            .map(|p| p.display().to_string())
            .collect()
    };
    located
        .into_iter()
        .map(|(photo, _)| photo)
        .filter(|photo| wanted.contains(&photo.key()))
        .collect()
}

/// A marker was clicked: its photos fill the strip, the first is
/// selected, and a double-click on a lone photo opens it.
fn map_pick(ws: &mut Workspace, photos: &[MapPhoto], open: bool, cx: &mut Context<Workspace>) {
    let Some(first) = photos.first() else {
        return;
    };
    match first {
        MapPhoto::Local(entry) => {
            ws.library.map_photos = photos
                .iter()
                .filter_map(|p| match p {
                    MapPhoto::Local(e) => Some(e.path.clone()),
                    MapPhoto::Cloud(_) => None,
                })
                .collect();
            ws.library.select_single(entry.path.clone());
            if open {
                ws.open_from_gallery(entry.path.clone(), cx);
            }
        }
        MapPhoto::Cloud(asset) => {
            ws.cloud.map_photos = photos.iter().map(MapPhoto::key).collect();
            ws.cloud_select_single(asset.id.clone());
            if open {
                ws.cloud_open((**asset).clone(), cx);
            }
        }
    }
}

/// A marker was right-clicked: the room's own menu for its photos.
fn map_cluster_context(ws: &mut Workspace, photos: &[MapPhoto], at: Point<Pixels>) {
    let paths: Vec<PathBuf> = photos
        .iter()
        .filter_map(|p| match p {
            MapPhoto::Local(e) => Some(e.path.clone()),
            MapPhoto::Cloud(_) => None,
        })
        .collect();
    if paths.is_empty() {
        let ids = photos.iter().map(MapPhoto::key).collect();
        ws.cloud.context = Some((at, super::cloud::CloudContext::Cluster(ids)));
        ws.library.context = None;
    } else {
        ws.library.context = Some((at, super::library::GalleryContext::MapCluster(paths)));
        ws.cloud.context = None;
    }
}

/// A photo's preview for a marker or the strip: the local thumbnail
/// pipeline, or the cloud page's fetched thumbnail.
fn map_photo_preview(
    ws: &Workspace,
    photo: &MapPhoto,
    width: f32,
    height: f32,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    match photo {
        MapPhoto::Local(entry) => photo_preview(ws, entry, width, height, cx).into_any_element(),
        MapPhoto::Cloud(asset) => {
            let thumb = ws
                .cloud
                .thumbnails
                .get(&asset.id)
                .map(|(_, image)| image.clone());
            div()
                .w(px(width))
                .h(px(height))
                .flex_none()
                .overflow_hidden()
                .bg(gpui::rgb(pal().chrome_bg))
                .child(match thumb {
                    Some(image) => img(image)
                        .size_full()
                        .object_fit(gpui::ObjectFit::Contain)
                        .into_any_element(),
                    None => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.0))
                        .text_color(gpui::rgb(pal().text_dim))
                        .child(t("common.photo"))
                        .into_any_element(),
                })
                .into_any_element()
        }
    }
}

fn world_map(ws: &mut Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    use super::library_geo::MapSlot;
    if ws.cloud.show {
        ws.cloud_map_refresh();
    }
    let (located_photos, pending, unlocated) = map_photos(ws);
    let located = located_photos.len();
    let details = map_strip_photos(ws);
    let mut status = tf!(
        "library.map.status",
        located = located,
        unlocated = unlocated
    );
    if pending > 0 {
        status.push_str(" · ");
        status.push_str(&tf!("library.map.reading_locations", n = pending));
    }
    let mut view = div()
        .flex()
        .flex_col()
        .flex_grow()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .p_2()
                .flex_wrap()
                .child(
                    div()
                        .text_size(px(12.0))
                        .child(t("library.sidebar.world_map")),
                )
                .child(map_tool_button(
                    "world-zoom-out",
                    "−",
                    false,
                    |ws, cx| {
                        ws.library.world_map.zoom_center(-1);
                        cx.notify();
                    },
                    cx,
                ))
                .child(map_tool_button(
                    "world-zoom-in",
                    "+",
                    false,
                    |ws, cx| {
                        ws.library.world_map.zoom_center(1);
                        cx.notify();
                    },
                    cx,
                ))
                .child(map_tool_button(
                    "world-reset",
                    t("library.map.reset_view"),
                    false,
                    |ws, cx| {
                        ws.library.world_map.show_world();
                        cx.notify();
                    },
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(gpui::rgb(pal().text_dim))
                        .child(status),
                ),
        )
        .child(
            div()
                .px_2()
                .pb_2()
                .text_size(px(11.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(if located == 0 && pending == 0 {
                    if ws.cloud.show {
                        t("library.map.no_photos_cloud")
                    } else {
                        t("library.map.no_photos")
                    }
                } else {
                    t("library.map.hint")
                }),
        )
        .child(
            div()
                .relative()
                .flex_grow()
                .min_h(px(0.0))
                .overflow_hidden()
                .child(div().absolute().size_full().child(map_element(
                    ws,
                    MapSlot::World,
                    0.0,
                    cx,
                ))),
        );
    if !details.is_empty() {
        let count = details.len();
        let mut strip = div()
            .id("map-photo-strip")
            .flex()
            .gap_2()
            .p_2()
            .overflow_x_scroll();
        for photo in details {
            let selected = map_photo_selected(ws, &photo);
            let preview = map_photo_preview(ws, &photo, 86.0, 62.0, cx);
            let name = photo.name(ws);
            let pick = vec![photo.clone()];
            strip = strip.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(px(98.0))
                    .flex_none()
                    .p_1()
                    .rounded_sm()
                    .border_2()
                    .border_color(gpui::rgb(if selected {
                        pal().select_border
                    } else {
                        pal().cell_edge
                    }))
                    .cursor_pointer()
                    .on_press(cx, move |ws, ev: &chrome::Press, _, cx| {
                        // Picking from the strip keeps the strip:
                        // the marker's photos stay listed.
                        let strip = if ws.cloud.show {
                            None
                        } else {
                            Some(ws.library.map_photos.clone())
                        };
                        let cloud_strip = ws.cloud.map_photos.clone();
                        map_pick(ws, &pick, ev.click_count >= 2, cx);
                        match strip {
                            Some(paths) => ws.library.map_photos = paths,
                            None => ws.cloud.map_photos = cloud_strip,
                        }
                        cx.notify();
                    })
                    .child(preview)
                    .child(div().text_size(px(10.0)).truncate().child(name)),
            );
        }
        view = view
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .pt_2()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .child(tn("library.map.n_at_marker", count as u64)),
                    )
                    .child(map_tool_button(
                        "world-strip-close",
                        t("common.close"),
                        false,
                        |ws, cx| {
                            ws.library.map_photos.clear();
                            ws.cloud.map_photos.clear();
                            cx.notify();
                        },
                        cx,
                    )),
            )
            .child(strip);
    }
    view
}

fn photo_position(ws: &Workspace, path: &PathBuf) -> Option<(f64, f64)> {
    let (lat, lon) = ws.library.positions.get(path).copied().flatten()?;
    super::library_geo::valid_position(lat, lon).then_some((lat, lon))
}

/// Only painted previews claim decoded pixels, just like grid cells.
fn photo_preview(
    ws: &Workspace,
    entry: &super::library::Entry,
    width: f32,
    height: f32,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let thumb = ws.library.thumb(entry);
    let entry = entry.clone();
    let entity = cx.entity();
    div()
        .relative()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .overflow_hidden()
        .bg(gpui::rgb(pal().chrome_bg))
        .child(
            canvas(
                move |bounds, window, cx| {
                    if !bounds.intersects(&window.content_mask().bounds) {
                        return;
                    }
                    entity.update(cx, |ws, cx| {
                        if ws.library.note_visible(&entry) {
                            ws.kick_thumb_loader(cx);
                        }
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(match thumb {
            Some(image) => img(image)
                .size_full()
                .object_fit(gpui::ObjectFit::Contain)
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .text_color(gpui::rgb(pal().text_dim))
                .child(t("common.photo"))
                .into_any_element(),
        })
}

/// Build marker elements during prepaint so their hitboxes and thumbnails
/// use this frame's projection, including during a drag or a resize.
fn prepare_photo_markers(
    ws: &mut Workspace,
    bounds: Bounds<Pixels>,
    cx: &mut Context<Workspace>,
) -> Vec<(Point<Pixels>, gpui::AnyElement)> {
    let (entries, _, _) = map_photos(ws);
    // Marker previews name the thumbnails they need; the loader picks
    // them up alongside the page's.
    ws.cloud.map_wanted.clear();
    let points: Vec<_> = entries
        .iter()
        .enumerate()
        .flat_map(|(i, (_, (lat, lon)))| {
            ws.library
                .world_map
                .marker_copies(*lat, *lon)
                .into_iter()
                .filter_map(move |(x, y)| {
                    let rect = Bounds {
                        origin: point(px(x - 34.0), px(y - 64.0)),
                        size: size(px(68.0), px(70.0)),
                    };
                    rect.intersects(&bounds).then_some((i, x, y))
                })
        })
        .collect();
    let clusters = super::library_geo::cluster_markers(&points);
    let mut markers = Vec::new();
    for (cluster_index, cluster) in clusters.into_iter().enumerate() {
        let (i, x, y) = cluster[0];
        let entry = &entries[i].0;
        let mut seen = FxHashSet::default();
        let photos: Vec<MapPhoto> = cluster
            .iter()
            .map(|(i, _, _)| entries[*i].0.clone())
            .filter(|photo| seen.insert(photo.key()))
            .collect();
        let context_photos = photos.clone();
        let count = photos.len();
        let active = photos.iter().any(|p| map_photo_selected(ws, p));
        if let MapPhoto::Cloud(asset) = entry {
            ws.cloud.map_wanted.insert(asset.id.clone());
        }
        let preview = map_photo_preview(ws, entry, 56.0, 42.0, cx);
        let label = if count > 1 {
            tn("common.n_photos", count as u64)
        } else {
            entry.name(ws)
        };
        let marker = div()
            .id(SharedString::from(format!(
                "map-pin-{}-{cluster_index}",
                entry.key()
            )))
            .flex()
            .flex_col()
            .items_center()
            .w(px(68.0))
            .cursor_pointer()
            .tooltip(crate::ui::tip(label, None))
            .on_press(cx, move |ws, ev: &chrome::Press, _, cx| {
                cx.stop_propagation();
                ws.library.world_map.end_drag();
                map_pick(ws, &photos, count == 1 && ev.click_count >= 2, cx);
                cx.notify();
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    ws.library.world_map.end_drag();
                    map_cluster_context(ws, &context_photos, ev.position);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .relative()
                    .p_1()
                    .rounded_md()
                    .border_2()
                    .border_color(gpui::rgb(if active {
                        pal().select_border
                    } else {
                        0xFFFFFF
                    }))
                    .bg(gpui::rgb(pal().chrome_bg))
                    .child(preview)
                    .children((count > 1).then(|| {
                        Badge::new(count.to_string())
                            .colors(pal().select_border, 0xFFFFFF)
                            .absolute()
                            .right(px(0.0))
                            .bottom(px(0.0))
                    })),
            )
            .child(div().w(px(3.0)).h(px(5.0)).bg(gpui::rgb(0xFFFFFF)))
            .child(
                div()
                    .w(px(10.0))
                    .h(px(10.0))
                    .rounded_full()
                    .border_2()
                    .border_color(gpui::rgb(0xFFFFFF))
                    .bg(gpui::rgb(pal().select_border)),
            )
            .into_any_element();
        markers.push((point(px(x - 34.0), px(y - 64.0)), marker));
    }
    markers
}

/// The grid: folder headers with a rule, then wrapped thumbnails.
fn grid(ws: &mut Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let cell = ws.library.thumb_px;
    let selected: Vec<PathBuf> = ws.library.selected.clone();
    let sections = gallery_sections(ws);
    let scanning = ws.library.scanning;
    let access: chrome::GridAccess = |ws| &mut ws.library.grid;
    let mut column = grid_column("gallery-grid", &ws.library.grid, access, cx);
    if sections.is_empty() {
        // Say why the grid is bare, rather than showing a void: a
        // bucket may simply be empty, a scan may be running, or the
        // watched folders may hold nothing Schist can decode.
        column = column.child(empty_note(
            match ws
                .library
                .bucket_filter
                .and_then(|i| ws.library.buckets.get(i))
            {
                Some(_) if ws.library.search_results.is_some() => {
                    t("library.gallery.empty_bucket_search")
                }
                None if ws.library.search_results.is_some() => t("library.gallery.empty_search"),
                Some(bucket) if bucket.is_smart() => t("library.gallery.empty_smart_bucket"),
                Some(_) => t("library.gallery.empty_bucket"),
                None if ws.library.person_filter.is_some() => t("library.gallery.empty_person"),
                None if scanning => t("library.gallery.scanning"),
                None => t("library.gallery.empty"),
            },
        ));
    }
    // Virtualisation: only rows near the viewport build real cells —
    // a cell is ~20 elements with listeners, and a big library built
    // every one of them each frame, which is what "a bit laggy" was.
    // Rows are exact (uniform cells); header heights are an estimate,
    // and the viewport of margin either side absorbs the drift. The
    // lead-selected row always builds, so its bounds keep feeding the
    // keep-on-screen scroll even when it is far away.
    const HEADER_ESTIMATE: f32 = 41.0;
    let lead = ws.library.lead_selected().cloned();
    let columns = ws.library.grid.columns(cell);
    let view_h = f32::from(ws.library.grid.bounds.size.height);
    // The first frame has no recorded viewport yet: build everything
    // once, and virtualise from the second frame on.
    let (win_top, win_bottom) = if view_h > 0.0 {
        let scroll_y = -f32::from(ws.library.grid.handle.offset().y);
        (scroll_y - view_h, scroll_y + 2.0 * view_h)
    } else {
        (f32::MIN, f32::MAX)
    };
    let mut content_y = 8.0; // the column's p_2 top padding
    for (title, subtitle, entries) in sections {
        let detail = if subtitle.is_empty() {
            chrome::photo_count(entries.len())
        } else {
            tf!("library.group.detail", detail = subtitle, n = entries.len())
        };
        column = column.child(section_header(title, detail));
        content_y += HEADER_ESTIMATE;
        let mut body = div().flex().flex_col();
        // Consecutive off-screen rows collapse into one spacer, so a
        // scrolled-away month costs a single empty div.
        let mut hidden = 0.0f32;
        for row_entries in entries.chunks(columns) {
            let row_top = content_y;
            content_y += cell + 8.0;
            let near = row_top <= win_bottom && row_top + cell >= win_top;
            let holds_lead = lead
                .as_ref()
                .is_some_and(|l| row_entries.iter().any(|e| &e.path == l));
            if !near && !holds_lead {
                hidden += cell + 8.0;
                continue;
            }
            if hidden > 0.0 {
                body = body.child(div().h(px(hidden)));
                hidden = 0.0;
            }
            let mut row = div().flex().flex_row().gap_2().mb_2();
            for entry in row_entries {
                row = row.child(cell_element(ws, entry.clone(), cell, &selected, cx));
            }
            body = body.child(row);
        }
        if hidden > 0.0 {
            body = body.child(div().h(px(hidden)));
        }
        column = column.child(body);
    }
    grid_frame(column, &ws.library.grid, access, cx)
}

fn cell_element(
    ws: &mut Workspace,
    entry: super::library::Entry,
    cell: f32,
    selected: &[PathBuf],
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    use super::library::{GalleryContext, GalleryDrag};
    let thumb = ws.library.thumb(&entry);
    let failed = ws.library.thumb_failed(&entry.path);
    // The drag ghost shows the square being carried, so it wants the
    // same picture the cell shows.
    let ghost_thumb = thumb.clone();
    let drag_entity = cx.entity();
    let probe_entity = cx.entity();
    let probe_entry = entry.clone();
    let is_selected = selected.iter().any(|p| p == &entry.path);
    let is_lead = selected.last() == Some(&entry.path);
    let click_path = entry.path.clone();
    let context_path = entry.path.clone();
    let drag_path = entry.path.clone();
    // Dragging carries the whole selection when the pressed cell is in
    // it, and just the pressed cell otherwise.
    let drag_paths: Vec<PathBuf> = if is_selected {
        selected.to_vec()
    } else {
        vec![entry.path.clone()]
    };
    cell_frame(
        SharedString::from(format!("cell-{}", entry.path.display())),
        cell,
        is_selected,
        thumb,
        failed,
        entry.edited,
    )
    .children(super::library_culling::badge(
        ws.library.culling_of(&entry.path),
    ))
    .children(ws.library.variant_names.get(&entry.path).map(|name| {
        div()
            .absolute()
            .top_1()
            .left_1()
            .right_1()
            .truncate()
            .px_1()
            .bg(gpui::rgba(0x000000BB))
            .text_color(gpui::rgb(0xFFFFFF))
            .text_size(px(11.0))
            .child(name.clone())
    }))
    .children(schist_gallery::is_video(&entry.path).then(|| {
        div()
            .absolute()
            .top_1()
            .left_1()
            .px_1()
            .bg(gpui::rgba(0x000000BB))
            .text_color(gpui::rgb(0xFFFFFF))
            .text_size(px(11.0))
            .child(t("video.badge"))
    }))
    // The visibility probe: at paint time it knows the cell's real
    // rectangle, and a cell within a viewport's height of the
    // screen is what queues its decode and stamps its thumbnail in
    // use. Building the element (this function) must stay free —
    // the whole grid builds every frame.
    .child(
        canvas(
            move |bounds, _window, cx| {
                probe_entity.update(cx, |ws, cx| {
                    // One viewport of margin either side, so
                    // scrolling meets thumbnails, not placeholders.
                    let mut near = ws.library.grid.bounds;
                    near.origin.y -= near.size.height;
                    near.size.height *= 3.0;
                    if near.intersects(&bounds) && ws.library.note_visible(&probe_entry) {
                        ws.kick_thumb_loader(cx);
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full(),
    )
    .on_drag(
        GalleryDrag { paths: drag_paths },
        move |drag, _offset, _window, cx| {
            // What the drag carries, in case it leaves the window
            // and the platform's own drag-and-drop takes it on.
            let carried = drag.paths.clone();
            drag_entity.update(cx, |ws, _| ws.library.dragging = Some(carried));
            let label = if drag.paths.len() == 1 {
                drag_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| tn("common.n_photos", 1))
            } else {
                tn("common.n_photos", drag.paths.len() as u64)
            };
            let thumb = ghost_thumb.clone();
            let count = drag.paths.len();
            cx.new(|_| DragGhost {
                label,
                thumb,
                count,
                size: cell,
            })
        },
    )
    .on_press(cx, move |ws, ev: &chrome::Press, _w, cx| {
        let path = click_path.clone();
        if ev.modifiers.platform || ev.modifiers.control {
            // ⌘-click: in or out, keeping the rest.
            ws.library.toggle_selected(path);
        } else if ev.modifiers.shift {
            ws.gallery_select_range_to(path);
        } else if ev.click_count >= 2 {
            ws.library.select_single(path.clone());
            ws.open_from_gallery(path, cx);
        } else if !ws.library.is_selected(&click_path) {
            // A plain press on an unselected photo selects it —
            // and on a selected one keeps the selection, so a
            // drag can carry the lot.
            ws.library.select_single(path);
        }
        ws.library.context = None;
        cx.notify();
    })
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |ws, ev: &MouseDownEvent, _w, cx| {
            // Right-click acts on the selection when it lands in
            // it, on this photo alone otherwise.
            if !ws.library.is_selected(&context_path) {
                ws.library.select_single(context_path.clone());
            }
            ws.library.context = Some((ev.position, GalleryContext::Photo(context_path.clone())));
            ws.cloud.context = None;
            cx.notify();
        }),
    )
    .children(is_lead.then(|| lead_probe(|ws| &mut ws.library.grid, cx)))
}

/// What the tray says about the local gallery: the lead photo's name
/// and Edit button, the selection size, the content filter's toll.
pub(super) fn tray_info(ws: &Workspace) -> TrayInfo {
    let selected = ws
        .library
        .comparison
        .as_ref()
        .and_then(|c| ws.library.entry_of(&c.paths[c.active]))
        .or_else(|| ws.library.selected_entry())
        .cloned();
    let name = selected.as_ref().map(|e| {
        ws.library
            .variant_names
            .get(&e.path)
            .cloned()
            .unwrap_or_else(|| {
                e.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
    });
    let mut notes = Vec::new();
    if selected.as_ref().is_some_and(|e| e.edited) {
        notes.push(t("library.tray.edited_note").to_string());
    }
    let hidden = if ws.view.gallery_hide_nsfw {
        ws.library.flagged_count()
    } else {
        0
    };
    if hidden > 0 {
        notes.push(tn("library.tray.n_hidden", hidden as u64));
    }
    TrayInfo {
        edit: selected
            .clone()
            .filter(|entry| !schist_gallery::is_video(&entry.path))
            .map(|entry| {
                let open = entry.path.clone();
                Box::new(
                    move |ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>| {
                        ws.open_from_gallery(open.clone(), cx)
                    },
                )
                    as Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>
            }),
        extra: selected.map(|entry| {
            (
                t("library.tray.view"),
                Box::new(
                    move |ws: &mut Workspace, _w: &mut Window, cx: &mut Context<Workspace>| {
                        ws.open_viewer(entry.path.clone(), cx)
                    },
                ) as chrome::TrayAction,
            )
        }),
        name,
        selected: ws.library.selected.len(),
        notes,
        count: chrome::photo_count(ws.gallery_flat_order().len()),
    }
}

/// The camera picker. Several mounted cameras ask which one; none says
/// so and offers a rescan, because Import… must always answer the click.
pub(crate) fn camera_import_dialog(
    sources: &[ImportSource],
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    if sources.is_empty() {
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.0))
                    .child(t("library.import.no_cameras")),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(gpui::rgb(crate::ui::palette().text_dim))
                    .child(t("library.import.no_cameras_help")),
            );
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
                t("library.import.scan_again"),
                true,
                |ws, _w, cx| {
                    ws.close_modal(cx);
                    ws.gallery_rescan_cameras(cx);
                },
                cx,
            ));
        return crate::ui::modal_frame(t("library.import.title"), 420.0, body, actions);
    }
    let mut body = div().flex().flex_col().gap_1().child(
        div()
            .text_size(px(12.0))
            .child(t("library.import.pick_source")),
    );
    for (i, source) in sources.iter().enumerate() {
        let pick = source.clone();
        let label = super::library::source_label(source);
        let detail = match source {
            ImportSource::Volume(path) => path.display().to_string(),
            ImportSource::Device { .. } => t("library.import.via_image_capture").to_string(),
        };
        body = body.child(
            ListItem::new(("camera-source", i))
                .justify_between()
                .h(px(26.0))
                .rounded_sm()
                .on_click(cx.listener(move |ws, _e, _w, cx| {
                    ws.close_modal(cx);
                    // On to the options: the map, the destination.
                    ws.open_modal(
                        Modal::CameraImportOptions {
                            source: pick.clone(),
                        },
                        cx,
                    );
                }))
                .child(label)
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(gpui::rgb(crate::ui::palette().text_dim))
                        .child(detail),
                ),
        );
    }
    let actions = div().flex().flex_row().gap_2().child(crate::ui::button(
        t("common.cancel"),
        false,
        |ws, _w, cx| ws.close_modal(cx),
        cx,
    ));
    crate::ui::modal_frame(t("library.import.title"), 420.0, body, actions)
}

/// Import options for one camera: a navigable OpenStreetMap view.
/// Drag pans, the wheel zooms about the pointer, Shift-drag (or the
/// Draw button) sets the boundary, and the preset chips jump to known
/// cities — every one of which can then be panned away from or redrawn.
/// The shared boundary editor: preset chips, the navigable map, and
/// the draw/clear/zoom tools under it. The import dialog and the map
/// filter both edit the same drawn boundary through this.
fn boundary_editor(ws: &mut Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    use super::library_geo::PLACES;
    let selection = ws.library.map.selection;
    let selection_name = ws.library.map.selection_name.clone();
    let draw_mode = ws.library.map.draw_mode;
    let zoom = ws.library.map.zoom;

    // Preset chips: jump the map there and make that box the boundary.
    let mut chips = div().flex().flex_row().flex_wrap().gap_1();
    for place in PLACES {
        let active = selection_name.as_deref() == Some(place.name);
        chips = chips.child(Chip::new(place.name, place.name).selected(active).on_click(
            cx.listener(move |ws, _e, _w, cx| {
                ws.library.map.jump_to(place.name, place.bounds);
                cx.notify();
            }),
        ));
    }

    let mut tools = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(map_tool_button(
            "map-draw",
            if draw_mode {
                t("library.map.drawing")
            } else {
                t("library.map.draw_area")
            },
            draw_mode,
            |ws, cx| {
                ws.library.map.draw_mode = !ws.library.map.draw_mode;
                cx.notify();
            },
            cx,
        ));
    if selection.is_some() {
        tools = tools.child(map_tool_button(
            "map-clear",
            t("library.map.clear_boundary"),
            false,
            |ws, cx| {
                ws.library.map.clear_selection();
                cx.notify();
            },
            cx,
        ));
    }
    tools = tools
        .child(
            div()
                .text_size(px(10.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .truncate()
                .child(t("library.map.editor_hint")),
        )
        .child(div().flex_grow())
        .child(map_tool_button(
            "map-zoom-out",
            "−",
            false,
            |ws, cx| {
                ws.library.map.zoom_center(-1);
                cx.notify();
            },
            cx,
        ))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(format!("z{zoom}")),
        )
        .child(map_tool_button(
            "map-zoom-in",
            "+",
            false,
            |ws, cx| {
                ws.library.map.zoom_center(1);
                cx.notify();
            },
            cx,
        ));

    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(chips)
        .child(map_element(
            ws,
            super::library_geo::MapSlot::Gallery,
            300.0,
            cx,
        ))
        .child(tools)
}

pub(crate) fn camera_import_options_dialog(
    ws: &mut Workspace,
    source: ImportSource,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let label = super::library::source_label(&source);
    let selection = ws.library.map.selection;
    let selection_name = ws.library.map.selection_name.clone();
    let summary = match (&selection, &selection_name) {
        (Some(_), Some(name)) => tf!("library.import.boundary_named", name = name),
        (Some(b), None) => tf!(
            "library.import.boundary_drawn",
            south = format!("{:.3}", b.south),
            west = format!("{:.3}", b.west),
            north = format!("{:.3}", b.north),
            east = format!("{:.3}", b.east)
        ),
        (None, _) => t("library.import.no_boundary").to_string(),
    };
    let dest_name = match (&selection, &selection_name) {
        (Some(_), Some(name)) => name.clone(),
        (Some(_), None) => t("library.import.selected_area").to_string(),
        (None, _) => label.clone(),
    };
    let destination = match &ws.library.import_cloud {
        Some(target) => target.label(&ws.cloud),
        None => tf!("library.import.destination", name = dest_name),
    };

    let body = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(boundary_editor(ws, cx))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(summary),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(destination),
        );

    let area = selection.map(|b| {
        (
            b,
            selection_name.unwrap_or_else(|| t("library.import.selected_area").to_string()),
        )
    });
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
            t("common.import"),
            true,
            move |ws, _w, cx| {
                ws.close_modal(cx);
                ws.import_camera(source.clone(), area.clone(), cx);
            },
            cx,
        ));
    crate::ui::modal_frame(
        tf!("library.import.from", name = label),
        580.0,
        body,
        actions,
    )
}

/// The small buttons around a map. Explicitly identified, because the
/// world map's zoom controls and the map filter's can be on screen at
/// once and wear the same labels.
fn map_tool_button(
    id: &'static str,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    // The kit's secondary fill is the editor palette's button_bg /
    // button_hover, and `active` lights it in the accent — what this
    // drew by hand before.
    Button::new(id, label)
        .active(active)
        .h(px(20.0))
        .px_2()
        .text_size(px(11.0))
        .on_click(cx.listener(move |ws, _e, _w, cx| on_click(ws, cx)))
}

/// The navigable map itself: tiles painted like the document canvas —
/// one quad each, laid out in prepaint — with the boundary over them.
/// The map, for whichever slot: tiles, panning, zoom, the drawn
/// boundary, and the markers. Shared by the gallery's import and map
/// filter and the editor's info panel.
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
    slot: super::library_geo::MapSlot,
    height: f32,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let entity = cx.entity();
    let draw_mode = ws.map_mut(slot).draw_mode;
    div()
        .id(match slot {
            super::library_geo::MapSlot::Gallery => "gallery-map",
            super::library_geo::MapSlot::World => "world-map",
            super::library_geo::MapSlot::Info => "info-map",
            super::library_geo::MapSlot::Geotag => "geotag-map",
        })
        .relative()
        .w_full()
        .when(slot == super::library_geo::MapSlot::World, |el| el.h_full())
        .when(slot != super::library_geo::MapSlot::World, |el| {
            el.h(px(height))
        })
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
                // The world view and the geotag preview have no boundary.
                let drawing = !matches!(
                    slot,
                    super::library_geo::MapSlot::World | super::library_geo::MapSlot::Geotag
                ) && (ev.modifiers.shift || map.draw_mode);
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
                    let scale = window.scale_factor();
                    let (paint, markers) = entity.update(cx, |ws, cx| {
                        let paint = ws.prepare_map_paint(slot, bounds, scale);
                        // Whatever this frame queued starts fetching.
                        ws.kick_map_tiles(slot, cx);
                        let markers = if slot == super::library_geo::MapSlot::World {
                            prepare_photo_markers(ws, bounds, cx)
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
                      (paint, mut markers): (
                    super::library_geo::MapPaint,
                    Vec<gpui::AnyElement>,
                ),
                      window,
                      cx| {
                    if slot == super::library_geo::MapSlot::World {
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
                        let gutter_x =
                            rect.size.width * (super::library_geo::TILE_GUTTER as f32 / 256.0);
                        let gutter_y =
                            rect.size.height * (super::library_geo::TILE_GUTTER as f32 / 256.0);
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

/// A device import failed: what happened, what to do about it, and a
/// Try Again that keeps the source and the drawn boundary.
pub(crate) fn camera_import_failed_dialog(
    source: ImportSource,
    area: Option<(crate::workspace::GeoBounds, String)>,
    message: String,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let label = super::library::source_label(&source);
    let body = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().text_size(px(12.0)).child(message))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(t("library.import.locked_help")),
        );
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
            t("library.import.try_again"),
            true,
            move |ws, _w, cx| {
                ws.close_modal(cx);
                ws.import_camera(source.clone(), area.clone(), cx);
            },
            cx,
        ));
    crate::ui::modal_frame(
        tf!("library.import.from", name = label),
        420.0,
        body,
        actions,
    )
}

/// The gallery's map filter: draw where, Apply, and the grid shows
/// only photos taken there — with the loud banner in the top strip
/// saying so until it is turned off.
pub(crate) fn map_filter_dialog(
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let selection = ws.library.map.selection;
    let filtering = if ws.cloud.show {
        ws.cloud.query.filters.bounds.is_some()
    } else {
        ws.library.map_filter.is_some()
    };
    let status = match (&selection, &ws.library.map.selection_name) {
        (Some(_), Some(name)) => tf!("library.map_filter.apply_named", name = name),
        (Some(b), None) => tf!(
            "library.map_filter.apply_drawn",
            south = format!("{:.3}", b.south),
            west = format!("{:.3}", b.west),
            north = format!("{:.3}", b.north),
            east = format!("{:.3}", b.east)
        ),
        (None, _) => t("library.map_filter.draw_first").to_string(),
    };
    let body = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(boundary_editor(ws, cx))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(status),
        );
    let mut actions = div().flex().flex_row().gap_2();
    if filtering {
        actions = actions.child(crate::ui::button(
            t("library.map_filter.turn_off"),
            false,
            |ws, _w, cx| {
                ws.clear_map_filter(cx);
                ws.close_modal(cx);
            },
            cx,
        ));
    }
    actions = actions
        .child(crate::ui::button(
            t("common.cancel"),
            false,
            |ws, _w, cx| ws.close_modal(cx),
            cx,
        ))
        .child(crate::ui::button(
            t("common.apply"),
            true,
            |ws, _w, cx| ws.apply_map_filter(cx),
            cx,
        ));
    crate::ui::modal_frame(t("library.map_filter.title"), 580.0, body, actions)
}

/// The two models photo search runs on, offered together: neither is
/// any use without the other, so the gallery asks once.
pub(crate) const SEARCH_MODELS: [&str; 2] = ["embed-image", "embed-text"];

/// Whether either Search model is being fetched right now.
fn search_models_downloading(ws: &Workspace) -> bool {
    ws.model_downloads
        .iter()
        .any(|d| SEARCH_MODELS.contains(&d.id))
}

fn search_model_link(id: &'static str, label: &'static str, url: &'static str) -> Link {
    Link::new(id, label).url(url)
}

/// The licences behind photo search, and the button that accepts them.
/// One dialog for both models: they are downloaded as a pair.
pub(crate) fn search_models_dialog(cx: &mut Context<Workspace>) -> impl IntoElement {
    let specs: Vec<&'static schist_neural::ModelSpec> = SEARCH_MODELS
        .iter()
        .filter_map(|id| schist_neural::spec(id))
        .collect();
    let total: usize = specs.iter().map(|s| s.bytes).sum();
    let mut body = div().flex().flex_col().gap_2().w_full().child(
        div()
            .text_size(px(12.0))
            .text_color(gpui::rgb(crate::ui::palette().text))
            .child(t("library.search_models.intro")),
    );
    for spec in &specs {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .child(div().text_size(px(12.0)).child(SharedString::from(tf!(
                    "library.search_models.model_size",
                    name = spec.name,
                    mb = format!("{:.0}", spec.bytes as f64 / (1 << 20) as f64)
                )))),
        );
    }
    body = body.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .text_size(px(11.0))
            .text_color(gpui::rgb(crate::ui::palette().text_dim))
            .child(search_model_link(
                "mobileclip-source",
                t("library.search_models.by_apple"),
                "https://github.com/apple/ml-mobileclip",
            ))
            .child("\u{b7}")
            .child(search_model_link(
                "mobileclip-export",
                t("library.search_models.export"),
                "https://huggingface.co/Xenova/mobileclip_s0",
            ))
            .child("\u{b7}")
            .child(search_model_link(
                "mobileclip-license",
                t("library.search_models.license"),
                "https://github.com/apple/ml-mobileclip/blob/main/LICENSE",
            )),
    );
    body = body.child(
        div()
            .pt_1()
            .text_size(px(11.0))
            .text_color(gpui::rgb(crate::ui::palette().text_dim))
            .child(SharedString::from(tf!(
                "library.search_models.download_note",
                mb = format!("{:.0}", total as f64 / (1 << 20) as f64)
            ))),
    );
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
            t("library.search_models.agree"),
            true,
            |ws, _w, cx| {
                for id in SEARCH_MODELS {
                    if !schist_neural::installed(id) {
                        ws.download_model(id, cx);
                    }
                }
                ws.close_modal(cx);
            },
            cx,
        ));
    crate::ui::modal_frame(t("library.search_models.title"), 500.0, body, actions)
}

/// One text field of the bucket dialog: the layer-name pattern, with a
/// dimmed placeholder while nothing is typed.
pub(super) fn bucket_field(
    id: &'static str,
    value: String,
    placeholder: String,
    ws: &Workspace,
    cx: &mut Context<Workspace>,
) -> TextInput {
    let focused = ws.focused_field == Some(id);
    let typed = if focused && !ws.field_buffer.is_empty() {
        ws.field_buffer.clone()
    } else {
        value
    };
    // The caret belongs to what was typed, never to the placeholder —
    // "Bucket 1|" in full text colour read as an already-filled field.
    // While the field is empty the caret sits alone at the start, the
    // placeholder ghosted behind it, the way every real input does it.
    // It blinks, and the arrow keys move it.
    let cursor = if ws.field_buffer.is_empty() {
        typed.len()
    } else {
        ws.field_cursor.min(typed.len())
    };
    TextInput::new(id, typed.clone())
        .cursor(cursor)
        .selection(ws.field_selection())
        .active(focused)
        .caret_on(ws.caret_on())
        .placeholder(placeholder)
        .w(px(360.0))
        .on_focus(
            cx.listener(move |ws, press: &crate::ui::TextPress, _w, cx| {
                if ws.focused_field != Some(id) {
                    ws.commit_focused_field();
                }
                ws.press_field(id, typed.clone(), press);
                cx.notify();
            }),
        )
        .on_select_to(cx.listener(move |ws, offset: &usize, _w, cx| {
            ws.drag_field(id, *offset);
            cx.notify();
        }))
}

/// Create or edit a bucket: its name, and the optional smart rule —
/// a search query, an area drawn on the map, or both — that keeps it
/// filling itself as photos are indexed and imported.
pub(crate) struct BucketDialogText {
    pub name: String,
    pub query: String,
    pub exclude_query: String,
}

pub(crate) fn bucket_name_dialog(
    ws: &mut Workspace,
    text: BucketDialogText,
    photos: usize,
    editing: Option<usize>,
    cloud: bool,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let BucketDialogText {
        name,
        query,
        exclude_query,
    } = text;
    // The same dialog serves a Schist Cloud bucket: the name and the
    // rule (search text, drawn area) go to the provider instead.
    let cloud_target = cloud
        .then_some(ws.cloud.form_target.as_ref())
        .flatten()
        .and_then(|(id, _)| ws.cloud.buckets.iter().find(|b| &b.id == id))
        .cloned();
    let is_edit = editing.is_some() || cloud_target.is_some();
    let exclude_nsfw = matches!(
        ws.modal,
        Some(Modal::BucketName {
            exclude_nsfw: true,
            ..
        })
    );
    let name_fallback = if cloud {
        match &cloud_target {
            Some(bucket) => bucket.name.clone(),
            None => tf!(
                "library.bucket.default_name",
                n = ws.cloud.buckets.len() + 1
            ),
        }
    } else {
        match editing.and_then(|i| ws.library.buckets.get(i)) {
            Some(bucket) => bucket.name.clone(),
            None => tf!(
                "library.bucket.default_name",
                n = ws.library.buckets.len() + 1
            ),
        }
    };
    let name_field = bucket_field("bucket-name", name, name_fallback, ws, cx);
    let query_field = bucket_field(
        "bucket-query",
        query.clone(),
        t("library.bucket.query_placeholder").to_string(),
        ws,
        cx,
    );
    let exclude_query_field = (!cloud).then(|| {
        bucket_field(
            "bucket-exclude-query",
            exclude_query.clone(),
            t("library.bucket.query_placeholder").to_string(),
            ws,
            cx,
        )
    });
    // What the rule adds up to right now, so nothing is set silently —
    // the map keeps its boundary between dialogs by design, and this
    // line is where a leftover one gets noticed.
    let area_name = ws.library.map.selection.map(|_| {
        ws.library
            .map
            .selection_name
            .clone()
            .unwrap_or_else(|| t("library.bucket.the_drawn_area").to_string())
    });
    let live_query = if ws.focused_field == Some("bucket-query") && !ws.field_buffer.is_empty() {
        ws.field_buffer.clone()
    } else {
        query
    };
    let live_exclude_query =
        if ws.focused_field == Some("bucket-exclude-query") && !ws.field_buffer.is_empty() {
            ws.field_buffer.clone()
        } else {
            exclude_query
        };
    let rule_line = match (live_query.trim(), live_exclude_query.trim(), &area_name) {
        ("", "", None) => t("library.bucket.rule_none").to_string(),
        (q, "", None) => tf!("library.bucket.rule_query", query = q),
        ("", "", Some(area)) => tf!("library.bucket.rule_area", area = area),
        (q, "", Some(area)) => tf!("library.bucket.rule_query_area", query = q, area = area),
        (include, exclude, area) => {
            let mut parts = Vec::new();
            if !include.is_empty() {
                parts.push(format!(
                    "+ {}",
                    tf!("library.bucket.rule_matches", query = include)
                ));
            }
            if !exclude.is_empty() {
                parts.push(format!(
                    "− {}",
                    tf!("library.bucket.rule_matches", query = exclude)
                ));
            }
            if let Some(area) = area {
                parts.push(tf!("library.bucket.rule_taken_in", name = area));
            }
            parts.join(" · ")
        }
    };
    let mut body = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(crate::ui::field_row(t("common.name"), name_field))
        .child(crate::ui::field_row(t("common.search"), query_field))
        .children(exclude_query_field.map(|field| crate::ui::field_row(t("common.hide"), field)))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(t("library.bucket.area_help")),
        )
        .child(crate::ui::checkbox(
            t("dialog.prefs.hide_flagged"),
            exclude_nsfw,
            |ws, cx| {
                ws.update_modal(|modal| {
                    if let Modal::BucketName { exclude_nsfw, .. } = modal {
                        *exclude_nsfw = !*exclude_nsfw;
                    }
                });
                cx.notify();
            },
            cx,
        ))
        .child(boundary_editor(ws, cx))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(rule_line),
        );
    if photos > 0 {
        body = body.child(
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(crate::ui::palette().text_dim))
                .child(tn("library.bucket.starts_with", photos as u64)),
        );
    }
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
            if is_edit {
                t("common.save")
            } else {
                t("library.bucket.create")
            },
            true,
            |ws, _w, cx| {
                ws.commit_focused_field();
                let Some(Modal::BucketName {
                    name,
                    query,
                    exclude_query,
                    photos,
                    editing,
                    cloud,
                    exclude_nsfw,
                }) = ws.modal.clone()
                else {
                    return;
                };
                let query = {
                    let q = query.trim();
                    (!q.is_empty()).then(|| q.to_string())
                };
                let exclude_query = {
                    let q = exclude_query.trim();
                    (!q.is_empty()).then(|| q.to_string())
                };
                let area = ws.library.map.selection.map(|bounds| {
                    (
                        bounds,
                        ws.library
                            .map
                            .selection_name
                            .clone()
                            .unwrap_or_else(|| t("library.import.selected_area").to_string()),
                    )
                });
                if cloud {
                    let bounds = area.map(|(b, _)| schist_cloud::Bounds {
                        south: b.south,
                        north: b.north,
                        west: b.west,
                        east: b.east,
                    });
                    ws.cloud_save_bucket(name, query, bounds, exclude_nsfw);
                    ws.close_modal(cx);
                    return;
                }
                let index = match editing {
                    Some(index) => index,
                    None => ws.library.add_bucket(name.clone()),
                };
                ws.library
                    .configure_bucket(index, name, query, exclude_query, area, exclude_nsfw);
                if !photos.is_empty() {
                    ws.library.add_to_bucket(index, &photos);
                }
                ws.close_modal(cx);
            },
            cx,
        ));
    let title = match (cloud, is_edit) {
        (true, true) => t("library.bucket.edit_cloud_title"),
        (true, false) => t("library.bucket.new_cloud_title"),
        (false, true) => t("library.bucket.edit_title"),
        (false, false) => t("library.bucket.new_title"),
    };
    crate::ui::modal_frame(title, 580.0, body, actions)
}

/// The gallery's right-click menu: on a photo it acts on the whole
/// selection, on a map marker it acts on that marker's captured members,
/// and on a bucket it acts on the bucket.
fn gallery_context_menu(
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Option<gpui::AnyElement> {
    use super::library::GalleryContext;
    let (position, target) = ws.library.context.clone()?;
    /// What a menu row does when clicked.
    type RowAction = std::rc::Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    let row = |label: String,
               rows: &mut Vec<gpui::AnyElement>,
               cx: &mut Context<Workspace>,
               act: RowAction| {
        rows.push(
            MenuItem::new(("gallery-menu-row", rows.len()), label)
                .on_click(cx.listener(move |ws, _e, window, cx| {
                    ws.library.context = None;
                    act(ws, window, cx);
                    cx.notify();
                }))
                .into_any_element(),
        );
    };
    let sep = |rows: &mut Vec<gpui::AnyElement>| {
        rows.push(menu_separator().into_any_element());
    };
    match target {
        GalleryContext::MapCluster(photos) => {
            rows.push(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(11.0))
                    .text_color(gpui::rgb(crate::ui::palette().text_dim))
                    .child(tn("library.map.n_in_marker", photos.len() as u64))
                    .into_any_element(),
            );
            for (i, bucket) in ws.library.buckets.iter().enumerate() {
                let add = photos.clone();
                row(
                    tf!("library.menu.add_all_to", name = bucket.name),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, _cx| {
                        ws.library.add_to_bucket(i, &add);
                    }),
                );
            }
            row(
                t("library.menu.add_all_to_new_bucket").into(),
                &mut rows,
                cx,
                std::rc::Rc::new(move |ws, _w, cx| {
                    // This bucket starts with the clicked photos. An old
                    // import/filter boundary must not add a smart rule.
                    ws.library.map.clear_selection();
                    ws.gallery_new_bucket(photos.clone(), cx);
                }),
            );
        }
        GalleryContext::Photo(path) => {
            // The right-click handler put this photo in the selection,
            // so the selection is what every action takes.
            let acting = ws.library.selected.clone();
            let n = acting.len();
            if acting.iter().any(|p| !schist_gallery::is_video(p)) {
                let photos = acting.clone();
                row(
                    t("printing.layout_title").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _, cx| ws.open_printing(photos.clone(), cx)),
                );
            }
            if acting.iter().any(|p| !schist_gallery::is_video(p)) {
                let photos = acting.clone();
                row(
                    t("metadata.title").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| ws.open_metadata_editor(photos.clone(), cx)),
                );
                let photos = acting.clone();
                row(
                    t("library.geotag.menu").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| ws.open_geotag(photos.clone(), cx)),
                );
            }

            if n == 1 && !schist_gallery::is_video(&path) {
                let copy = path.clone();
                row(
                    t("variants.create").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _, cx| ws.variant_prompt(copy.clone(), false, cx)),
                );
                if schist_gallery::variants::original(&path).is_some() {
                    let rename = path.clone();
                    row(
                        t("variants.rename").into(),
                        &mut rows,
                        cx,
                        std::rc::Rc::new(move |ws, _, cx| {
                            ws.variant_prompt(rename.clone(), true, cx)
                        }),
                    );
                    if !ws.library.edit_backings.values().any(|p| p == &path) {
                        let delete = path.clone();
                        row(
                            t("variants.delete").into(),
                            &mut rows,
                            cx,
                            std::rc::Rc::new(move |ws, _, cx| {
                                ws.variant_delete(delete.clone(), cx)
                            }),
                        );
                    }
                }
            }

            if !schist_gallery::is_video(&path) {
                let original = path.clone();
                row(
                    t("versions.open").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_version_history(original.clone(), cx);
                    }),
                );
            }

            if n > 1 && acting.iter().any(|p| !schist_gallery::is_video(p)) {
                let open: Vec<_> = acting
                    .iter()
                    .filter(|p| !schist_gallery::is_video(p))
                    .cloned()
                    .collect();
                let opening = open.len().min(super::DROP_OPEN_CAP);
                row(
                    tf!("library.menu.edit_n_in_tabs", n = opening),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_photos_in_tabs(open.clone(), cx);
                    }),
                );
            } else {
                let open = path.clone();
                row(
                    t(if schist_gallery::is_video(&path) {
                        "video.view"
                    } else {
                        "common.edit"
                    })
                    .into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_from_gallery(open.clone(), cx);
                    }),
                );
                let view = path.clone();
                row(
                    t(if schist_gallery::is_video(&path) {
                        "video.edit_frame"
                    } else {
                        "library.menu.view_name_people"
                    })
                    .into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_viewer(view.clone(), cx);
                    }),
                );
            }
            {
                // Several selected: just those. One: everything on show,
                // starting here.
                let from = path.clone();
                row(
                    if n > 1 {
                        tn("slideshow.play_selected", n as u64)
                    } else {
                        t("slideshow.play_from_here").into()
                    },
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        let (photos, start) = ws.slideshow_sources();
                        let start = if photos.len() > 1 && ws.library.selected.len() > 1 {
                            start
                        } else {
                            photos.iter().position(|p| *p == from).unwrap_or(start)
                        };
                        ws.open_slideshow_dialog(photos, start, cx);
                    }),
                );
            }
            {
                let reveal = path.clone();
                row(
                    t("library.menu.reveal").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |_ws, _w, _cx| {
                        super::library_ops::reveal_in_file_manager(&reveal);
                    }),
                );
            }
            sep(&mut rows);
            for (i, bucket) in ws.library.buckets.iter().enumerate() {
                let add = acting.clone();
                row(
                    tf!("library.menu.add_to", name = bucket.name),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, _cx| {
                        ws.library.add_to_bucket(i, &add);
                    }),
                );
            }
            {
                let add = acting.clone();
                row(
                    t("library.menu.add_to_new_bucket").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.gallery_new_bucket(add.clone(), cx);
                    }),
                );
            }
            // Only hand-added photos can be removed — a smart rule's
            // match would just come back on the next pass.
            let removable = ws.library.bucket_filter.filter(|&b| {
                ws.library
                    .buckets
                    .get(b)
                    .is_some_and(|bucket| bucket.photos.contains(&path))
            });
            if let Some(bucket) = removable {
                let drop_path = path.clone();
                row(
                    t("library.menu.remove_from_bucket").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, _cx| {
                        ws.library.remove_from_bucket(bucket, &drop_path);
                    }),
                );
            }
            sep(&mut rows);
            // With the content filter on, flagged photos stay out of the
            // archive; the row counts what would actually go.
            let (zip, _held) = ws
                .library
                .zip_candidates(acting.clone(), ws.view.gallery_hide_nsfw);
            if n > 1 && zip.is_empty() {
                // Every one of them is held back: no archive to offer.
            } else if n > 1 {
                // Several photos leave as an archive.
                row(
                    tf!("library.menu.save_n_as_zip", n = zip.len()),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, window, cx| {
                        ws.save_photos_zip(zip.clone(), "photos.zip".into(), window, cx);
                    }),
                );
            } else if !schist_gallery::is_video(&path) {
                // One photo leaves as an image: its edit, in a chosen
                // format, at a chosen size.
                let one = path.clone();
                row(
                    t("library.menu.save_image_as").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_save_image_as(one.clone(), cx);
                    }),
                );
            }
            if acting.iter().any(|p| !schist_gallery::is_video(p)) {
                // Turn, upscale, colour — one recipe over the images.
                let batch: Vec<_> = acting
                    .iter()
                    .filter(|p| !schist_gallery::is_video(p))
                    .cloned()
                    .collect();
                let label = if n > 1 {
                    tf!("library.menu.process_n", n = batch.len())
                } else {
                    t("library.menu.process").to_string()
                };
                row(
                    label,
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_batch_process(batch.clone(), cx);
                    }),
                );
            }
            sep(&mut rows);
            {
                let moving = acting.clone();
                let label = if n > 1 {
                    tf!("library.menu.move_n_to_folder", n = n)
                } else {
                    t("library.menu.move_to_folder").to_string()
                };
                row(
                    label,
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, window, cx| {
                        ws.move_photos_prompt(moving.clone(), window, cx);
                    }),
                );
            }
            // Only an edited photo has an original to go back to.
            let edited = acting
                .iter()
                .filter(|p| {
                    schist_gallery::variants::original(p).is_none()
                        && super::library::backing_psd(p).is_some_and(|s| s.exists())
                })
                .count();
            if edited > 0 {
                let revert = acting;
                let label = if edited > 1 {
                    tf!("library.menu.revert_n", n = edited)
                } else {
                    t("library.menu.revert").to_string()
                };
                row(
                    label,
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.revert_photos(revert.clone(), cx);
                    }),
                );
            }
        }
        GalleryContext::LocalFolder(root) => {
            if crate::feature_enabled("schist-cloud") && ws.cloud.account.is_some() {
                let upload = root.clone();
                row(
                    t("library.menu.upload_to_cloud").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_modal(
                            Modal::Cloud {
                                kind: "upload-folder",
                                fields: vec![
                                    ("cloud-folder", t("common.folder").into(), String::new()),
                                    ("cloud-path", "".into(), upload.display().to_string()),
                                ],
                            },
                            cx,
                        );
                    }),
                );
                sep(&mut rows);
            }
            let reveal = root.clone();
            row(
                t("library.menu.reveal").into(),
                &mut rows,
                cx,
                std::rc::Rc::new(move |_ws, _w, _cx| {
                    super::library_ops::reveal_in_file_manager(&reveal);
                }),
            );
            row(
                t("library.sidebar.stop_watching").into(),
                &mut rows,
                cx,
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.gallery_remove_folder(&root.clone(), cx);
                }),
            );
        }
        GalleryContext::AddFolder => {
            row(
                t("library.menu.watch_local_folder").into(),
                &mut rows,
                cx,
                std::rc::Rc::new(|ws, window, cx| ws.gallery_add_folder(window, cx)),
            );
            row(
                tf!(
                    "library.menu.new_cloud_folder",
                    glyph = super::cloud_view::CLOUD_GLYPH
                ),
                &mut rows,
                cx,
                std::rc::Rc::new(|ws, _w, cx| super::cloud_view::new_cloud_folder(ws, cx)),
            );
        }
        GalleryContext::NewBucket => {
            row(
                t("library.menu.new_local_bucket").into(),
                &mut rows,
                cx,
                std::rc::Rc::new(|ws, _w, cx| {
                    // Born holding the selection, so "new bucket from
                    // these" is the dialog's Create away.
                    let selected = ws.library.selected.clone();
                    ws.gallery_new_bucket(selected, cx);
                }),
            );
            row(
                tf!(
                    "library.menu.new_cloud_bucket",
                    glyph = super::cloud_view::CLOUD_GLYPH
                ),
                &mut rows,
                cx,
                std::rc::Rc::new(|ws, _w, cx| super::cloud_view::new_cloud_bucket(ws, cx)),
            );
        }
        GalleryContext::Bucket(index) => {
            // The group actions act on everything the bucket holds:
            // the hand-picked photos and the smart rule's matches.
            let (photos, name, smart, album) = ws
                .library
                .buckets
                .get(index)
                .map(|b| {
                    (
                        b.contents(|p| ws.library.is_flagged(p)),
                        b.name.clone(),
                        b.is_smart(),
                        b.is_album(),
                    )
                })
                .unwrap_or_default();
            if album {
                row(
                    t("smart_album.edit").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.gallery_edit_smart_album(index, cx);
                    }),
                );
            } else {
                row(
                    t("library.menu.edit_bucket").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.gallery_edit_bucket(index, cx);
                    }),
                );
            }
            // The slides are what the bucket holds and the gallery knows.
            let slides: Vec<PathBuf> = photos
                .iter()
                .filter(|p| {
                    ws.library.entry_of(p).is_some()
                        && ws.library.passes_map(p)
                        && !(ws.view.gallery_hide_nsfw && ws.library.is_flagged(p))
                })
                .cloned()
                .collect();
            if !slides.is_empty() {
                row(
                    t("slideshow.play_bucket").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_slideshow_dialog(slides.clone(), 0, cx);
                    }),
                );
            }
            if !photos.is_empty() {
                // Into the grid's selection, where the keyboard and
                // the photo menu can take it from here.
                let select = photos.clone();
                row(
                    tf!("library.menu.select_all_n", n = photos.len()),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, _cx| {
                        ws.library.bucket_filter = Some(index);
                        ws.library.folder_filter = None;
                        ws.library.selected = select.clone();
                    }),
                );
            }
            sep(&mut rows);
            let (zip, _held) = ws
                .library
                .zip_candidates(photos.clone(), ws.view.gallery_hide_nsfw);
            if !zip.is_empty() {
                let suggested = format!("{}.zip", name.to_lowercase().replace(' ', "-"));
                row(
                    tf!("library.menu.save_all_as_zip", n = zip.len()),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, window, cx| {
                        ws.save_photos_zip(zip.clone(), suggested.clone(), window, cx);
                    }),
                );
            }
            if !photos.is_empty() {
                let batch = photos.clone();
                row(
                    tf!("library.menu.process_all", n = photos.len()),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, _w, cx| {
                        ws.open_batch_process(batch.clone(), cx);
                    }),
                );
                let moving = photos;
                row(
                    t("library.menu.move_all_to_folder").into(),
                    &mut rows,
                    cx,
                    std::rc::Rc::new(move |ws, window, cx| {
                        ws.move_photos_prompt(moving.clone(), window, cx);
                    }),
                );
            }
            sep(&mut rows);
            row(
                // A smart bucket's matches come back on the next pass;
                // only the hand-added photos are the user's to clear.
                if smart {
                    t("library.menu.clear_added").into()
                } else {
                    t("library.menu.clear_bucket").into()
                },
                &mut rows,
                cx,
                std::rc::Rc::new(move |ws, _w, _cx| {
                    ws.library.clear_bucket(index);
                }),
            );
            row(
                t("library.menu.delete_bucket").into(),
                &mut rows,
                cx,
                std::rc::Rc::new(move |ws, _w, _cx| {
                    ws.library.delete_bucket(index);
                }),
            );
        }
        GalleryContext::Person(index) => {
            let (name, faces) = ws
                .library
                .people
                .get(index)
                .map(|p| (p.name.clone(), p.faces.len()))
                .unwrap_or_default();
            row(
                tf!("library.menu.show_person", name = name),
                &mut rows,
                cx,
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.show_person(Some(super::library::PersonFilter::Person(index)), cx);
                }),
            );
            row(
                t("library.menu.rename_person").into(),
                &mut rows,
                cx,
                std::rc::Rc::new(move |ws, _w, cx| {
                    ws.rename_person_prompt(index, cx);
                }),
            );
            sep(&mut rows);
            // The faces go back to unnamed; nothing is deleted.
            row(
                tn("library.menu.forget_person", faces as u64),
                &mut rows,
                cx,
                std::rc::Rc::new(move |ws, _w, _cx| {
                    ws.library.delete_person(index);
                }),
            );
        }
    }
    Some(chrome::menu_frame(
        position,
        rows,
        |ws| ws.library.context = None,
        cx,
    ))
}
