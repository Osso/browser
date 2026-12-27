//! The proposed WebKit context menu belongs to the view that emitted it.
//! Only its plain rows cross the engine thread; native actions stay here.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::channel::mpsc::UnboundedSender;
use gio::prelude::ActionExt as _;
use serde::{Deserialize, Serialize};
use wpe_webkit::{
    ContextMenu, ContextMenuAction, ContextMenuItem, HitTestResult, LoadEvent, WebView, WebViewExt,
};

use super::{Event, TabId, emit_event};

static NEXT_INVOCATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PageContextMenuRow {
    Separator,
    Item {
        id: u32,
        label: String,
        enabled: bool,
        checked: Option<bool>,
        is_paste: bool,
        submenu: Vec<PageContextMenuRow>,
    },
}

struct MenuInvocation {
    id: u64,
    items: Vec<ContextMenuItem>,
    /// The web address of the link below the pointer.
    link: Option<String>,
}

#[derive(Clone, Default)]
pub(super) struct PageContextMenu(Rc<RefCell<Option<MenuInvocation>>>);

pub(super) enum Selection {
    Paste,
    /// Open this address like a middle click on its link.
    BackgroundLink(String),
    Native(ContextMenuItem),
}

impl PageContextMenu {
    pub(super) fn connect(tab: TabId, view: &WebView, events: &UnboundedSender<Event>) -> Self {
        let state = Self::default();
        let menu_state = state.clone();
        let events = events.clone();
        view.connect_context_menu(move |_, menu, target| {
            menu_state.publish(tab, menu, web_link(target), &events);
            true
        });
        let load_state = state.clone();
        view.connect_load_changed(move |_, event| {
            if matches!(event, LoadEvent::Started | LoadEvent::Committed) {
                load_state.clear();
            }
        });
        let uri_state = state.clone();
        view.connect_uri_notify(move |_| uri_state.clear());
        state
    }

    fn publish(
        &self,
        tab: TabId,
        menu: &ContextMenu,
        link: Option<String>,
        events: &UnboundedSender<Event>,
    ) {
        let mut items = Vec::new();
        let rows = collect_rows(menu, &mut items);
        // WPE emits an empty context-menu signal when the DOM cancels the event.
        if rows.is_empty() {
            self.clear();
            return;
        }
        let invocation = NEXT_INVOCATION.fetch_add(1, Ordering::Relaxed);
        *self.0.borrow_mut() = Some(MenuInvocation {
            id: invocation,
            items,
            link,
        });
        emit_event(
            events,
            Event::PageContextMenu {
                tab,
                invocation,
                position: menu.position(),
                rows,
            },
        );
    }

    pub(super) fn clear(&self) {
        self.0.borrow_mut().take();
    }

    pub(super) fn dismiss(&self, invocation: u64) {
        let mut active = self.0.borrow_mut();
        if active.as_ref().is_some_and(|menu| menu.id == invocation) {
            active.take();
        }
    }

    /// Consume only the current invocation, and never execute an arbitrary action ID.
    pub(super) fn take_selection(&self, invocation: u64, item: u32) -> Option<Selection> {
        let mut active = self.0.borrow_mut();
        let menu = active.as_ref()?;
        if menu.id != invocation {
            return None;
        }
        let item = menu.items.get(item as usize)?.clone();
        let selection = select_item(item, menu.link.as_deref())?;
        active.take();
        Some(selection)
    }
}

/// Other schemes keep WebKit's own action, which opens a tab related to this page.
fn web_link(target: &HitTestResult) -> Option<String> {
    let link = target.link_uri()?;
    let is_web = link.starts_with("http://") || link.starts_with("https://");
    is_web.then(|| link.into())
}

fn collect_rows(menu: &ContextMenu, items: &mut Vec<ContextMenuItem>) -> Vec<PageContextMenuRow> {
    menu.items()
        .into_iter()
        .map(|item| collect_row(item, items))
        .collect()
}

fn collect_row(item: ContextMenuItem, items: &mut Vec<ContextMenuItem>) -> PageContextMenuRow {
    if item.is_separator() {
        return PageContextMenuRow::Separator;
    }
    let id = items.len() as u32;
    items.push(item.clone());
    let submenu = item
        .submenu()
        .map(|menu| collect_rows(&menu, items))
        .unwrap_or_default();
    let action = item.gaction();
    let is_paste = item.stock_action() == ContextMenuAction::Paste;
    // WPE may disable Paste when its clipboard does not yet contain data.
    // Our UI retrieves clipboard data only when the user selects Paste.
    let enabled = is_paste
        || action.as_ref().is_some_and(|action| action.is_enabled())
        || !submenu.is_empty();
    let checked = action
        .and_then(|action| action.state())
        .and_then(|state| state.get::<bool>());
    PageContextMenuRow::Item {
        id,
        label: row_label(&item),
        enabled,
        checked,
        is_paste,
        submenu,
    }
}

/// Browser opens a tab where WebKit asks for a new window.
fn row_label(item: &ContextMenuItem) -> String {
    let label = match item.stock_action() {
        ContextMenuAction::OpenLinkInNewWindow => "Open Link in New Tab",
        ContextMenuAction::OpenImageInNewWindow => "Open Image in New Tab",
        ContextMenuAction::OpenFrameInNewWindow => "Open Frame in New Tab",
        ContextMenuAction::OpenVideoInNewWindow => "Open Video in New Tab",
        ContextMenuAction::OpenAudioInNewWindow => "Open Audio in New Tab",
        _ => return strip_mnemonics(&item.title().unwrap_or_default()),
    };
    label.to_owned()
}

/// WebKit stock titles use underscores for keyboard mnemonics.
fn strip_mnemonics(title: &str) -> String {
    let mut chars = title.chars().peekable();
    let mut label = String::new();
    while let Some(ch) = chars.next() {
        if ch == '_' && chars.next_if_eq(&'_').is_none() {
            continue;
        }
        label.push(ch);
    }
    label
}

fn select_item(item: ContextMenuItem, link: Option<&str>) -> Option<Selection> {
    if item.submenu().is_some() {
        return None;
    }
    match (item.stock_action(), link) {
        (ContextMenuAction::Paste, _) => return Some(Selection::Paste),
        (ContextMenuAction::OpenLinkInNewWindow, Some(link)) => {
            return Some(Selection::BackgroundLink(link.to_owned()));
        }
        _ => {}
    }
    let action = item.gaction()?;
    action.is_enabled().then_some(Selection::Native(item))
}

pub(super) fn writes_plain_text_clipboard(item: &ContextMenuItem) -> bool {
    matches!(
        item.stock_action(),
        ContextMenuAction::Copy | ContextMenuAction::Cut | ContextMenuAction::CopyLinkToClipboard
    )
}

pub(super) fn activate_native(item: ContextMenuItem) {
    if let Some(action) = item.gaction() {
        action.activate(item.gaction_target().as_ref());
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use futures::{StreamExt as _, channel::mpsc::UnboundedReceiver, future::Either};
    use glib::prelude::ObjectExt as _;
    use std::time::Duration;
    use wpe_platform::{Display, DisplayExt, ViewExt};

    unsafe extern "C" {
        fn wpe_display_headless_new() -> *mut wpe_platform::ffi::WPEDisplay;
    }

    #[test]
    fn only_the_current_invocation_can_select_or_dismiss_its_menu() {
        let menu = PageContextMenu::default();
        let install = |id| {
            *menu.0.borrow_mut() = Some(MenuInvocation {
                id,
                items: vec![ContextMenuItem::from_stock_action(ContextMenuAction::Paste)],
                link: None,
            });
        };
        install(5);
        assert!(menu.take_selection(4, 0).is_none());
        menu.dismiss(4);
        assert!(menu.take_selection(5, 1).is_none());
        assert!(matches!(menu.take_selection(5, 0), Some(Selection::Paste)));
        // A selection consumes the invocation.
        assert!(menu.take_selection(5, 0).is_none());

        install(6);
        menu.dismiss(6);
        assert!(menu.take_selection(6, 0).is_none());
    }

    #[test]
    fn a_new_window_row_says_new_tab_and_opens_a_web_link_in_the_background() {
        let link_row =
            || ContextMenuItem::from_stock_action(ContextMenuAction::OpenLinkInNewWindow);
        assert_eq!(row_label(&link_row()), "Open Link in New Tab");
        let image = ContextMenuItem::from_stock_action(ContextMenuAction::OpenImageInNewWindow);
        assert_eq!(row_label(&image), "Open Image in New Tab");

        let selected = select_item(link_row(), Some("https://example.test/a"));
        assert!(
            matches!(selected, Some(Selection::BackgroundLink(url)) if url == "https://example.test/a")
        );
        assert!(!matches!(
            select_item(link_row(), None),
            Some(Selection::BackgroundLink(_))
        ));
    }

    #[test]
    fn stock_menu_titles_drop_mnemonic_underscores_but_keep_doubled_ones() {
        let titles = ["_Open Link", "Save__As", "a___b", "_", "Plain"].map(strip_mnemonics);
        assert_eq!(titles, ["Open Link", "Save_As", "a_b", "", "Plain"]);
    }

    const FIXTURE: &str = r#"<!doctype html>
        <style>body { margin: 0; } div { height: 100px; }</style>
        <div>Normal page</div>
        <div oncontextmenu="event.preventDefault(); document.title = 'blocked'">Custom menu</div>
        <input value="editable text">
    "#;

    pub(in crate::engine) fn fixture_view() -> WebView {
        fixture_view_with(&wpe_webkit::UserContentManager::new())
    }

    pub(in crate::engine) fn fixture_view_with(
        manager: &wpe_webkit::UserContentManager,
    ) -> WebView {
        let display: Display =
            unsafe { glib::translate::from_glib_full(wpe_display_headless_new()) };
        DisplayExt::connect(&display).expect("connect headless display");
        let web_view = WebView::builder()
            .display(&display)
            .network_session(&wpe_webkit::NetworkSession::new_ephemeral())
            .user_content_manager(manager)
            .build();
        let view = web_view.wpe_view().unwrap();
        view.resized(600, 400);
        view.map();
        view.focus_in();
        web_view
    }

    pub(in crate::engine) async fn wait_for_load(view: &WebView, trigger: impl FnOnce()) {
        let (tx, rx) = futures::channel::oneshot::channel();
        let tx = std::cell::Cell::new(Some(tx));
        let handler = view.connect_load_changed(move |_, event| {
            if event == LoadEvent::Finished
                && let Some(tx) = tx.take()
            {
                tx.send(()).ok();
            }
        });
        trigger();
        let timeout = glib::timeout_future(Duration::from_secs(10));
        let result = futures::future::select(rx, timeout).await;
        view.disconnect(handler);
        assert!(
            matches!(result, Either::Left((Ok(()), _))),
            "WebKit did not finish loading"
        );
    }

    fn right_click(view: &WebView, x: f64, y: f64) {
        let view = view.wpe_view().unwrap();
        for pressed in [true, false] {
            super::super::dispatch_input(
                &view,
                crate::input::PageInput::PointerButton {
                    pressed,
                    button: 3,
                    x,
                    y,
                    count: 1,
                    modifiers: 0,
                },
            );
        }
    }

    async fn receive_menu(
        events: &mut UnboundedReceiver<Event>,
    ) -> Option<(u64, Option<(i32, i32)>, Vec<PageContextMenuRow>)> {
        let timeout = glib::timeout_future(Duration::from_secs(2));
        match futures::future::select(events.next(), timeout).await {
            Either::Left((
                Some(Event::PageContextMenu {
                    tab: 7,
                    invocation,
                    position,
                    rows,
                }),
                _,
            )) => Some((invocation, position, rows)),
            Either::Right(_) => None,
            _ => panic!("unexpected menu event"),
        }
    }

    fn stock_item(state: &PageContextMenu, action: ContextMenuAction) -> u32 {
        state
            .0
            .borrow()
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|item| item.stock_action() == action)
            .unwrap() as u32
    }

    #[test]
    #[ignore = "run with scripts/wpe_test.py; requires a WPE headless graphics device"]
    fn actual_webkit_menu_preserves_dom_cancellation_and_native_action_lifecycle() {
        glib::MainContext::default().block_on(async {
            let view = fixture_view();
            let (tx, mut rx) = futures::channel::mpsc::unbounded();
            let state = PageContextMenu::connect(7, &view, &tx);
            wait_for_load(&view, || view.load_html(FIXTURE, None)).await;
            glib::timeout_future(Duration::from_millis(250)).await;

            right_click(&view, 80.0, 30.0);
            let (first, position, rows) = receive_menu(&mut rx).await.expect("normal page menu");
            assert_eq!(position, Some((80, 30)));
            let reload = stock_item(&state, ContextMenuAction::Reload);
            assert!(rows.iter().any(|row| matches!(row, PageContextMenuRow::Item { id, enabled: true, label, .. } if *id == reload && !label.is_empty())));
            let encoded = serde_json::to_string(&rows).unwrap();
            assert_eq!(serde_json::from_str::<Vec<PageContextMenuRow>>(&encoded).unwrap(), rows);

            right_click(&view, 80.0, 130.0);
            assert!(receive_menu(&mut rx).await.is_none(), "preventDefault must suppress the page menu event");
            assert_eq!(view.title().as_deref(), Some("blocked"));
            assert!(state.take_selection(first, reload).is_none());

            right_click(&view, 30.0, 208.0);
            let (editable, _, rows) = receive_menu(&mut rx).await.expect("editable menu");
            let paste = stock_item(&state, ContextMenuAction::Paste);
            assert!(rows.iter().any(|row| matches!(row, PageContextMenuRow::Item { id, enabled: true, is_paste: true, .. } if *id == paste)));
            assert!(matches!(state.take_selection(editable, paste), Some(Selection::Paste)));
            assert!(state.take_selection(editable, paste).is_none());

            right_click(&view, 80.0, 30.0);
            let (second, _, _) = receive_menu(&mut rx).await.expect("second menu");
            right_click(&view, 90.0, 30.0);
            let (latest, _, _) = receive_menu(&mut rx).await.expect("latest menu");
            assert_ne!(second, latest);
            assert!(state.take_selection(second, reload).is_none());
            assert!(PageContextMenu::default().take_selection(latest, reload).is_none());
            state.dismiss(second);
            let reload = stock_item(&state, ContextMenuAction::Reload);
            let Some(Selection::Native(item)) = state.take_selection(latest, reload) else {
                panic!("expected native Reload action");
            };
            wait_for_load(&view, || activate_native(item)).await;
            assert!(state.take_selection(latest, reload).is_none());
            glib::timeout_future(Duration::from_millis(250)).await;

            right_click(&view, 80.0, 30.0);
            let (before_navigation, _, _) = receive_menu(&mut rx).await.expect("menu before navigation");
            let reload = stock_item(&state, ContextMenuAction::Reload);
            wait_for_load(&view, || view.load_html("<h1>Other document</h1>", None)).await;
            assert!(state.take_selection(before_navigation, reload).is_none());
        });
    }
}
