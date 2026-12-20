//! GPUI's platform input method for fields without an embedded system control.
//! In particular, Wayland text-input and X11 XIM can deliver an entire word
//! without a single printable key event. Only send committed text to the
//! caller: searching, renaming and editing metadata can all have side effects.

use super::{byte_range, clamp, offset_at, to_native, ChangeHandler, TextChange, TextInput};
use gpui::{
    px, size, App, Bounds, Context, ElementInputHandler, Entity, EntityInputHandler,
    HighlightStyle, IntoElement, Pixels, Point, Styled, TextLayout, UTF16Selection, UnderlineStyle,
    Window,
};
use std::ops::Range;

struct Mark {
    original: TextChange,
    range: Range<usize>,
}

#[derive(Default)]
struct Buffer {
    visible: TextChange,
    mark: Option<Mark>,
}

impl Buffer {
    fn committed(&self) -> &TextChange {
        self.mark
            .as_ref()
            .map_or(&self.visible, |mark| &mark.original)
    }

    fn sync(&mut self, text: &str, selection: Range<usize>) {
        // A new value or caret from the owner invalidates the preedit. A
        // blink or other unrelated redraw must leave the candidate alone.
        let committed = self.committed();
        if committed.text == text && committed.selection == selection {
            return;
        }
        self.mark = None;
        text.clone_into(&mut self.visible.text);
        self.visible.selection = selection;
    }

    fn replace(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        let range = range
            .map(|r| byte_range(&self.visible.text, r))
            .or_else(|| self.mark.as_ref().map(|mark| mark.range.clone()))
            .unwrap_or_else(|| self.visible.selection.clone());
        let start = range.start;
        let end = start + text.len();
        self.visible.text.replace_range(range, text);
        self.visible.selection = end..end;
        start..end
    }

    fn cancel(&mut self) {
        if let Some(mark) = self.mark.take() {
            self.visible = mark.original;
        }
    }

    fn preedit(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
    ) {
        if text.is_empty() {
            self.cancel();
            return;
        }
        let original = self.mark.is_none().then(|| self.visible.clone());
        let inserted = self.replace(range, text);
        if let Some(selection) = selection {
            let selected = byte_range(text, selection);
            self.visible.selection = inserted.start + selected.start..inserted.start + selected.end;
        }
        if let Some(mark) = &mut self.mark {
            mark.range = inserted;
        } else if let Some(original) = original {
            self.mark = Some(Mark {
                original,
                range: inserted,
            });
        }
    }

    /// The Linux backends explicitly delete the marked range on cancellation.
    /// Restore any selection it covered, including on a cancelled dead key.
    fn commit(&mut self, range: Option<Range<usize>>, text: &str) -> bool {
        if text.is_empty()
            && range.as_ref().is_none_or(|range| {
                self.mark
                    .as_ref()
                    .is_some_and(|mark| byte_range(&self.visible.text, range.clone()) == mark.range)
            })
        {
            self.cancel();
            return false;
        }
        self.replace(range, text);
        self.mark = None;
        true
    }
}

#[derive(Default)]
pub(super) struct Input {
    buffer: Buffer,
    change: Option<ChangeHandler>,
    layout: Option<TextLayout>,
    select_initial: bool,
    reversed: bool,
}

/// Keep the preedit only as long as this particular focused field stays
/// mounted. A modal above the workspace can use the same local element ID.
pub(super) fn prepare(
    field: &mut TextInput,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<Input>> {
    let change = field.on_change.take()?;
    let input = window.with_id(field.id.clone(), |window| {
        window.use_keyed_state("system-input-method", cx, |_, _| Input::default())
    });
    input.update(cx, |input, _| {
        let unchanged = input.buffer.committed().text == field.text;
        input.select_initial = field.select_on_focus
            && (input.change.is_none() || (input.select_initial && unchanged));
        input.change = Some(change);
        let cursor = field.cursor.unwrap_or(field.text.len());
        field.select_all |= input.select_initial;
        let selection = if field.select_all {
            0..field.text.len()
        } else {
            clamp(
                &field.text,
                field.selection.clone().unwrap_or(cursor..cursor),
            )
        };
        input.reversed = cursor == selection.start && !selection.is_empty();
        input.buffer.sync(&field.text, selection);
        if input.buffer.mark.is_some() {
            let visible = &input.buffer.visible;
            field.text.clone_from(&visible.text);
            field.cursor = Some(visible.selection.end);
            field.selection = Some(visible.selection.clone());
            field.select_all = false;
            input.reversed = false;
        }
    });
    Some(input)
}

pub(super) fn editor(input: Entity<Input>, layout: TextLayout) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            if let Some(focus) = window.focused(cx) {
                input.update(cx, |input, _| input.layout = Some(layout));
                window.handle_input(&focus, ElementInputHandler::new(bounds, input), cx);
            }
        },
    )
    .absolute()
    .inset_0()
}

impl Input {
    pub(super) fn highlight(&self) -> Option<(Range<usize>, HighlightStyle)> {
        Some((
            self.buffer.mark.as_ref()?.range.clone(),
            HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ))
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_initial = false;
        self.reversed = false;
        if let Some(change) = &self.change {
            change(&self.buffer.visible, window, cx);
        }
    }
}

impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = &self.buffer.visible.text;
        let range = byte_range(text, range);
        *adjusted = Some(to_native(text, &range));
        Some(text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let visible = &self.buffer.visible;
        Some(UTF16Selection {
            range: to_native(&visible.text, &visible.selection),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        Some(to_native(
            &self.buffer.visible.text,
            &self.buffer.mark.as_ref()?.range,
        ))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.mark.take().is_some() {
            self.send(window, cx);
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.commit(range, text) {
            self.send(window, cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.preedit(range, text, selected);
        self.reversed = false;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = byte_range(&self.buffer.visible.text, range);
        let at = layout
            .position_for_index(range.start)
            .unwrap_or(bounds.origin);
        Some(Bounds::new(at, size(px(1.), layout.line_height())))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let text = &self.buffer.visible.text;
        let index = offset_at(self.layout.as_ref()?, text, at);
        Some(text[..index].encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_composition_replaces_the_selection_exactly_once_across_redraws() {
        let mut edit = Buffer::default();
        edit.sync("📷abc.jpg", 4..7);
        edit.preedit(None, "か", None);
        edit.sync("📷abc.jpg", 4..7);
        edit.preedit(None, "かな", Some(1..2));
        assert_eq!(edit.visible.text, "📷かな.jpg");
        assert_eq!(edit.visible.selection, 7..10);
        assert!(edit.commit(None, "仮名"));
        assert_eq!(edit.visible.text, "📷仮名.jpg");
        assert_eq!(edit.visible.selection, 10..10);
        assert!(edit.mark.is_none());
    }

    #[test]
    fn cancelling_a_preedit_restores_selected_text_and_caret() {
        let mut edit = Buffer::default();
        edit.sync("é012", 2..5);
        assert!(!edit.commit(None, ""));
        assert_eq!(edit.visible.text, "é012");
        edit.preedit(None, "👋", None);
        assert!(!edit.commit(Some(1..3), ""));
        assert_eq!(edit.visible.text, "é012");
        assert_eq!(edit.visible.selection, 2..5);
        edit.preedit(None, "一", None);
        edit.preedit(None, "", None);
        assert_eq!(edit.visible.text, "é012");
        assert!(edit.mark.is_none());
    }

    #[test]
    fn changing_the_underlying_field_discards_a_stale_preedit() {
        let mut edit = Buffer::default();
        edit.sync("x", 0..1);
        edit.preedit(None, "拼", None);
        edit.sync("x", 1..1);
        assert!(edit.mark.is_none());
        edit.preedit(None, "音", None);
        edit.sync("different", 0..0);
        assert!(edit.mark.is_none());
        assert!(edit.commit(None, "é"));
        assert_eq!(edit.visible.text, "édifferent");
    }

    #[test]
    fn explicit_utf16_replacements_and_consecutive_commits_use_current_text() {
        let mut edit = Buffer::default();
        edit.sync("a🌻z", 0..0);
        assert!(edit.commit(Some(1..3), "晴"));
        assert!(edit.commit(None, "天"));
        assert_eq!(edit.visible.text, "a晴天z");
        assert_eq!(edit.visible.selection, 7..7);
        assert!(edit.commit(Some(1..3), ""));
        assert_eq!(edit.visible.text, "az");
    }
}
