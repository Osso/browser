//! Route a released sidebar drag to the browser window under the pointer.
//!
//! Wayland's implicit pointer grab sends the release to the source and then
//! enters the destination. Keep the payload inside this process across those
//! events. This does not offer data to other applications.

use std::time::Duration;

use gpui_kit::*;

use super::{Browser, browser_app};
use crate::bookmarks::{BookmarkId, Drop as BookmarkDrop};
use crate::engine::TabId;
use crate::tabs::Drop as TabDrop;

// Let the compositor deliver the pointer enter before treating the release as
// outside the browser. A new press cancels the pending release.
const POINTER_ENTER_WAIT: Duration = Duration::from_millis(100);

pub(super) enum WindowPayload {
    Tabs { ids: Vec<TabId>, tear_off: bool },
    Bookmarks(Vec<BookmarkId>),
}

pub(super) enum DropDestination {
    Tabs(TabDrop),
    Bookmarks(BookmarkDrop),
}

struct ReleasedDrag {
    source: WindowId,
    private: bool,
    payload: WindowPayload,
}

#[derive(Default)]
struct PendingDrop {
    serial: u64,
    released: Option<ReleasedDrag>,
}

impl Global for PendingDrop {}

pub(super) fn cancel_release(cx: &mut App) {
    if cx.has_global::<PendingDrop>() {
        cx.global_mut::<PendingDrop>().released = None;
    }
}

pub(super) fn queue_release(browser: &Browser, payload: WindowPayload, cx: &mut App) {
    let pending = cx.default_global::<PendingDrop>();
    pending.serial += 1;
    let serial = pending.serial;
    pending.released = Some(ReleasedDrag {
        source: browser.window_controls.id,
        private: browser.private,
        payload,
    });
    let timer = cx.background_executor().timer(POINTER_ENTER_WAIT);
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| expire_release(serial, cx));
    })
    .detach();
}

fn expire_release(serial: u64, cx: &mut App) {
    let pending = cx.global_mut::<PendingDrop>();
    if pending.serial != serial {
        return;
    }
    let Some(release) = pending.released.take() else {
        return;
    };
    let WindowPayload::Tabs {
        ids,
        tear_off: true,
    } = release.payload
    else {
        return;
    };
    if let Some(source) = find_window(release.source, cx) {
        let _ = source.update(cx, |browser, window, cx| {
            browser.move_tabs_to_new_window(&ids, window, cx)
        });
    }
}

pub(super) fn drop_area(
    cx: &Context<Browser>,
    destination: impl Fn(&Browser, Point<Pixels>, Bounds<Pixels>) -> Option<DropDestination> + 'static,
) -> impl IntoElement {
    let dispatch = cx.listener(
        move |browser, (position, bounds): &(Point<Pixels>, Bounds<Pixels>), _, cx| {
            if !can_drop_in(browser, cx) {
                return;
            }
            if let Some(target) = destination(browser, *position, *bounds) {
                claim_drop(browser.window_controls.id, target, cx);
            }
        },
    );
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && event.pressed_button.is_none()
                    && hitbox.is_hovered(window)
                {
                    dispatch(&(event.position, bounds), window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn can_drop_in(browser: &Browser, cx: &App) -> bool {
    cx.try_global::<PendingDrop>()
        .and_then(|pending| pending.released.as_ref())
        .is_some_and(|release| {
            release.source != browser.window_controls.id && release.private == browser.private
        })
}

fn claim_drop(id: WindowId, destination: DropDestination, cx: &mut App) {
    let pending = cx.global_mut::<PendingDrop>();
    let Some(release) = pending.released.as_ref() else {
        return;
    };
    let compatible = matches!(
        (&release.payload, &destination),
        (WindowPayload::Tabs { .. }, DropDestination::Tabs(_))
            | (WindowPayload::Bookmarks(_), DropDestination::Bookmarks(_))
    );
    if !compatible {
        return;
    }
    let release = pending
        .released
        .take()
        .expect("available window drag release");
    cx.defer(move |cx| transfer_drop(id, release, destination, cx));
}

fn transfer_drop(id: WindowId, release: ReleasedDrag, kind: DropDestination, cx: &mut App) {
    let Some(destination) = find_window(id, cx) else {
        return;
    };
    match (release.payload, kind) {
        (WindowPayload::Tabs { ids, .. }, DropDestination::Tabs(target)) => {
            let Some(source) = find_window(release.source, cx) else {
                return;
            };
            let _ = source.update(cx, |browser, window, cx| {
                browser.drop_tabs_in_window(&ids, &destination, target, window, cx);
            });
        }
        (WindowPayload::Bookmarks(ids), DropDestination::Bookmarks(target)) => {
            let _ = destination.update(cx, |browser, window, cx| {
                browser.drop_bookmarks_from_window(&ids, target, window, cx);
            });
        }
        _ => unreachable!("only matching destinations can claim a drag"),
    }
}

fn find_window(id: WindowId, cx: &App) -> Option<browser_app::BrowserWindow> {
    browser_app::windows(cx)
        .into_iter()
        .find(|window| window.id() == id)
}
