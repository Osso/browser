use std::panic::catch_unwind;

use super::{CopyValues, format_selection, named_templates};
use crate::tabs::{Placement, TabTree};

const SEEDS: u64 = 3000;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const URL: &str = "https://example.test/%20";
const TITLE: &str = "Título %U";
const CUSTOM: &str = "日本語 %CT";

// Generate the template and its independent expected expansion together.
// The separator prevents one fragment from changing the meaning of the next.
fn random_template(rng: &mut Rng, bullet: &str, effective_title: &str) -> (String, String) {
    let title_and_url = format!("{effective_title}{URL}");
    let fragments = [
        ("%CT", effective_title),
        ("%T", TITLE),
        ("%U", URL),
        ("%B", bullet),
        ("%CT%U", title_and_url.as_str()),
        ("%X", "%X"),
        ("%C", "%C"),
        ("%🚀", "%🚀"),
        ("%%", "%%"),
        ("%%T", "%Título %U"),
        ("%1", "%1"),
        ("literal 日本語", "literal 日本語"),
        (" a b ", " a b "),
    ];
    let mut template = String::new();
    let mut expected = String::new();
    for _ in 0..1 + rng.below(24) {
        let (fragment, expansion) = fragments[rng.below(fragments.len())];
        template.push('|');
        template.push_str(fragment);
        expected.push('|');
        expected.push_str(expansion);
    }
    template.push('%');
    expected.push('%');
    (template, expected)
}

fn check_named_template(seed: u64, tree: &TabTree) {
    let mut rng = Rng::new(seed);
    let ids: &[u64] = [&[1][..], &[2, 1][..]][rng.below(2)];
    let custom_title = [None, Some(CUSTOM)][rng.below(2)];
    let bullet = if ids.len() == 1 { "" } else { "- " };
    let (template, row) = random_template(&mut rng, bullet, custom_title.unwrap_or(TITLE));
    let settings = format!("Random:{template}");
    let expected = if ids.len() == 1 {
        row
    } else {
        format!("{row}\n  {row}")
    };
    let result = catch_unwind(|| {
        let (name, parsed) = named_templates(&settings)
            .next()
            .expect("valid named template");
        assert_eq!(name, "Random");
        format_selection(tree, ids, parsed, "  ", "- ", |_| {
            Some(CopyValues {
                url: URL,
                title: TITLE,
                custom_title,
            })
        })
    });
    let actual =
        result.unwrap_or_else(|_| panic!("copy failed, seed {seed}, template {template:?}"));
    assert_eq!(actual, expected, "seed {seed}, template {template:?}");
}

#[test]
fn random_named_templates_preserve_literals_and_expand_known_tokens() {
    let mut tree = TabTree::new();
    tree.insert(1, 0, Placement::PanelEnd);
    tree.insert(2, 0, Placement::LastChildOf(1));
    for seed in 1..=SEEDS {
        check_named_template(seed, &tree);
    }
}
