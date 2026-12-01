//! Test helper: one long-lived wlr virtual pointer driven from stdin.
//!
//! `wlrctl` makes a new virtual pointer per command, so a click arrives on a
//! device that never moved and the surface never gets pointer focus. This
//! keeps a single device for a whole test run.
//!
//! usage: vpointer WIDTH HEIGHT, then one command per line:
//!   move X Y | down BUTTON | up BUTTON | click BUTTON | scroll STEPS | scrollx STEPS
//! BUTTON is left, middle or right; positive STEPS scroll down. Each command
//! is answered with "ok" once the compositor has processed it.

use std::io::{BufRead, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ignore ZwlrVirtualPointerV1);

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

fn button_code(name: &str) -> Result<u32, String> {
    match name {
        "left" => Ok(BTN_LEFT),
        "right" => Ok(BTN_RIGHT),
        "middle" => Ok(BTN_MIDDLE),
        other => Err(format!("unknown button {other}")),
    }
}

fn now_ms() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u32)
        .unwrap_or(0)
}

fn parse<T: std::str::FromStr>(word: Option<&str>, what: &str) -> Result<T, String> {
    word.and_then(|w| w.parse().ok())
        .ok_or_else(|| format!("missing or bad {what}"))
}

fn run_command(
    pointer: &ZwlrVirtualPointerV1,
    line: &str,
    extent: (u32, u32),
) -> Result<(), String> {
    let mut words = line.split_whitespace();
    let time = now_ms();
    match words.next() {
        Some("move") => {
            let x: u32 = parse(words.next(), "x")?;
            let y: u32 = parse(words.next(), "y")?;
            pointer.motion_absolute(time, x, y, extent.0, extent.1);
        }
        Some(verb @ ("down" | "up" | "click")) => {
            let code = button_code(words.next().unwrap_or("left"))?;
            if verb != "up" {
                pointer.button(time, code, wl_pointer::ButtonState::Pressed);
                pointer.frame();
            }
            if verb != "down" {
                pointer.button(time, code, wl_pointer::ButtonState::Released);
            }
        }
        Some(verb @ ("scroll" | "scrollx")) => {
            let steps: i32 = parse(words.next(), "steps")?;
            let axis = if verb == "scrollx" {
                wl_pointer::Axis::HorizontalScroll
            } else {
                wl_pointer::Axis::VerticalScroll
            };
            pointer.axis_source(wl_pointer::AxisSource::Wheel);
            pointer.axis_discrete(time, axis, 15.0 * f64::from(steps), steps);
        }
        _ => return Err(format!("unknown command {line:?}")),
    }
    pointer.frame();
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<u32> = std::env::args()
        .skip(1)
        .map(|a| a.parse())
        .collect::<Result<_, _>>()?;
    let [width, height] = args[..] else {
        return Err("usage: vpointer WIDTH HEIGHT".into());
    };
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
    let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ())?;
    let pointer = manager.create_virtual_pointer(Some(&seat), &qh, ());
    queue.roundtrip(&mut State)?;

    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        match run_command(&pointer, &line, (width, height)) {
            Ok(()) => {
                queue.roundtrip(&mut State)?;
                writeln!(out, "ok")?;
            }
            Err(error) => writeln!(out, "error {error}")?,
        }
        out.flush()?;
    }
    pointer.destroy();
    queue.roundtrip(&mut State)?;
    Ok(())
}
