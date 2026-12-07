use super::{Browser, TabId};
use crate::browser::tab_menu::GROUP_URL;
use crate::tabs::Drop;
use gpui_kit::{Context, SharedString, Window};

impl Browser {
    pub(super) fn group_from_shortcut(
        &mut self,
        ids: &[TabId],
        activate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let members = self.shortcut_group_members(ids);
        let Some(&first) = members.first() else {
            return;
        };
        let Some(position) = self.tree.shortcut_group_position(first) else {
            return;
        };
        let title = self.shortcut_group_title(&members);
        let Some(container) = self.tabs.get(&first).map(|tab| tab.container.clone()) else {
            return;
        };
        let Some(group) = self.open_menu_tab(position, container, window, cx) else {
            return;
        };
        self.move_shortcut_group_members(group, members, cx);
        self.load_tab_url(group, GROUP_URL, window, cx);
        self.update_tab(group, |tab| tab.custom_title = title);
        if activate {
            self.select_tab(group, window, cx);
        }
        self.selection.clear();
        self.finish_tab_move(group, window, cx);
    }

    fn shortcut_group_members(&self, ids: &[TabId]) -> Vec<TabId> {
        if self.tree.is_flat() {
            return self.tree.command_move_ids(ids);
        }
        self.tree
            .branch_roots(ids)
            .into_iter()
            .flat_map(|id| self.tree.branch(id))
            .collect()
    }

    fn move_shortcut_group_members(
        &mut self,
        group: TabId,
        mut members: Vec<TabId>,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.tree.panel(group) else {
            return;
        };
        if self.command_pins_are_local() {
            members.retain(|&id| !self.tree.is_pinned(id));
        }
        let moved = self.tree.move_command_items(
            &members,
            Drop {
                panel,
                parent: Some(group),
                before: None,
            },
        );
        self.refresh_idle_sleep_tabs(moved, cx);
    }

    fn shortcut_group_title(&self, members: &[TabId]) -> Option<SharedString> {
        let pages: Vec<_> = members.iter().filter_map(|id| self.tabs.get(id)).collect();
        let titles: Vec<_> = pages.iter().map(|tab| tab.title.as_str()).collect();
        let sites: Vec<_> = pages
            .iter()
            .filter_map(|tab| url::Url::parse(&tab.url).ok())
            .filter_map(|url| url.host_str().map(str::to_owned))
            .collect();
        let sites: Vec<_> = sites.iter().map(String::as_str).collect();
        group_title(&titles, &sites).map(|title| SharedString::from(title.to_owned()))
    }
}

fn group_title<'a>(titles: &[&'a str], sites: &[&'a str]) -> Option<&'a str> {
    let first = *titles.first()?;
    let common = common_substring(titles);
    let suitable_start = common
        .chars()
        .next()
        .is_some_and(|first| !first.is_lowercase());
    if !suitable_start {
        return Some(first);
    }
    let title = common.trim_matches(|c: char| c.is_whitespace() || "._-—–()/=;:".contains(c));
    if title.chars().count() >= 4 {
        return Some(title);
    }
    let host = common_substring(sites).trim_start_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    Some(if host.chars().count() >= 4 {
        host
    } else {
        first
    })
}

fn common_substring<'a>(strings: &[&'a str]) -> &'a str {
    let Some((&first, others)) = strings.split_first() else {
        return "";
    };
    if others.is_empty() {
        return first;
    }
    let lowered: Vec<_> = others.iter().map(|text| text.to_lowercase()).collect();
    let boundaries: Vec<_> = first
        .char_indices()
        .map(|(index, _)| index)
        .chain([first.len()])
        .collect();
    let mut end = 1;
    let mut longest = "";
    let mut longest_len = 0;
    for start in 0..boundaries.len().saturating_sub(1) {
        end = end.max(start + 1);
        while let Some(&end_byte) = boundaries.get(end) {
            let candidate = &first[boundaries[start]..end_byte];
            let folded = candidate.to_lowercase();
            if !lowered.iter().all(|text| text.contains(&folded)) {
                break;
            }
            if end - start > longest_len {
                longest = candidate;
                longest_len = end - start;
            }
            end += 1;
        }
    }
    longest
}

#[cfg(test)]
mod tests {
    use super::group_title;

    #[test]
    fn grouped_tabs_share_a_title_or_use_the_first_tab_title() {
        assert_eq!(
            group_title(&["Études (Chapter One)", "Notes: Études"], &[]),
            Some("Études")
        );
        assert_eq!(
            group_title(
                &["Dev 1", "Dev 2"],
                &["www.example.com", "docs.example.com"]
            ),
            Some("example.com")
        );
        assert_eq!(
            group_title(&["An unexpected first page", "The weather"], &[]),
            Some("An unexpected first page")
        );
    }

    #[test]
    fn group_titles_trim_punctuation_and_fall_back_to_the_shared_site() {
        // A single tab keeps its own title, trimmed.
        assert_eq!(group_title(&["Docs."], &[]), Some("Docs"));
        // Equal-length matches keep the earliest one in the first title.
        assert_eq!(group_title(&["Docs Wiki", "Wiki Docs"], &[]), Some("Docs"));
        // A shared phrase starting in lowercase is not a title.
        assert_eq!(
            group_title(&["guide to rust", "the guide"], &[]),
            Some("guide to rust")
        );
        assert_eq!(
            group_title(&["Notes (draft)", "(draft) list"], &[]),
            Some("draft")
        );
        // A short shared title uses the shared host, without "www.".
        let short = ["Ab 1", "Ab 2"];
        assert_eq!(
            group_title(&short, &["mail.abcd", "news.abcd"]),
            Some("abcd")
        );
        assert_eq!(
            group_title(&short, &["www.rust-lang.org", "www.rust-lang.org"]),
            Some("rust-lang.org")
        );
        assert_eq!(group_title(&short, &["a.xyz", "b.xyz"]), Some("Ab 1"));
    }
}
