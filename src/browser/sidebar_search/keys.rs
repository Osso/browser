use gpui_kit::*;

use super::{Browser, Destination, ResultKey};
use crate::browser::tab_menu::Target;
use crate::settings::SearchShortcut;

impl Browser {
    pub(in crate::browser) fn intercept_sidebar_search_keys(
        &self,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let focus = self.sidebar_search.input.read(cx).focus_handle(cx);
        let browser = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            if focus.is_focused(window) {
                let _ = browser.update(cx, |this, cx| {
                    this.dispatch_search_key(&event.keystroke, window, cx)
                });
            }
        })
    }

    fn dispatch_search_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if selects_all_results(key) {
            self.toggle_search_result_selection(cx);
            return;
        }
        if key.key == "menu" || (key.key == "f10" && key.modifiers.shift) {
            self.open_search_result_menu(window, cx);
            return;
        }
        let destination = {
            let prefs = self.prefs.borrow();
            [
                ("search.bookmarks_shortcut", Destination::Bookmarks),
                ("search.history_shortcut", Destination::History),
            ]
            .into_iter()
            .find_map(|(name, destination)| {
                shortcut_matches(prefs.str(name), key).then_some(destination)
            })
        };
        let Some(destination) = destination else {
            return;
        };
        cx.stop_propagation();
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        self.sidebar_search.preview =
            (self.sidebar_destination() != destination).then_some(destination);
        self.refresh_search_results(cx);
    }

    pub(in crate::browser) fn open_search_result_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        let results = self.search_results();
        let chosen = results
            .iter()
            .find(|(_, key)| self.sidebar_search.selected(key))
            .or_else(|| results.iter().find(|(_, key)| self.result_is_selected(key)));
        let Some((index, key)) = chosen.or_else(|| results.first()) else {
            return;
        };
        let bounds = match key {
            ResultKey::Tab(_) => self.sidebar_search.tab_list.bounds_for_item(*index),
            ResultKey::Bookmark(_) => self.sidebar_search.scroll.bounds_for_item(*index),
        };
        let Some(bounds) = bounds else {
            return;
        };
        cx.stop_propagation();
        let origin = point(bounds.left(), bounds.bottom());
        match key {
            ResultKey::Tab(id) => self.open_tab_menu(Target::Tab(*id), origin, window, cx),
            ResultKey::Bookmark(id) => self.open_bookmark_menu(*id, origin, window, cx),
        }
    }

    fn toggle_search_result_selection(&mut self, cx: &mut Context<Self>) {
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        if self.sidebar_search.needle().is_none() {
            return;
        }
        if self.sidebar_destination() == Destination::Bookmarks {
            cx.stop_propagation();
            self.toggle_bookmark_search_results(cx);
            return;
        }
        let matched = self.search_tab_ids();
        if matched.is_empty() {
            return;
        }
        cx.stop_propagation();
        let already_selected = matched.iter().all(|tab| self.selection.contains(*tab));
        self.sidebar_search.selected = None;
        if already_selected {
            self.selection.clear();
        } else {
            self.selection.select_ids(matched);
        }
        cx.notify();
    }
}

fn selects_all_results(key: &Keystroke) -> bool {
    let mods = &key.modifiers;
    let control_shift = mods.control && mods.shift;
    let extra_modifiers = mods.alt || mods.platform;
    control_shift && !extra_modifiers && key.key.eq_ignore_ascii_case("a")
}

fn shortcut_matches(preference: &str, key: &Keystroke) -> bool {
    let Some(shortcut) = SearchShortcut::parse(preference) else {
        return false;
    };
    let actual = &key.modifiers;
    let modifiers_match = shortcut.ctrl == actual.control
        && shortcut.alt == actual.alt
        && shortcut.meta == actual.platform;
    modifiers_match && !actual.shift && shortcut.key.eq_ignore_ascii_case(&key.key)
}
