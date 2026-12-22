//! Browser's use of the shared gpui-widgets surfaces.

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
