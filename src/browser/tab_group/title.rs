use url::Url;

/// Sidebery's suggested group title for `(title, url)` pages: their common
/// title, else their common host, else the first title.
pub(in crate::browser) fn group_title(pages: &[(&str, &str)]) -> String {
    let Some(&(first, _)) = pages.first() else {
        return String::new();
    };
    let titles: Vec<_> = pages.iter().map(|&(title, _)| title).collect();
    let common = common_substring(&titles);
    // Sidebery accepts any first character that is not lowercase.
    let titled = common.chars().next().is_some_and(|c| !c.is_lowercase());
    if !titled {
        return first.to_owned();
    }
    let title = common.trim_matches(title_delimiter);
    if title.chars().count() >= 4 {
        return title.to_owned();
    }
    let hosts: Vec<_> = pages
        .iter()
        .filter_map(|&(_, url)| Url::parse(url).ok())
        .filter_map(|url| url.host_str().map(str::to_owned))
        .collect();
    let hosts: Vec<_> = hosts.iter().map(String::as_str).collect();
    let host = common_substring(&hosts).trim_start_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.chars().count() >= 4 {
        host.to_owned()
    } else {
        first.to_owned()
    }
}

fn title_delimiter(character: char) -> bool {
    character.is_whitespace() || "._-—–()/=;:".contains(character)
}

/// The longest case-insensitive common substring, earliest in the first value.
fn common_substring<'a>(values: &[&'a str]) -> &'a str {
    let Some((&first, others)) = values.split_first() else {
        return "";
    };
    let others: Vec<_> = others.iter().map(|text| text.to_lowercase()).collect();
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
            if !others.iter().all(|text| text.contains(&folded)) {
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

    fn titled(titles: &[&'static str]) -> Vec<(&'static str, &'static str)> {
        titles.iter().map(|&title| (title, "about:blank")).collect()
    }

    #[test]
    fn suggests_the_common_page_title_or_the_first_tab_title() {
        assert_eq!(
            group_title(&[
                ("Guide - Études", "https://a.test"),
                ("Guide - Notes", "https://b.test")
            ]),
            "Guide"
        );
        assert_eq!(
            group_title(&[("Atlas", "https://a.test"), ("Birch", "https://b.test")]),
            "Atlas"
        );
        assert_eq!(
            group_title(&titled(&["Études (Chapter One)", "Notes: Études"])),
            "Études"
        );
        assert_eq!(
            group_title(&titled(&["An unexpected first page", "The weather"])),
            "An unexpected first page"
        );
        assert_eq!(group_title(&[]), "");
    }

    #[test]
    fn group_titles_trim_punctuation_and_fall_back_to_the_shared_site() {
        // A single tab keeps its own title, trimmed.
        assert_eq!(group_title(&titled(&["Docs."])), "Docs");
        // Equal-length matches keep the earliest one in the first title.
        assert_eq!(group_title(&titled(&["Docs Wiki", "Wiki Docs"])), "Docs");
        // A shared phrase starting in lowercase is not a title, but digits
        // and punctuation are accepted like Sidebery.
        assert_eq!(
            group_title(&titled(&["guide to rust", "the guide"])),
            "guide to rust"
        );
        assert_eq!(
            group_title(&titled(&["2026 Report Q1", "2026 Report Q2"])),
            "2026 Report Q"
        );
        assert_eq!(
            group_title(&titled(&["Notes (draft)", "(draft) list"])),
            "draft"
        );
        // A short shared title uses the shared host, without "www.".
        let site = |urls: [&'static str; 2]| group_title(&[("Ab 1", urls[0]), ("Ab 2", urls[1])]);
        assert_eq!(site(["https://mail.abcd/", "https://news.abcd/"]), "abcd");
        assert_eq!(
            site(["https://www.example.com/", "https://docs.example.com/"]),
            "example.com"
        );
        assert_eq!(
            site(["https://www.rust-lang.org/", "https://www.rust-lang.org/x"]),
            "rust-lang.org"
        );
        assert_eq!(site(["https://a.xyz/", "https://b.xyz/"]), "Ab 1");
    }
}
