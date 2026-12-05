//! Navigation token grammar, with canonical round trips and invalid inputs.

use std::panic::catch_unwind;

use super::{DEFAULT_NAV_LAYOUT, NavControl, NavItem, nav_items};
use crate::tabs::PanelId;

const SEEDS: u64 = 4096;
const FIXED: &[(&str, NavItem)] = &[
    ("panels", NavItem::Panels),
    ("hdn", NavItem::Picker),
    ("add_tp", NavItem::Control(NavControl::AddPanel)),
    ("settings", NavItem::Control(NavControl::Settings)),
    ("search", NavItem::Control(NavControl::Search)),
    ("remute_audio_tabs", NavItem::Control(NavControl::Remute)),
    ("collapse", NavItem::Control(NavControl::Collapse)),
    ("expand", NavItem::Control(NavControl::Expand)),
    ("bookmarks", NavItem::Control(NavControl::Bookmarks)),
    ("history", NavItem::Control(NavControl::History)),
    (
        "recently_closed",
        NavItem::Control(NavControl::RecentlyClosed),
    ),
    (
        "create_snapshot",
        NavItem::Control(NavControl::CreateSnapshot),
    ),
];
const WHITESPACE: &[&str] = &[" ", "\t", "\r\n", "\r", "\u{2003}", "\u{a0}"];
const INVALID: &[&str] = &[
    "unknown",
    "Panels",
    "設定",
    "panel-",
    "panel--1",
    "panel-+1",
    "panel-01",
    "panel-１",
    "panel-99999999999999999999999999999999999",
    "panel-1x",
    "sp",
    "sd",
    "\0",
    "settings,",
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

// No full-layout renderer exists in production. Canonicalize spacer and
// delimiter names by position, since the parser retains only that index.
fn token(item: NavItem) -> String {
    match item {
        NavItem::Panel(id) => format!("panel-{id}"),
        NavItem::Spacer(index) => format!("sp-{index}"),
        NavItem::Delimiter(index) => format!("sd-{index}"),
        item => FIXED
            .iter()
            .find(|(_, known)| *known == item)
            .unwrap()
            .0
            .into(),
    }
}

fn render(items: &[NavItem], separator: &str) -> String {
    items
        .iter()
        .copied()
        .map(token)
        .collect::<Vec<_>>()
        .join(separator)
}

fn valid_items(rng: &mut Rng) -> Vec<NavItem> {
    let mut items = vec![NavItem::Panels];
    items.extend(
        FIXED[1..]
            .iter()
            .filter_map(|(_, item)| (rng.below(2) == 0).then_some(*item)),
    );
    items.extend([
        NavItem::Panel(0),
        NavItem::Panel(PanelId::MAX),
        NavItem::Panel(rng.below(1000) + 1),
    ]);
    items.extend([
        NavItem::Spacer(0),
        NavItem::Spacer(0),
        NavItem::Delimiter(0),
    ]);
    for index in (1..items.len()).rev() {
        items.swap(index, rng.below(index + 1));
    }
    for (index, item) in items.iter_mut().enumerate() {
        match item {
            NavItem::Spacer(position) | NavItem::Delimiter(position) => *position = index,
            _ => (),
        }
    }
    items
}

fn parse(seed: u64, text: &str) -> Result<Vec<NavItem>, String> {
    catch_unwind(|| nav_items(text))
        .unwrap_or_else(|_| panic!("seed {seed}: parser panicked for {text:?}"))
}

#[test]
fn fuzz_navigation_tokens() {
    for seed in 1..=SEEDS {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let expected = valid_items(&mut rng);
        let space = WHITESPACE[rng.below(WHITESPACE.len())];
        let text = format!("{space}{}{space}", render(&expected, space));
        let parsed =
            parse(seed, &text).unwrap_or_else(|error| panic!("seed {seed}: {text:?}: {error}"));
        assert_eq!(parsed, expected, "seed {seed}: {text:?}");
        let canonical = render(&parsed, " ");
        assert_eq!(
            parse(seed, &canonical),
            Ok(parsed),
            "seed {seed}: {canonical:?}"
        );
        let invalid = INVALID[rng.below(INVALID.len())];
        let duplicate = token(expected[rng.below(expected.len())]);
        for bad in [
            format!("{text}{invalid}"),
            format!("{text}{duplicate}"),
            "settings sp-0".into(),
            space.into(),
        ] {
            assert!(parse(seed, &bad).is_err(), "seed {seed}: accepted {bad:?}");
        }
    }
    let items = nav_items(DEFAULT_NAV_LAYOUT).unwrap();
    assert_eq!(nav_items(&render(&items, " ")), Ok(items));
}
