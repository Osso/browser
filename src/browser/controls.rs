//! Browser's use of the shared gpui-widgets surfaces, and presses by accessibility clients.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::*;
use gpui_widgets::{Metal as _, Palette};

use super::appearance::SidebarAppearance;

pub(super) trait TextField: Styled + IntoElement + 'static {
    /// Without gpui-kit's own border and focus ring, which would cover those of the well.
    fn unframed(self) -> Self;
}

impl TextField for Input {
    fn unframed(self) -> Self {
        self.bordered(false)
    }
}

impl TextField for Textarea {
    fn unframed(self) -> Self {
        self.bordered(false)
    }
}

/// A text field cut into its surface. It reads its focus when it draws.
#[derive(IntoElement)]
pub(super) struct Well<E: TextField> {
    field: E,
    focus: FocusHandle,
}

pub(super) fn well<E: TextField>(field: E, state: &Entity<impl Focusable>, cx: &App) -> Well<E> {
    Well {
        field: field.unframed(),
        focus: state.focus_handle(cx),
    }
}

impl<E: TextField> RenderOnce for Well<E> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        self.field.well(&Palette::of(cx), focused)
    }
}

/// The sidebar can be light, or have its own colors, while the rest of Browser is dark.
pub(super) fn sidebar_palette(appearance: &SidebarAppearance, surface: Rgba, cx: &App) -> Palette {
    Palette {
        dark: appearance.dark,
        raised: surface.into(),
        text: appearance.frame_fg().into(),
        accent: appearance.accent().into(),
        ..Palette::of(cx)
    }
}

/// Runs `listener` when an accessibility client presses `element`, unless something covers all
/// of it. Without this, GPUI turns the press into a mouse click, which a child can take.
pub(super) fn on_accessible_press(
    element: Stateful<Div>,
    listener: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hitbox = Rc::new(RefCell::new(None::<Hitbox>));
    let drawn = hitbox.clone();
    let track = canvas(
        move |bounds, window, _| {
            *drawn.borrow_mut() = Some(window.insert_hitbox(bounds, HitboxBehavior::Normal));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    element
        .child(track)
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            let reachable = hitbox
                .borrow()
                .as_ref()
                .is_some_and(|hitbox| is_reachable(hitbox, window));
            if reachable {
                listener(&(), window, cx);
            }
        })
}

/// Whether the pointer could reach the element at the centre or near an edge of its visible part.
fn is_reachable(hitbox: &Hitbox, window: &Window) -> bool {
    const FRACTIONS: [f32; 3] = [0.5, 1. / 6., 5. / 6.];
    let visible = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
    FRACTIONS.iter().any(|y| {
        FRACTIONS.iter().any(|x| {
            let offset = point(visible.size.width * *x, visible.size.height * *y);
            hitbox.is_hovered_at(visible.origin + offset, window)
        })
    })
}
