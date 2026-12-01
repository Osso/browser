use url::Url;

pub(super) fn group_title(pages: &[(&str, &str)]) -> String {
    let Some(&(first, _)) = pages.first() else {
        return String::new();
    };
    let titles: Vec<_> = pages.iter().map(|&(title, _)| title).collect();
    let common = common_substring(&titles);
    if !common.starts_with(char::is_uppercase) {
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

fn common_substring<'a>(values: &[&'a str]) -> &'a str {
    let Some((&first, others)) = values.split_first() else {
        return "";
    };
    let others: Vec<_> = others.iter().map(|text| text.to_lowercase()).collect();
    let boundaries: Vec<_> = first
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(first.len()))
        .collect();
    let mut longest = "";
    for (start, &byte) in boundaries[..boundaries.len() - 1].iter().enumerate() {
        let suffix = &boundaries[start + 1..];
        let longest_here =
            common_prefix(&first[byte..], suffix.iter().map(|end| end - byte), &others);
        if longest_here.len() > longest.len() {
            longest = longest_here;
        }
    }
    longest
}

fn common_prefix<'a>(
    input: &'a str,
    ends: impl Iterator<Item = usize>,
    others: &[String],
) -> &'a str {
    let matched = ends.map(|end| &input[..end]).take_while(|candidate| {
        let lowercase = candidate.to_lowercase();
        others.iter().all(|other| other.contains(&lowercase))
    });
    matched.last().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::group_title;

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
    }
}
