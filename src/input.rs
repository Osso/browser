//! Translation of GPUI input into the plain data the engine thread turns into
//! WPE events. Coordinates are logical pixels relative to the page's origin.

use gpui_kit::{
    Keystroke, Modifiers, MouseButton, NavigationDirection, Pixels, PlatformInput, Point,
    ScrollDelta, Size,
};

/// `WPEModifiers` bits.
pub(crate) const MOD_CONTROL: u32 = 1;
pub(crate) const MOD_SHIFT: u32 = 2;
pub(crate) const MOD_ALT: u32 = 4;
pub(crate) const MOD_META: u32 = 8;
const MOD_BUTTON1: u32 = 1 << 8;
const MOD_BUTTON2: u32 = 1 << 9;
const MOD_BUTTON3: u32 = 1 << 10;

/// GPUI reports each wheel notch as this many lines (`SCROLL_LINES` in its
/// Linux backend); WPE wants non-precise deltas in notches and applies its
/// own line step.
const GPUI_LINES_PER_NOTCH: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PageInput {
    PointerMove {
        x: f64,
        y: f64,
        modifiers: u32,
    },
    PointerButton {
        pressed: bool,
        button: u32,
        x: f64,
        y: f64,
        count: u32,
        modifiers: u32,
    },
    PointerLeave,
    Scroll {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        precise: bool,
        modifiers: u32,
    },
    Key {
        pressed: bool,
        keyval: u32,
        /// Filled in on the engine thread from its keymap.
        keycode: u32,
        modifiers: u32,
    },
}

/// The page input for a pointer event in window coordinates, for a page
/// whose top-left corner is at `origin` and logical viewport is `viewport`.
/// Key and other events give `None`.
pub fn pointer_input(
    event: &PlatformInput,
    origin: Point<Pixels>,
    viewport: Size<Pixels>,
) -> Option<PageInput> {
    let local = |position: Point<Pixels>| {
        let offset = position - origin;
        (
            f64::from(f32::from(offset.x)),
            f64::from(f32::from(offset.y)),
        )
    };
    let input = match event {
        PlatformInput::MouseDown(event) => {
            let (x, y) = local(event.position);
            PageInput::PointerButton {
                pressed: true,
                button: button_number(event.button),
                x,
                y,
                count: event.click_count as u32,
                modifiers: modifier_bits(&event.modifiers, None),
            }
        }
        PlatformInput::MouseUp(event) => {
            let (x, y) = local(event.position);
            PageInput::PointerButton {
                pressed: false,
                button: button_number(event.button),
                x,
                y,
                count: event.click_count as u32,
                modifiers: modifier_bits(&event.modifiers, None),
            }
        }
        PlatformInput::MouseMove(event) => {
            let (x, y) = local(event.position);
            let modifiers = modifier_bits(&event.modifiers, event.pressed_button);
            PageInput::PointerMove { x, y, modifiers }
        }
        PlatformInput::Scroll(event) => {
            let (x, y) = local(event.position);
            let (dx, dy, precise) = scroll_deltas(event.delta, viewport);
            let modifiers = modifier_bits(&event.modifiers, None);
            PageInput::Scroll {
                x,
                y,
                dx,
                dy,
                precise,
                modifiers,
            }
        }
        PlatformInput::MouseExited(_) => PageInput::PointerLeave,
        _ => return None,
    };
    Some(input)
}

pub fn modifier_bits(modifiers: &Modifiers, pressed: Option<MouseButton>) -> u32 {
    let mut bits = 0;
    for (on, bit) in [
        (modifiers.control, MOD_CONTROL),
        (modifiers.shift, MOD_SHIFT),
        (modifiers.alt, MOD_ALT),
        (modifiers.platform, MOD_META),
    ] {
        if on {
            bits |= bit;
        }
    }
    bits | match pressed {
        Some(MouseButton::Left) => MOD_BUTTON1,
        Some(MouseButton::Middle) => MOD_BUTTON2,
        Some(MouseButton::Right) => MOD_BUTTON3,
        _ => 0,
    }
}

/// WPE numbers buttons like X11: primary 1, middle 2, secondary 3, back 8,
/// forward 9.
pub fn button_number(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 3,
        MouseButton::Navigate(NavigationDirection::Back) => 8,
        MouseButton::Navigate(NavigationDirection::Forward) => 9,
    }
}

/// GPUI and WPE share a sign convention: negative y scrolls the page down.
/// Touchpad and page deltas stay precise pixels; wheel deltas become notches.
pub fn scroll_deltas(delta: ScrollDelta, viewport: Size<Pixels>) -> (f64, f64, bool) {
    let viewport_width = f64::from(f32::from(viewport.width));
    let viewport_height = f64::from(f32::from(viewport.height));
    match delta {
        ScrollDelta::Pixels(p) => (f64::from(f32::from(p.x)), f64::from(f32::from(p.y)), true),
        ScrollDelta::Lines(p) => (
            f64::from(p.x) / GPUI_LINES_PER_NOTCH,
            f64::from(p.y) / GPUI_LINES_PER_NOTCH,
            false,
        ),
        ScrollDelta::Pages(p) => (
            f64::from(p.x) * viewport_width,
            f64::from(p.y) * viewport_height,
            true,
        ),
    }
}

/// XKB keysym for a GPUI keystroke, or `None` for keys the page can't use.
pub fn keyval(keystroke: &Keystroke) -> Option<u32> {
    if let Some(sym) = named_keysym(&keystroke.key) {
        return Some(sym);
    }
    let text = keystroke.key_char.as_deref().unwrap_or(&keystroke.key);
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(char_keysym(c)),
        _ => None,
    }
}

/// Keysyms equal Latin-1 code points; other characters use the Unicode
/// keysym range.
fn char_keysym(c: char) -> u32 {
    let code = c as u32;
    if (0x20..=0x7e).contains(&code) || (0xa0..=0xff).contains(&code) {
        code
    } else {
        0x0100_0000 + code
    }
}

fn named_keysym(key: &str) -> Option<u32> {
    let sym = match key {
        "enter" => 0xff0d,
        "backspace" => 0xff08,
        "tab" => 0xff09,
        "escape" => 0xff1b,
        "delete" => 0xffff,
        "insert" => 0xff63,
        "home" => 0xff50,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "end" => 0xff57,
        "space" => 0x20,
        _ => return function_keysym(key),
    };
    Some(sym)
}

/// `f1`..`f35` map to the contiguous XK_F1.. range.
fn function_keysym(key: &str) -> Option<u32> {
    let n: u32 = key.strip_prefix('f')?.parse().ok()?;
    (1..=35).contains(&n).then(|| 0xffbe + n - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px, size};

    fn keystroke(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.into(),
            key_char: key_char.map(Into::into),
        }
    }

    #[test]
    fn pointer_events_become_page_local_input() {
        let origin = point(px(228.), px(44.));
        let viewport = size(px(800.), px(600.));
        let down = PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
            button: MouseButton::Right,
            position: point(px(450.), px(272.)),
            click_count: 2,
            ..Default::default()
        });
        assert_eq!(
            pointer_input(&down, origin, viewport),
            Some(PageInput::PointerButton {
                pressed: true,
                button: 3,
                x: 222.,
                y: 228.,
                count: 2,
                modifiers: 0,
            })
        );
        let drag = PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
            position: point(px(100.), px(20.)),
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        });
        assert_eq!(
            pointer_input(&drag, origin, viewport),
            Some(PageInput::PointerMove {
                x: -128.,
                y: -24.,
                modifiers: MOD_BUTTON1,
            })
        );
        let exited = PlatformInput::MouseExited(Default::default());
        assert_eq!(
            pointer_input(&exited, origin, viewport),
            Some(PageInput::PointerLeave)
        );
        let key = PlatformInput::ModifiersChanged(Default::default());
        assert_eq!(pointer_input(&key, origin, viewport), None);
    }

    #[test]
    fn release_outside_the_page_preserves_position_button_and_modifiers() {
        let origin = point(px(228.), px(44.));
        let viewport = size(px(800.), px(600.));
        let release = PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
            button: MouseButton::Middle,
            position: point(px(200.), px(40.)),
            click_count: 1,
            modifiers: Modifiers {
                alt: true,
                ..Default::default()
            },
        });
        assert_eq!(
            pointer_input(&release, origin, viewport),
            Some(PageInput::PointerButton {
                pressed: false,
                button: 2,
                x: -28.,
                y: -4.,
                count: 1,
                modifiers: 4,
            })
        );
    }

    #[test]
    fn scroll_events_preserve_page_position_and_scroll_units() {
        let origin = point(px(228.), px(44.));
        let viewport = size(px(800.), px(600.));
        for (delta, dx, dy, precise) in [
            (ScrollDelta::Lines(point(6., -3.)), 2., -1., false),
            (ScrollDelta::Pixels(point(px(6.), px(-3.))), 6., -3., true),
            (ScrollDelta::Pages(point(0.25, -0.5)), 200., -300., true),
        ] {
            let scroll = PlatformInput::Scroll(gpui_kit::ScrollEvent {
                position: point(px(250.), px(100.)),
                delta,
                modifiers: Modifiers {
                    control: true,
                    ..Default::default()
                },
                ..Default::default()
            });
            assert_eq!(
                pointer_input(&scroll, origin, viewport),
                Some(PageInput::Scroll {
                    x: 22.,
                    y: 56.,
                    dx,
                    dy,
                    precise,
                    modifiers: 1,
                })
            );
        }
    }

    #[test]
    fn printable_keys_use_the_typed_character() {
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            keyval(&keystroke("a", Some("a"), Modifiers::default())),
            Some(0x61)
        );
        assert_eq!(keyval(&keystroke("a", Some("A"), shift)), Some(0x41));
        assert_eq!(
            keyval(&keystroke("1", Some("!"), Modifiers::default())),
            Some(0x21)
        );
        assert_eq!(
            keyval(&keystroke("e", Some("é"), Modifiers::default())),
            Some(0xe9)
        );
        assert_eq!(
            keyval(&keystroke("q", Some("ж"), Modifiers::default())),
            Some(0x0100_0436)
        );
        // The first character past Latin-1 uses the Unicode keysym range.
        assert_eq!(
            keyval(&keystroke("a", Some("Ā"), Modifiers::default())),
            Some(0x0100_0100)
        );
    }

    #[test]
    fn control_combinations_fall_back_to_the_key() {
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        assert_eq!(keyval(&keystroke("c", None, ctrl)), Some(0x63));
    }

    #[test]
    fn named_keys_map_to_keysyms() {
        let none = Modifiers::default();
        for (key, expected) in [
            ("enter", 0xff0d),
            ("backspace", 0xff08),
            ("tab", 0xff09),
            ("escape", 0xff1b),
            ("delete", 0xffff),
            ("insert", 0xff63),
            ("home", 0xff50),
            ("left", 0xff51),
            ("up", 0xff52),
            ("right", 0xff53),
            ("down", 0xff54),
            ("pageup", 0xff55),
            ("pagedown", 0xff56),
            ("end", 0xff57),
            ("f1", 0xffbe),
            ("f12", 0xffc9),
            ("f35", 0xffe0),
        ] {
            assert_eq!(keyval(&keystroke(key, None, none)), Some(expected), "{key}");
        }
        assert_eq!(keyval(&keystroke("space", Some(" "), none)), Some(0x20));
        assert_eq!(keyval(&keystroke("shift_l", None, none)), None);
        assert_eq!(keyval(&keystroke("f0", None, none)), None);
        assert_eq!(keyval(&keystroke("f36", None, none)), None);
    }

    #[test]
    fn modifiers_and_held_button_become_wpe_bits() {
        let mods = Modifiers {
            control: true,
            shift: true,
            platform: true,
            ..Default::default()
        };
        assert_eq!(
            modifier_bits(&mods, Some(MouseButton::Left)),
            MOD_CONTROL | MOD_SHIFT | MOD_META | MOD_BUTTON1
        );
        assert_eq!(modifier_bits(&Modifiers::default(), None), 0);
        // WPE's button masks follow X11: Button1Mask is bit 8.
        assert_eq!(
            modifier_bits(&Modifiers::default(), Some(MouseButton::Left)),
            0x100
        );
        assert_eq!(modifier_bits(&mods, Some(MouseButton::Middle)), 0x20b);
        assert_eq!(modifier_bits(&mods, Some(MouseButton::Right)), 0x40b);
    }

    #[test]
    fn buttons_use_x11_numbers() {
        for (button, expected) in [
            (MouseButton::Left, 1),
            (MouseButton::Middle, 2),
            (MouseButton::Right, 3),
            (MouseButton::Navigate(NavigationDirection::Back), 8),
            (MouseButton::Navigate(NavigationDirection::Forward), 9),
        ] {
            assert_eq!(button_number(button), expected);
        }
    }

    #[test]
    fn wheel_lines_become_notches_and_touchpad_is_precise() {
        let viewport = size(px(800.0), px(600.0));
        // One notch down, as GPUI's Wayland backend reports it.
        assert_eq!(
            scroll_deltas(ScrollDelta::Lines(point(0.0, -3.0)), viewport),
            (0.0, -1.0, false)
        );
        assert_eq!(
            scroll_deltas(ScrollDelta::Pixels(point(px(3.0), px(-7.0))), viewport),
            (3.0, -7.0, true)
        );
    }

    #[test]
    fn keysyms_use_latin1_only_for_printable_code_points() {
        let char_key = |c: char| keyval(&keystroke(&c.to_string(), None, Modifiers::default()));
        assert_eq!(char_key('~'), Some(0x7e));
        assert_eq!(char_key('\u{7f}'), Some(0x0100_007f));
        assert_eq!(char_key('\u{9f}'), Some(0x0100_009f));
        assert_eq!(char_key('\u{a0}'), Some(0xa0));
        assert_eq!(char_key('ÿ'), Some(0xff));
        assert_eq!(char_key('Ā'), Some(0x0100_0100));
    }

    #[test]
    fn named_keys_without_text_still_reach_the_page() {
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        assert_eq!(keyval(&keystroke("space", None, ctrl)), Some(0x20));
    }
}
