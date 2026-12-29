//! Character references in HTML that the user pastes.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("&(?:#(?P<decimal>[0-9]{1,7})|#[xX](?P<hex>[0-9a-fA-F]{1,6})|(?P<name>amp|lt|gt|quot|apos|nbsp));")
        .expect("valid reference expression")
});

/// Decodes numbers and the names that programs write. Other names stay as they are.
pub(super) fn decode(html: &str) -> Cow<'_, str> {
    REFERENCE.replace_all(html, |parts: &Captures<'_>| {
        character(parts).map_or_else(|| parts[0].to_owned(), String::from)
    })
}

fn character(parts: &Captures<'_>) -> Option<char> {
    if let Some(name) = parts.name("name") {
        return Some(match name.as_str() {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => '\u{a0}',
        });
    }
    let (digits, radix) = match parts.name("hex") {
        Some(digits) => (digits, 16),
        None => (parts.name("decimal")?, 10),
    };
    char::from_u32(u32::from_str_radix(digits.as_str(), radix).ok()?).filter(|&c| c != '\0')
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn known_references_decode_once_and_others_stay() {
        assert_eq!(decode("?a=1&amp;b=2&#38;c&#x3D;3"), "?a=1&b=2&c=3");
        assert_eq!(decode("&lt;Caf&#233;&gt;"), "<Caf\u{e9}>");
        assert_eq!(
            decode("&amp;lt; &copy; &#0; &#xD800; a&b=1"),
            "&lt; &copy; &#0; &#xD800; a&b=1"
        );
    }
}
