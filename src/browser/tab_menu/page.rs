//! Render page actions in the same overlay as the sidebar menus.

use std::rc::Rc;

use super::{Action, Browser, Menu, Row, Target, reopen_engine_row};
use crate::browser::TabState;
use crate::engine::{Command, PageContextMenuRow, TabId, osso};
use gpui_kit::*;

#[derive(Clone)]
pub(in crate::browser) struct PageTarget {
    pub(super) tab: TabId,
    pub(super) invocation: u64,
    rows: Rc<[PageContextMenuRow]>,
}

impl PageTarget {
    pub(super) fn menu(&self) -> Menu {
        let mut rows: Vec<_> = self.rows.iter().map(page_row).collect();
        if osso::is_available() {
            rows.extend([Row::Separator, reopen_engine_row(true)]);
        }
        Menu {
            tools: vec![],
            rows,
        }
    }
}

impl TabState {
    pub(super) fn osso_page_menu(&self) -> Menu {
        Menu {
            tools: vec![],
            rows: vec![
                Row::conditional("Back", self.can_back, Action::PageBack),
                Row::conditional("Forward", self.can_forward, Action::PageForward),
                Row::action("Reload", Action::Reload),
                Row::Separator,
                reopen_engine_row(false),
            ],
        }
    }
}

fn page_row(row: &PageContextMenuRow) -> Row {
    let PageContextMenuRow::Item {
        id,
        label,
        enabled,
        checked,
        submenu,
        is_paste,
    } = row
    else {
        return Row::Separator;
    };
    let label = if *checked == Some(true) {
        format!("✓ {label}")
    } else {
        label.clone()
    };
    if *enabled && !submenu.is_empty() {
        return Row::submenu(label, submenu.iter().map(page_row).collect());
    }
    Row::conditional(
        label,
        *enabled,
        Action::PageItem {
            id: *id,
            paste: *is_paste,
        },
    )
}

impl Browser {
    pub(in crate::browser) fn page_menu_is_for(&self, tab: TabId) -> bool {
        match self.tab_menu.as_ref().map(|menu| &menu.target) {
            Some(Target::Page(target)) => target.tab == tab,
            Some(Target::OssoPage(target)) => *target == tab,
            _ => false,
        }
    }

    pub(super) fn active_osso_page(&self, tab: TabId) -> Option<&TabState> {
        if self.active_web_tab() != Some(tab) {
            return None;
        }
        self.tabs.get(&tab).filter(|state| state.is_osso())
    }

    pub(in crate::browser) fn open_osso_page_menu(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_osso_page(tab).is_some() {
            self.open_tab_menu(Target::OssoPage(tab), window.mouse_position(), window, cx);
        }
    }

    pub(super) fn activate_osso_page_menu_item(
        &mut self,
        tab: TabId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.active_osso_page(tab) else {
            return;
        };
        let (can_back, can_forward) = (state.can_back, state.can_forward);
        self.focus_content(window, cx);
        match action {
            Action::PageBack if can_back => self.go_back(),
            Action::PageForward if can_forward => self.go_forward(),
            Action::Reload => self.reload(),
            Action::ReopenWithEngine { osso } => self.reopen_with_engine(&[tab], osso, window, cx),
            _ => {}
        }
    }

    pub(in crate::browser) fn open_page_context_menu(
        &mut self,
        tab: TabId,
        invocation: u64,
        position: Option<(i32, i32)>,
        rows: Vec<PageContextMenuRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_web_tab() != Some(tab) || rows.is_empty() {
            self.engine
                .send(Command::DismissPageContextMenu { tab, invocation });
            return;
        }
        let anchor = position.map_or_else(
            || window.mouse_position(),
            |(x, y)| self.page.read(cx).window_position(x, y),
        );
        let target = PageTarget {
            tab,
            invocation,
            rows: rows.into(),
        };
        self.open_tab_menu(Target::Page(target), anchor, window, cx);
    }

    pub(super) fn activate_page_menu_item(
        &mut self,
        target: PageTarget,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Action::ReopenWithEngine { osso } = action {
            let PageTarget {
                tab, invocation, ..
            } = target;
            self.engine
                .send(Command::DismissPageContextMenu { tab, invocation });
            self.reopen_with_engine(&[tab], osso, window, cx);
            return;
        }
        let Action::PageItem { id, paste } = action else {
            return;
        };
        if self.active_web_tab() != Some(target.tab) {
            return;
        }
        self.focus_content(window, cx);
        let paste_text = if paste {
            cx.read_from_clipboard().and_then(|item| item.text())
        } else {
            None
        };
        self.engine.send(Command::ActivatePageContextMenu {
            tab: target.tab,
            invocation: target.invocation,
            item: id,
            paste_text,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{PageContextMenuRow, TabState, page_row};
    use crate::browser::tab_menu::{Entry, Row};

    fn item(
        label: &str,
        enabled: bool,
        checked: Option<bool>,
        submenu: Vec<PageContextMenuRow>,
    ) -> PageContextMenuRow {
        PageContextMenuRow::Item {
            id: 7,
            label: label.into(),
            enabled,
            checked,
            is_paste: false,
            submenu,
        }
    }

    /// The row label, and whether it opens a submenu or runs an action.
    fn describe(row: &Row) -> (String, &'static str) {
        let Row::Item(item) = row else {
            return ("-".into(), "separator");
        };
        let kind = match &item.entry {
            Entry::Submenu(_) => "submenu",
            Entry::Run(Some(_)) => "run",
            #[cfg(feature = "containers")]
            Entry::Run(None) | Entry::Info => "disabled",
            #[cfg(not(feature = "containers"))]
            Entry::Run(None) => "disabled",
        };
        (item.label.to_string(), kind)
    }

    #[test]
    fn osso_page_menu_disables_unavailable_history_actions() {
        for (can_back, can_forward) in [(false, true), (true, false)] {
            let tab = TabState {
                can_back,
                can_forward,
                ..TabState::default()
            };
            let describe_history = |label: &str, available| {
                (label.to_owned(), if available { "run" } else { "disabled" })
            };
            let described: Vec<_> = tab.osso_page_menu().rows.iter().map(describe).collect();
            assert_eq!(
                described,
                [
                    describe_history("Back", can_back),
                    describe_history("Forward", can_forward),
                    ("Reload".into(), "run"),
                    ("-".into(), "separator"),
                    ("Reopen with WebKit".into(), "run"),
                ]
            );
        }
    }

    #[test]
    fn page_rows_mark_checked_items_and_open_only_enabled_submenus() {
        let child = || vec![item("Child", true, None, Vec::new())];
        let rows = [
            item("Spelling", true, Some(true), Vec::new()),
            item("Grammar", true, Some(false), Vec::new()),
            item("Languages", true, None, child()),
            item("Locked", false, None, child()),
            PageContextMenuRow::Separator,
        ];
        let described: Vec<_> = rows.iter().map(|row| describe(&page_row(row))).collect();
        assert_eq!(
            described,
            [
                ("✓ Spelling".into(), "run"),
                ("Grammar".into(), "run"),
                ("Languages".into(), "submenu"),
                ("Locked".into(), "disabled"),
                ("-".into(), "separator"),
            ]
        );
    }
}
