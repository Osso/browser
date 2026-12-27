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
    palette: Palette,
}

pub(super) fn well<E: TextField>(field: E, state: &Entity<impl Focusable>, cx: &App) -> Well<E> {
    Well {
        field: field.unframed(),
        focus: state.focus_handle(cx),
        palette: Palette::of(cx),
    }
}

impl<E: TextField> Well<E> {
    pub(super) fn in_sidebar(mut self, appearance: &SidebarAppearance, cx: &App) -> Self {
        self.palette = Palette {
            sunken: appearance.well_bg().into(),
            ..sidebar_palette(appearance, appearance.frame_bg(), cx)
        };
        self
    }
}

impl<E: TextField> RenderOnce for Well<E> {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        self.field.well(&self.palette, focused)
    }
}

/// The sidebar has its own scheme, and can have its own colors.
pub(super) fn sidebar_palette(appearance: &SidebarAppearance, surface: Rgba, cx: &App) -> Palette {
    Palette {
        dark: appearance.dark,
        raised: surface.into(),
        text: appearance.frame_fg().into(),
        accent: appearance.accent().into(),
        ..Palette::of(cx)
    }
}

/// The control that an accessibility client presses now. It is not part of the control, because
/// GPUI can draw the control again before it delivers the click.
struct AccessiblePress(Option<ElementId>);

impl Global for AccessiblePress {}

/// What accessibility clients see and press of a control whose own area has other buttons, or
/// takes no clicks while it is not shown. Put it after those buttons, so that it gets a click first.
/// A press is a mouse click that only `listener` receives, so open popups see it as well. The
/// user's own clicks pass through.
pub(super) fn accessible_control(
    id: impl Into<ElementId>,
    role: Role,
    name: impl Into<SharedString>,
    listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let hitbox = Rc::new(RefCell::new(None::<Hitbox>));
    let drawn = hitbox.clone();
    let track = canvas(
        move |bounds, window, _| {
            *drawn.borrow_mut() = Some(window.insert_hitbox(bounds, HitboxBehavior::Normal));
        },
        |_, _, _, _| {},
    )
    .size_full();
    let pressed = id.clone();
    div()
        .id(id.clone())
        .absolute()
        .role(role)
        .aria_label(name)
        .child(track)
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            let hitbox = hitbox.borrow().clone();
            let Some(position) = hitbox.and_then(|hitbox| reachable_point(&hitbox, window)) else {
                return;
            };
            cx.set_global(AccessiblePress(Some(pressed.clone())));
            click_at(position, window, cx);
            cx.set_global(AccessiblePress(None));
        })
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let pressed = cx
                .try_global::<AccessiblePress>()
                .is_some_and(|press| press.0.as_ref() == Some(&id));
            if pressed {
                cx.stop_propagation();
                listener(event, window, cx);
            }
        })
}

/// A point where the pointer reaches `hitbox`, if nothing covers all of it. It looks at each row
/// of device pixels in the window, because GPUI can scroll a drawn list without telling the
/// hitbox's owner.
fn reachable_point(hitbox: &Hitbox, window: &Window) -> Option<Point<Pixels>> {
    let scale = window.scale_factor();
    let rows = (f32::from(window.viewport_size().height) * scale) as usize;
    (0..rows)
        .flat_map(|row| [0.5, 1. / 6., 5. / 6.].map(|x| (x, (row as f32 + 0.5) / scale)))
        .map(|(x, y)| point(hitbox.bounds.origin.x + hitbox.bounds.size.width * x, px(y)))
        .find(|position| hitbox.is_hovered_at(*position, window))
}

fn click_at(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let down = MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    };
    let up = MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
    };
    window.dispatch_event(PlatformInput::MouseDown(down), cx);
    window.dispatch_event(PlatformInput::MouseUp(up), cx);
}
