//! Fixed-size rows let both browsers render a viewport of thumbnails
//! without materialising a widget (or a decode job) for every photo.
use super::*;
use crate::workspace::photo_view::PhotoCell;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation as _;

const LABEL_SIZE: f32 = 11.;
const CELL_MARGIN: f32 = 5.;
const CELL_INSET: f32 = 4.;
const CELL_BORDER: f32 = 2.;

#[derive(Debug)]
struct Page {
    visible: Range<usize>,
    columns: usize,
    width: f32,
    height: f32,
    before: f32,
    after: f32,
    offset: f32,
}

impl Page {
    fn new(
        grid: bool,
        viewport: (f32, f32),
        scroll: f32,
        count: usize,
        selected: Option<usize>,
        compact: bool,
    ) -> Self {
        let (w, h) = viewport;
        let width = if compact { 118.0 } else { 158.0 };
        let height = if grid {
            154.0
        } else if compact {
            102.0
        } else {
            136.0
        };
        let columns = if grid {
            ((w / width) as usize).max(1)
        } else {
            1
        };
        let row_size = if grid { height } else { width };
        let viewport = if grid { h } else { w };
        let rows = count.div_ceil(columns);
        let extent = rows as f32 * row_size;
        let mut offset = scroll;
        if let Some(index) = selected {
            let start = (index / columns) as f32 * row_size;
            if start < offset || start + row_size > offset + viewport {
                offset = start - (viewport - row_size) * 0.5;
            }
        }
        offset = offset.clamp(0., (extent - viewport).max(0.));
        let first = ((offset / row_size) as usize).saturating_sub(1);
        let end = (((offset + viewport) / row_size).ceil() as usize + 1).min(rows);
        Self {
            visible: (first * columns).min(count)..(end * columns).min(count),
            columns,
            width: if grid {
                (w / columns as f32).floor().max(1.)
            } else {
                width
            },
            height,
            before: first as f32 * row_size,
            after: (rows - end) as f32 * row_size,
            offset,
        }
    }
}

pub(super) fn browser(
    ws: &mut Workspace,
    grid: bool,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> gpui::AnyElement {
    let (active, count) = ws.photo_position();
    let scroll = ws.photo_view.scroll.clone();
    let bounds = scroll.bounds().size;
    let compact = f32::from(window.viewport_size().height) < 700.0 || ui::compact(window);
    let initial = bounds.width <= px(0.) || bounds.height <= px(0.);
    let viewport = if initial {
        window.viewport_size()
    } else {
        bounds
    };
    let page = Page::new(
        grid,
        (viewport.width.into(), viewport.height.into()),
        -f32::from(if grid {
            scroll.offset().y
        } else {
            scroll.offset().x
        }),
        count,
        ws.photo_view.reveal_selection.then_some(active),
        compact,
    );
    ws.photo_view.reveal_selection = initial;
    let axis = |extent| {
        if grid {
            point(px(0.), px(extent))
        } else {
            point(px(extent), px(0.))
        }
    };
    scroll.set_offset(axis(-page.offset));
    let cells = ws.photo_cells(page.visible.clone(), cx);
    let show_tips = ws.context_menu.is_none() && ws.modal.is_none();
    let spacer = |extent| {
        div()
            .flex_none()
            .when(grid, |d| d.h(px(extent)))
            .when(!grid, |d| d.w(px(extent)))
    };
    let mut content = div()
        .id(if grid {
            "photo-grid"
        } else {
            "photo-filmstrip"
        })
        .track_scroll(&scroll)
        .flex()
        .size_full()
        .min_h_0()
        .min_w_0()
        .when(grid, |d| {
            d.flex_col().overflow_y_scroll().overflow_x_hidden()
        })
        .when(!grid, |d| d.overflow_x_scroll().overflow_y_hidden())
        .child(spacer(page.before));
    if grid {
        let mut cells = cells.into_iter().peekable();
        while cells.peek().is_some() {
            content = content.child(
                div().flex().flex_none().h(px(page.height)).children(
                    cells
                        .by_ref()
                        .take(page.columns)
                        .map(|cell| thumbnail(cell, &page, active, show_tips, window, cx)),
                ),
            );
        }
    } else {
        content = content.children(
            cells
                .into_iter()
                .map(|cell| thumbnail(cell, &page, active, show_tips, window, cx)),
        );
    }
    content = content.child(spacer(page.after));
    if count == 0 {
        content = content.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .gap_3()
                .text_color(gpui::rgb(0xDDDDDD))
                .child(t("common.no_document_open"))
                .child(
                    Button::new("photo-empty-open", t("menu.file.open")).on_click(cx.listener(
                        |ws, _, window, cx| {
                            crate::panels::run_app_item(ws, AppItem::Open, window, cx)
                        },
                    )),
                ),
        );
    }
    let entity = cx.entity().downgrade();
    div()
        .relative()
        .flex()
        .min_h_0()
        .min_w_0()
        .bg(gpui::rgb(if schist_ui::is_light() {
            0x545454
        } else {
            0x292929
        }))
        .when(grid, |d| d.flex_1())
        .when(!grid, |d| d.h(px(page.height)).flex_none())
        .child(content)
        .child(
            canvas(
                |_, _, _| (),
                move |actual, _, window, _| {
                    // On the first layout and resize the scroll handle still
                    // reports last frame's viewport. Recompute once with real bounds.
                    if bounds != actual.size {
                        window.on_next_frame(move |_, cx| {
                            let _ = entity.update(cx, |ws, cx| {
                                ws.photo_view.reveal_selection = true;
                                cx.notify();
                            });
                        });
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

// Keep the start of the filename and the distinguishing frame number
// and extension. Measure complete graphemes in the actual display font.
fn fit_filename(name: &str, fits: impl Fn(&str) -> bool) -> String {
    let name = name.replace(['\r', '\n', '\t'], " ");
    if fits(&name) {
        return name;
    }
    let mut edges: Vec<_> = name.grapheme_indices(true).map(|(i, _)| i).collect();
    let count = edges.len();
    edges.push(name.len());
    let shortened = |keep: usize| {
        let start = &name[..edges[keep.div_ceil(2)]];
        let end = &name[edges[count - keep / 2]..];
        format!("{}…{}", start.trim_end(), end.trim_start())
    };
    let mut best = String::new();
    let (mut low, mut high) = (0, count);
    while low < high {
        let mid = (low + high) / 2;
        let candidate = shortened(mid);
        if fits(&candidate) {
            best = candidate;
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    best
}

fn thumbnail(
    cell: PhotoCell,
    page: &Page,
    active: usize,
    show_tips: bool,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let PhotoCell {
        index,
        tab,
        title,
        image,
        dirty,
    } = cell;
    let current = index == active;
    let enabled = !title.is_empty() || tab.is_some();
    let caption = if dirty {
        tf!("panel.tabs.dirty", title = title)
    } else {
        title
    };
    let mut style = window.text_style();
    if current {
        style.font_weight = gpui::FontWeight::MEDIUM;
    }
    let available = px(page.width - (CELL_MARGIN + CELL_BORDER + CELL_INSET) * 2.);
    let label = fit_filename(&caption, |s| {
        window
            .text_system()
            .layout_line(s, px(LABEL_SIZE), &[style.to_run(s.len())], None)
            .width
            .ceil()
            <= available
    });
    div()
        .flex_none()
        .w(px(page.width))
        .h(px(page.height))
        .px(px(CELL_MARGIN))
        .py(px(7.))
        .child(
            div()
                .id(("photo-thumbnail", index))
                .flex()
                .flex_col()
                .size_full()
                .gap_1()
                .rounded(px(4.))
                .border(px(CELL_BORDER))
                .p(px(CELL_INSET))
                .border_color(if current {
                    gpui::rgb(0xf6f6f6).into()
                } else {
                    gpui::transparent_black()
                })
                .when(current, |d| d.bg(gpui::rgba(0xffffff1f)))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(gpui::rgba(0xffffff17)))
                        .when(show_tips, |d| d.tooltip(ui::tip(caption, None)))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |ws, event: &gpui::MouseDownEvent, _, cx| {
                                ws.open_context_menu(
                                    ContextTarget::Photo(index),
                                    event.position,
                                    cx,
                                );
                                cx.stop_propagation();
                            }),
                        )
                        .on_click(cx.listener(move |ws, event: &gpui::ClickEvent, _, cx| {
                            if event.click_count() == 2
                                && ws.photo_layout().display == PhotoDisplay::Browser
                            {
                                ws.set_photo_display(PhotoDisplay::Split, cx);
                            }
                            ws.show_photo(index, cx);
                        }))
                })
                .when_some(tab, |d, tab| {
                    d.on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |ws, _, _, cx| ws.request_close_tab(tab, cx)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(image.is_none(), |d| {
                            d.child(icon("navigator", 22., 0x949494))
                        })
                        .children(image.map(|image| {
                            img(image).size_full().object_fit(gpui::ObjectFit::Contain)
                        })),
                )
                .child(
                    div()
                        .text_size(px(LABEL_SIZE))
                        .line_height(px(14.))
                        .text_center()
                        .when(current, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(gpui::rgb(if current { 0xffffff } else { 0xe1e1e1 }))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(label),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photo_labels_fit_and_preserve_filename_endings_and_graphemes() {
        let fit = |name: &str, n: usize| fit_filename(name, |s| s.graphemes(true).count() <= n);
        assert_eq!(fit("Test.jpg", 8), "Test.jpg");
        assert_eq!(fit("Name\nhere", 12), "Name here");
        assert_eq!(fit("Wildlife-2026-0123.jpg", 17), "Wildlife…0123.jpg");
        assert_eq!(fit("🌍👩🏾‍🎨Family写真.jpg", 5), "🌍👩🏾‍🎨…pg");
        assert_eq!(fit("abc", 1), "…");
        assert_eq!(fit("abc", 0), "");
    }

    #[test]
    fn a_large_filmstrip_only_materializes_nearby_cells() {
        let page = Page::new(false, (1000., 136.), 0., 100_000, Some(57_000), false);
        assert!(page.visible.contains(&57_000));
        assert!(page.visible.len() <= 10);
        assert_eq!(
            page.before + page.visible.len() as f32 * page.width + page.after,
            100_000. * page.width
        );
        let scrolled = Page::new(
            false,
            (1000., 136.),
            page.offset + 3000.,
            100_000,
            None,
            false,
        );
        assert!(!scrolled.visible.contains(&57_000));
    }

    #[test]
    fn grid_clamps_on_resize_and_keeps_the_last_partial_row() {
        let page = Page::new(true, (650., 300.), 0., 101, Some(100), false);
        assert_eq!(page.columns, 4);
        assert!(page.visible.contains(&100));
        assert_eq!(page.visible.start % page.columns, 0);
        assert_eq!(page.after, 0.);
        let empty = Page::new(true, (95., 1.), 200., 0, None, true);
        assert_eq!(empty.visible, 0..0);
        assert_eq!(empty.offset, 0.);
    }
}
