use super::{Browser, TabId};
use gpui_kit::{Context, SharedString, Window};

impl Browser {
    pub(super) fn group_from_shortcut(
        &mut self,
        ids: &[TabId],
        activate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(&first) = ids.first() else { return };
        if self.tree.is_pinned(first) || !self.prefs.borrow().bool("tabs.tree") {
            return;
        }
        let members = self
            .tree
            .branch_roots(ids)
            .into_iter()
            .flat_map(|root| self.tree.branch(root));
        let pages: Vec<_> = members.filter_map(|id| self.tabs.get(&id)).collect();
        let titles: Vec<_> = pages.iter().map(|tab| tab.title.as_str()).collect();
        let sites: Vec<_> = pages
            .iter()
            .filter_map(|tab| url::Url::parse(&tab.url).ok())
            .filter_map(|url| url.host_str().map(str::to_owned))
            .collect();
        let sites: Vec<_> = sites.iter().map(String::as_str).collect();
        let title = group_title(&titles, &sites).map(|title| SharedString::from(title.to_owned()));
        self.create_tab_group(ids, activate, title, window, cx);
        self.session_changed(cx);
        cx.notify();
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
}
