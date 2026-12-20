//! The AI sidebar: a transcript of the conversation with an agent
//! harness, streamed as it happens, and a prompt box.
//!
//! Rendering only — the conversation lives in `crate::ai` workers and the
//! workspace's `ai_*` methods. The prompt box is a multiline kit
//! `TextInput` over a plain buffer, the way the notes panel's fields
//! are. Harness and model are picked together in one popup — a
//! search box over the live catalogs each installed CLI reported, with a
//! rail to flip between harnesses — opened from the chip beside Send.

use super::*;
use crate::ai::{AiEntryKind, Backend};
use gpui::AnyElement;
use schist_i18n::t;
use schist_ui::DropdownButton;

/// Errors get a colour of their own; the palette has no failure red
/// because nothing else in the chrome fails inline.
const ERROR_TEXT: u32 = 0xC0605A;

pub fn ai_sidebar(ws: &mut Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    if !ws.ai_panel_shown() {
        return None;
    }
    let panel = div()
        .flex()
        .flex_col()
        .w(px(300.0))
        .flex_none()
        .h_full()
        .bg(gpui::rgb(palette().panel_bg))
        .border_l_1()
        .border_color(gpui::rgb(palette().panel_edge))
        .child(header(cx))
        .child(transcript(ws))
        .child(prompt_box(ws, cx));
    Some(panel.into_any_element())
}

fn header(cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .p_2()
        .child(panel_title(t("panel.ai.title")))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    IconButton::new("ai-clear", "trash")
                        .size(20.0)
                        .icon_size(13.0)
                        .color(palette().text_dim)
                        .on_click(cx.listener(|ws, _e, _w, cx| ws.ai_new_conversation(cx))),
                )
                // Closes the sidebar; whether it was open is a saved
                // preference, so it comes back on the next launch.
                .child(
                    IconButton::new("ai-close", "close")
                        .size(20.0)
                        .icon_size(13.0)
                        .color(palette().text_dim)
                        .on_click(cx.listener(|ws, _e, _w, cx| ws.toggle_ai_panel(cx))),
                ),
        )
}

fn transcript(ws: &mut Workspace) -> impl IntoElement {
    let running = ws.ai.running;
    let last = ws.ai.transcript.len().saturating_sub(1);
    let entries: Vec<AnyElement> = ws
        .ai
        .transcript
        .iter()
        .enumerate()
        .map(|(i, e)| {
            // The streamed reply gets a caret while it is still arriving.
            let streaming = running && i == last && e.kind == AiEntryKind::Assistant;
            entry(e.kind, &e.text, streaming)
        })
        .collect();
    let empty = entries.is_empty();
    div()
        .id("ai-scroll")
        .flex()
        .flex_col()
        .flex_grow()
        .min_h(px(0.0))
        .p_2()
        .gap_2()
        .overflow_y_scroll()
        .track_scroll(&ws.ai.scroll)
        .children(entries)
        .children(empty.then(|| {
            div()
                .text_size(px(11.0))
                .text_color(gpui::rgb(palette().text_faint))
                .child(if ws.gallery_open() {
                    t("panel.ai.empty_gallery")
                } else {
                    t("panel.ai.empty_editor")
                })
        }))
        .children(
            (running && ws.ai.transcript.last().map(|e| e.kind) != Some(AiEntryKind::Assistant))
                .then(|| {
                    div()
                        .text_size(px(11.0))
                        .text_color(gpui::rgb(palette().text_faint))
                        .child(t("panel.ai.thinking"))
                }),
        )
}

fn entry(kind: AiEntryKind, text: &str, streaming: bool) -> AnyElement {
    let lines = |text: &str| {
        text.split('\n')
            .map(|l| SharedString::from(l.to_string()))
            .collect::<Vec<_>>()
    };
    match kind {
        AiEntryKind::User => div()
            .p_1p5()
            .rounded_sm()
            .bg(gpui::rgb(palette().field_bg))
            .border_1()
            .border_color(gpui::rgb(palette().divider))
            .text_size(px(12.0))
            .text_color(gpui::rgb(palette().text))
            .flex()
            .flex_col()
            .children(lines(text))
            .into_any_element(),
        AiEntryKind::Assistant => {
            let mut text = text.to_string();
            if streaming {
                text.push('▌');
            }
            div()
                .text_size(px(12.0))
                .text_color(gpui::rgb(palette().text))
                .flex()
                .flex_col()
                .gap_0p5()
                .children(lines(&text))
                .into_any_element()
        }
        AiEntryKind::Tool => div()
            .text_size(px(11.0))
            .text_color(gpui::rgb(palette().text_dim))
            .child(SharedString::from(format!("\u{25B8} {text}")))
            .into_any_element(),
        AiEntryKind::Info => div()
            .text_size(px(10.0))
            .text_color(gpui::rgb(palette().text_faint))
            .child(SharedString::from(text.to_string()))
            .into_any_element(),
        AiEntryKind::Error => div()
            .text_size(px(11.0))
            .text_color(gpui::rgb(ERROR_TEXT))
            .flex()
            .flex_col()
            .children(lines(text))
            .into_any_element(),
    }
}

fn prompt_box(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    let caret_on = ws.caret_on();
    let running = ws.ai.running;
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_none()
        .p_2()
        .gap_1()
        .border_t_1()
        .border_color(gpui::rgb(palette().panel_edge))
        .children(ws.ai.model_menu.then(|| model_menu(ws, cx)))
        .child(
            TextInput::edit("ai-input", &ws.ai.input)
                .submit_on_enter()
                .on_change(cx.listener(|ws, change: &schist_ui::TextChange, _, cx| {
                    change.apply(&mut ws.ai.input);
                    cx.notify();
                }))
                .caret_on(caret_on)
                .placeholder(if ws.gallery_open() {
                    t("panel.ai.placeholder_gallery")
                } else {
                    t("panel.ai.placeholder_editor")
                })
                .min_h(px(44.0))
                .on_focus(cx.listener(|ws, press: &ui::TextPress, _w, cx| {
                    ws.ai.input.press(press);
                    ws.reset_caret_phase();
                    cx.notify();
                }))
                .on_select_to(cx.listener(|ws, offset: &usize, _w, cx| {
                    ws.ai.input.extend_to(*offset);
                    ws.reset_caret_phase();
                    cx.notify();
                })),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(model_chip(ws, cx))
                .child(if running {
                    ui::button(t("panel.ai.stop"), false, |ws, _w, cx| ws.ai_stop(cx), cx)
                        .into_any_element()
                } else {
                    ui::button(t("panel.ai.send"), true, |ws, _w, cx| ws.ai_send(cx), cx)
                        .into_any_element()
                }),
        )
}

/// The chip that opens the picker, in the corner where its choice acts.
fn model_chip(ws: &Workspace, cx: &mut Context<Workspace>) -> impl IntoElement {
    DropdownButton::new("ai-model-chip", ws.ai_model_name())
        .child(icon(ws.ai.backend.icon(), 11.0, palette().text_dim))
        .on_press(cx.listener(|ws, _e, _w, cx| ws.open_ai_model_menu(cx)))
}

/// The picker: search over the live catalogs, a rail per installed
/// harness, and rows named the way the harness names them.
fn model_menu(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let search = &ws.ai.model_search;
    let searching = !search.is_empty();
    let fetching = match ws.ai.menu_backend {
        Backend::Claude => ws.ai.fetching_claude && ws.ai.models_claude.is_none(),
        Backend::Codex => ws.ai.fetching_codex && ws.ai.models_codex.is_none(),
    };
    let current_backend = ws.ai.backend;
    let current_slug = match current_backend {
        Backend::Claude => ws.view.ai_model_claude.clone(),
        Backend::Codex => ws.view.ai_model_codex.clone(),
    };

    let entries = ws.ai_menu_entries();
    let rows: Vec<AnyElement> = if fetching && entries.is_empty() {
        vec![menu_note(t("panel.ai.fetching_models"))]
    } else if entries.is_empty() {
        vec![menu_note(t("panel.ai.no_models"))]
    } else {
        entries
            .into_iter()
            .enumerate()
            .map(|(ix, (backend, entry))| {
                let picked = backend == current_backend && entry.slug == current_slug;
                let slug = entry.slug.clone();
                let sub = if entry.detail.is_empty() {
                    backend.label().to_string()
                } else {
                    format!("{} · {}", backend.label(), entry.detail)
                };
                // gpui's ellipsis needs a real text engine pass this UI
                // kit doesn't do; a character budget sized to the row is
                // how the rest of the chrome truncates.
                let name = ellipsize(&entry.name, if picked { 27 } else { 31 });
                let sub = ellipsize(&sub, 41);
                ListItem::new(("ai-model", ix))
                    .h_auto()
                    .py_1()
                    .flex_col()
                    .items_start()
                    .on_click(cx.listener(move |ws, _e, _w, cx| {
                        ws.ai_pick_model(backend, slug.clone(), cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .overflow_hidden()
                            .text_size(px(12.0))
                            .text_color(gpui::rgb(palette().text))
                            .child(
                                div()
                                    .flex_grow()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .child(SharedString::from(name)),
                            )
                            .children(picked.then(|| {
                                div()
                                    .flex_none()
                                    .child(icon("check", 12.0, palette().accent_hover))
                            })),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .overflow_hidden()
                            .text_size(px(10.0))
                            .text_color(gpui::rgb(palette().text_faint))
                            .child(div().flex_none().child(icon(
                                backend.icon(),
                                9.0,
                                palette().text_faint,
                            )))
                            .child(
                                div()
                                    .flex_grow()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .child(SharedString::from(sub)),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    };

    let mut rail = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(34.0))
        .items_center()
        .pt_1()
        .gap_1()
        .border_r_1()
        .border_color(gpui::rgb(palette().divider));
    for backend in [Backend::Claude, Backend::Codex] {
        let installed = match backend {
            Backend::Claude => ws.ai.available.0,
            Backend::Codex => ws.ai.available.1,
        };
        if !installed {
            continue;
        }
        // A search spans every harness, so the rail stands down.
        let selected = !searching && ws.ai.menu_backend == backend;
        rail = rail.child(
            IconButton::new(backend.icon(), backend.icon())
                .size(24.0)
                .icon_size(13.0)
                .color(if selected {
                    palette().text
                } else {
                    palette().text_dim
                })
                .when(selected, |b| b.bg(gpui::rgb(palette().selection_bg)))
                .on_click(cx.listener(move |ws, _e, _w, cx| {
                    ws.ai.menu_backend = backend;
                    ws.ai.model_search.clear();
                    ws.ensure_ai_models(cx);
                    cx.notify();
                })),
        );
    }

    gpui::deferred(
        Popover::new("ai-model-menu")
            .bottom(px(34.0))
            .left(px(8.0))
            .w(px(276.0))
            // The search header sits flush with the top edge, so no
            // menu padding above it.
            .py_0()
            .rounded_md()
            .on_dismiss(cx.listener(|ws, _e, _w, cx| ws.close_ai_model_menu(cx)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .h(px(30.0))
                    .px_2()
                    .border_b_1()
                    .border_color(gpui::rgb(palette().accent))
                    .child(
                        div()
                            .flex_none()
                            .child(icon("search", 12.0, palette().text_faint)),
                    )
                    .child(
                        div()
                            .flex_grow()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(gpui::rgb(if searching {
                                palette().text
                            } else {
                                palette().text_faint
                            }))
                            .child(SharedString::from(if searching {
                                format!("{search}|")
                            } else {
                                format!("{}|", t("panel.ai.search_models"))
                            })),
                    ),
            )
            .child(
                div().flex().flex_row().min_h(px(60.0)).child(rail).child(
                    div()
                        .id("ai-models")
                        .flex()
                        .flex_col()
                        .flex_grow()
                        .max_h(px(280.0))
                        .py_1()
                        .overflow_y_scroll()
                        .children(rows),
                ),
            ),
    )
    .into_any_element()
}

/// Trim to a character budget with an ellipsis, on a char boundary.
fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let kept: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

fn menu_note(text: &'static str) -> AnyElement {
    div()
        .px_2()
        .py_2()
        .text_size(px(11.0))
        .text_color(gpui::rgb(palette().text_faint))
        .child(text)
        .into_any_element()
}
