//! Hover labels for icon-only controls.

use crate::palette;
use gpui::{
    anchored, div, point, px, AppContext as _, Context, IntoElement, ParentElement as _, Pixels,
    Point, SharedString, Styled as _,
};

/// A hover label for an icon-only control: the name, and optionally its
/// keyboard shortcut dimmed after it.
pub struct Tooltip {
    label: SharedString,
    hint: Option<SharedString>,
    position: Option<Point<Pixels>>,
}

impl gpui::Render for Tooltip {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(gpui::rgb(palette().popup_bg))
            .border_1()
            .border_color(gpui::rgb(palette().panel_edge))
            .text_size(px(11.0))
            .text_color(gpui::rgb(palette().text))
            .child(self.label.clone());
        if let Some(hint) = self.hint.clone() {
            row = row.child(div().text_color(gpui::rgb(palette().text_dim)).child(hint));
        }
        match self.position {
            Some(position) => anchored().position(position).child(row).into_any_element(),
            None => row.into_any_element(),
        }
    }
}

/// Build a tooltip callback for [`gpui::StatefulInteractiveElement::tooltip`].
pub fn tip(
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
    tooltip_builder(label.into(), hint, false)
}

/// Keep the label beyond the left toolbar so it cannot hide a tool's flyout marker.
pub fn toolbar_tip(
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
    tooltip_builder(label.into(), hint, true)
}

fn toolbar_tooltip_position(cursor: Point<Pixels>) -> Point<Pixels> {
    point(
        cursor.x.max(px(crate::metrics().toolbar_w)) + px(6.),
        cursor.y + px(12.),
    )
}

fn tooltip_builder(
    label: SharedString,
    hint: Option<SharedString>,
    toolbar: bool,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
    move |window, cx| {
        let label = label.clone();
        let hint = hint.clone();
        let position = toolbar.then(|| toolbar_tooltip_position(window.mouse_position()));
        cx.new(|_| Tooltip {
            label,
            hint,
            position,
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_tooltip_clears_the_whole_tool_slot() {
        let edge = px(crate::metrics().toolbar_w);
        for x in [px(1.), edge / 2., edge] {
            let cursor = point(x, px(80.));
            let tip = toolbar_tooltip_position(cursor);
            assert!(tip.x > edge && tip.y > cursor.y);
        }
    }
}
