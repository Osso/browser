//! Tab badge rules and appearance derived from the current tab state.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use gpui_kit::{Div, Hsla, Rgba, Styled, hsla, rgb};
use gpui_kit::{ParentElement, div};
use regex::{Captures, Regex};

use super::appearance::variables::parse_color;
use super::style::{self, scaled_px};
use super::{Browser, TabState, ViewLifecycle, is_internal_url};
use crate::engine::TabId;
use crate::prefs::Prefs;
#[cfg(feature = "panels")]
use crate::tabs::PanelId;

const URGENT_BADGE_BG: u32 = 0xd9534f;
const BADGE_BG: u32 = 0x0080ff;
const BADGE_FG: u32 = 0xffffff;
const VALUE_CAPTURE_PREFIX: &str = "native_sidebery_value_";
static CAPTURE_TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\[\s\S]|\[(?:\\[\s\S]|[^\]\\])*\]|\(\?P?<v>").expect("badge capture tokenizer")
});

#[derive(Default)]
pub(super) struct Adornments {
    pub unread: bool,
    title_idle: Option<Duration>,
}

impl Adornments {
    pub fn mark_read(&mut self) {
        self.unread = false;
        self.clear_title_idle();
    }

    pub fn clear_title_idle(&mut self) {
        self.title_idle = None;
    }
}

pub(super) struct BadgeRules(Vec<BadgeRule>);

#[derive(Default)]
struct BadgeRule {
    url: Option<Regex>,
    title: Option<Regex>,
    value: Option<String>,
    bg: Option<Rgba>,
    fg: Option<Rgba>,
    idle: Option<Duration>,
    pinned: bool,
    normal: bool,
    urgent: bool,
    notify: bool,
}

pub(super) struct Badge<'a> {
    value: Option<&'a str>,
    bg: Option<Rgba>,
    fg: Option<Rgba>,
    pub urgent: bool,
    notify: bool,
}

struct BadgeInput<'a> {
    title: &'a str,
    url: &'a str,
    active: bool,
    unloaded: bool,
    pinned: bool,
    title_idle: Option<Duration>,
}

impl BadgeRules {
    pub fn read(prefs: &Prefs) -> Self {
        if !prefs.bool("tabs.badge") {
            return Self(Vec::new());
        }
        Self(
            prefs
                .str("tabs.badge_rules")
                .lines()
                .filter_map(read_rule)
                .collect(),
        )
    }

    fn matching<'a>(&'a self, input: &BadgeInput<'a>) -> Option<Badge<'a>> {
        self.0.iter().find_map(|rule| rule.badge(input))
    }
}

fn read_rule(line: &str) -> Option<BadgeRule> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let result = line
        .split("; ")
        .try_fold(BadgeRule::default(), |mut rule, part| {
            rule.parse_option(part.trim().trim_end_matches(';'))?;
            Ok::<_, String>(rule)
        });
    result
        .map_err(|error| log::warn!("tab badge rule ignored: {error}"))
        .ok()
}

impl BadgeRule {
    fn parse_option(&mut self, option: &str) -> Result<(), String> {
        match option.split_once(':') {
            Some(("url", pattern)) => self.url = Some(compile_pattern(pattern)?),
            Some(("title", pattern)) => self.title = Some(compile_pattern(pattern)?),
            Some(("value", ".")) => self.value = Some(" ".into()),
            Some(("value", value)) => self.value = Some(value.into()),
            Some(("bg", color)) => self.bg = Some(parse_color(color)?),
            Some(("fg", color)) => self.fg = Some(parse_color(color)?),
            Some(("minIdleTime", millis)) => {
                let millis = millis
                    .parse()
                    .map_err(|_| format!("invalid idle time {millis:?}"))?;
                self.idle = (millis > 0).then(|| Duration::from_millis(millis));
            }
            _ => self.parse_flag(option)?,
        }
        Ok(())
    }

    fn parse_flag(&mut self, option: &str) -> Result<(), String> {
        match option {
            "urgent" => self.urgent = true,
            "notify" => self.notify = true,
            "pinned" => self.pinned = true,
            "normal" => self.normal = true,
            "" => (),
            _ => return Err(format!("unknown option {option:?}")),
        }
        Ok(())
    }

    fn badge<'a>(&'a self, input: &BadgeInput<'a>) -> Option<Badge<'a>> {
        if self.pinned != self.normal && self.pinned != input.pinned {
            return None;
        }
        if self
            .idle
            .is_some_and(|threshold| input.title_idle.is_none_or(|idle| idle < threshold))
        {
            return None;
        }
        let url_value = match_value(self.url.as_ref(), input.url)?;
        let title_value = match_value(self.title.as_ref(), input.title)?;
        let value = url_value.or(title_value).or(self.value.as_deref());
        let quiet = input.active || input.unloaded;
        if quiet && value.is_none() {
            return None;
        }
        Some(Badge {
            value,
            bg: self.bg,
            fg: self.fg,
            urgent: self.urgent && !quiet,
            notify: self.notify,
        })
    }
}

fn compile_pattern(pattern: &str) -> Result<Regex, String> {
    let mut value_index = 0;
    let adapted = CAPTURE_TOKENS.replace_all(pattern, |groups: &Captures| {
        let token = &groups[0];
        if token == "(?<v>" || token == "(?P<v>" {
            value_index += 1;
            return format!("(?<{VALUE_CAPTURE_PREFIX}{value_index}>");
        }
        token.to_owned()
    });
    Regex::new(&adapted).map_err(|error| format!("invalid pattern {pattern:?}: {error}"))
}

fn match_value<'a>(pattern: Option<&Regex>, text: &'a str) -> Option<Option<&'a str>> {
    let Some(pattern) = pattern else {
        return Some(None);
    };
    let matched = pattern.captures(text)?;
    let value = pattern
        .capture_names()
        .flatten()
        .filter(|name| name.starts_with(VALUE_CAPTURE_PREFIX))
        .find_map(|name| matched.name(name).filter(|value| !value.is_empty()));
    Some(value.map(|value| value.as_str()))
}

impl Browser {
    pub(super) fn mark_background_tab_opened(&mut self, id: TabId) {
        let unread = self.prefs.borrow().bool("tabs.unread_mark");
        self.update_tab(id, |tab| {
            tab.adornments.unread = unread;
            tab.accessed = Some(Instant::now());
        });
    }

    pub(super) fn record_badge_title_update(
        &mut self,
        id: TabId,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        let now = Instant::now();
        self.update_tab(id, |tab| {
            tab.adornments.title_idle = tab
                .accessed
                .and_then(|time| now.checked_duration_since(time));
        });
        self.notify_matching_badge(id, cx);
    }

    pub(super) fn notify_matching_badge(&mut self, id: TabId, cx: &mut gpui_kit::Context<Self>) {
        if self.tab_badge(id).is_some_and(|badge| badge.notify) {
            let title = self.tabs[&id].display_title().to_string();
            self.show_badge_notice(id, title, cx);
        }
    }

    pub(super) fn tab_badge(&self, id: TabId) -> Option<Badge<'_>> {
        let tab = self.tabs.get(&id)?;
        if is_internal_url(&tab.url) || tab.url.is_empty() {
            return None;
        }
        self.tab_badges.matching(&BadgeInput {
            title: &tab.title,
            url: &tab.url,
            active: self.active == id,
            unloaded: tab.view == ViewLifecycle::Unloaded,
            pinned: self.tree.is_pinned(id),
            title_idle: tab.adornments.title_idle,
        })
    }

    pub(super) fn branch_has_urgent_badge(&self, id: TabId) -> bool {
        self.any_urgent_badge(self.tree.branch(id).into_iter().skip(1))
    }

    #[cfg(feature = "panels")]
    pub(super) fn panel_has_urgent_badge(&self, panel: PanelId) -> bool {
        let local_pins = self.prefs.borrow().str("tabs.pinned_position") == "panel";
        self.any_urgent_badge(self.tree.iter_panel_tab_ids(panel, local_pins))
    }

    fn any_urgent_badge(&self, mut ids: impl Iterator<Item = TabId>) -> bool {
        ids.any(|id| self.tab_badge(id).is_some_and(|badge| badge.urgent))
    }

    pub(super) fn tab_color(&self, id: TabId, tab: Option<&TabState>) -> Option<Hsla> {
        let tab = tab?;
        let prefs = self.prefs.borrow();
        let custom = tab.color.or_else(|| self.inherited_tab_color(id, &prefs));
        if let Some(color) = custom {
            return Some(rgb(color).into());
        }
        self.branch_color(id, &prefs)
            .or_else(|| self.individual_color(tab, &prefs))
    }

    fn inherited_tab_color(&self, id: TabId, prefs: &Prefs) -> Option<u32> {
        if !prefs.bool("tabs.inherit_custom_color") {
            return None;
        }
        self.ancestors(id).find_map(|id| self.tabs.get(&id)?.color)
    }

    fn branch_color(&self, id: TabId, prefs: &Prefs) -> Option<Hsla> {
        if !prefs.bool("tabs.colorize_branches") {
            return None;
        }
        let root = self.ancestors(id).last().unwrap_or(id);
        if root == id && !self.tree.is_parent(id) {
            return None;
        }
        let url = &self.tabs.get(&root)?.url;
        if prefs.str("tabs.colorize_branches_source") == "domain" {
            domain_color(url)
        } else {
            Some(source_color(url))
        }
    }

    fn individual_color(&self, tab: &TabState, prefs: &Prefs) -> Option<Hsla> {
        if !prefs.bool("tabs.colorize") {
            return None;
        }
        if prefs.str("tabs.colorize_source") == "container" {
            return self.tab_container_color(Some(tab)).map(Into::into);
        }
        domain_color(&tab.url)
    }

    fn ancestors(&self, id: TabId) -> impl Iterator<Item = TabId> + '_ {
        std::iter::successors(self.tree.parent_tab(id), |id| self.tree.parent_tab(*id))
    }
}

fn domain_color(url: &str) -> Option<Hsla> {
    let url = url::Url::parse(url).ok()?;
    url.host_str().map(source_color)
}

fn source_color(text: &str) -> Hsla {
    let mut units = text.encode_utf16();
    let (mut even, mut odd) = (0u32, 0u32);
    while let (Some(first), Some(second)) = (units.next(), units.next()) {
        even = even.wrapping_add(u32::from(first));
        odd = odd.wrapping_add(u32::from(second));
    }
    let hue = (even.wrapping_add(odd) % 181) as f32 / 180.;
    let saturation = (60 + even % 6 * 5) as f32 / 100.;
    let lightness = (60 + odd % 3 * 10) as f32 / 100.;
    hsla(hue, saturation, lightness, 1.)
}

pub(super) fn color_layer(mut color: Hsla, dark: bool, active: bool, radius: f32) -> Div {
    color.a *= match (dark, active) {
        (true, false) => 0.20,
        (true, true) => 0.30,
        (false, false) => 0.36,
        (false, true) => 0.50,
    };
    div()
        .absolute()
        .inset_0()
        .rounded(scaled_px(radius))
        .bg(color)
}

pub(super) fn badge_mark(badge: Badge<'_>, pinned: bool) -> Div {
    let default_bg = if badge.urgent {
        rgb(URGENT_BADGE_BG)
    } else {
        rgb(BADGE_BG)
    };
    let dot = badge.value.is_none();
    let mark = div().absolute().right(scaled_px(3.));
    let mark = if pinned {
        mark.bottom(scaled_px(2.))
    } else {
        mark.top(scaled_px(2.))
    };
    let mark = mark
        .rounded_full()
        .bg(badge.bg.unwrap_or(default_bg))
        .text_color(badge.fg.unwrap_or(rgb(BADGE_FG)))
        .text_size(style::count_font())
        .line_height(scaled_px(12.));
    if dot {
        mark.size(scaled_px(8.))
    } else {
        mark.px(scaled_px(3.))
            .child(badge.value.unwrap_or_default().to_owned())
    }
}

pub(super) fn urgent_dot() -> Div {
    unread_mark(rgb(URGENT_BADGE_BG)).size(scaled_px(6.))
}

pub(super) fn unread_mark(color: Rgba) -> Div {
    div()
        .absolute()
        .top(scaled_px(style::UNREAD_OFFSET_Y))
        .left(scaled_px(style::UNREAD_OFFSET_X))
        .size(scaled_px(style::UNREAD_SIZE))
        .rounded_full()
        .bg(color)
}

#[cfg(test)]
mod rule_parser_fuzz;

#[cfg(test)]
mod tests {
    use super::{Adornments, BadgeInput, BadgeRules, domain_color, read_rule};
    use gpui_kit::{hsla, rgb};
    use std::time::Duration;

    #[test]
    fn reading_a_tab_clears_its_unread_mark_and_title_idle_time() {
        let mut adornments = Adornments {
            unread: true,
            title_idle: Some(Duration::from_secs(30)),
        };
        adornments.mark_read();
        assert!(!adornments.unread);
        assert_eq!(adornments.title_idle, None);
    }

    fn tab() -> BadgeInput<'static> {
        BadgeInput {
            title: "(42) Inbox",
            url: "https://mail.example/inbox",
            active: false,
            unloaded: false,
            pinned: true,
            title_idle: Some(Duration::from_secs(8)),
        }
    }

    #[test]
    fn badge_rules_read_foreground_colors_and_turn_off_with_the_badge_setting() {
        let rule = read_rule("value:x; fg:#00f").unwrap();
        assert_eq!(rule.badge(&tab()).unwrap().fg, Some(rgb(0x0000ff)));

        let directory = tempfile::tempdir().unwrap();
        let mut prefs = crate::prefs::Prefs::load(directory.path().join("prefs.toml")).unwrap();
        prefs
            .set(
                "tabs.badge_rules",
                crate::prefs::PrefValue::Str("value:x".into()),
            )
            .unwrap();
        assert!(BadgeRules::read(&prefs).matching(&tab()).is_some());
        prefs
            .set("tabs.badge", crate::prefs::PrefValue::Bool(false))
            .unwrap();
        assert!(BadgeRules::read(&prefs).matching(&tab()).is_none());
    }

    #[test]
    fn badge_captures_value_and_downgrades_urgent_when_selected() {
        let rule =
            read_rule(r"url:mail\.example; title:^\((?<v>\d+)\); pinned; urgent; notify; bg:#f00")
                .unwrap();
        let idle = rule.badge(&tab()).unwrap();
        const RED_RGB: u32 = 0xff0000;
        assert_eq!(idle.value, Some("42"));
        assert_eq!(idle.bg, Some(rgb(RED_RGB)));
        assert!(idle.urgent && idle.notify);
        let selected = rule
            .badge(&BadgeInput {
                active: true,
                ..tab()
            })
            .unwrap();
        assert_eq!(selected.value, Some("42"));
        assert!(!selected.urgent);
        assert!(
            rule.badge(&BadgeInput {
                pinned: false,
                ..tab()
            })
            .is_none()
        );
    }

    #[test]
    fn a_badge_captures_the_value_from_either_alternative() {
        let rule = read_rule(r"title:\((?<v>\d+)\)|\[(?<v>\d+)\]; urgent").unwrap();
        assert_eq!(rule.badge(&tab()).unwrap().value, Some("42"));
        let other = BadgeInput {
            title: "[19] Inbox",
            ..tab()
        };
        assert_eq!(rule.badge(&other).unwrap().value, Some("19"));
        assert!(
            rule.badge(&BadgeInput {
                title: "Inbox",
                ..tab()
            })
            .is_none()
        );
    }

    #[test]
    fn default_badge_only_marks_inactive_tabs_after_an_idle_title_change() {
        let rule = read_rule("minIdleTime:5000; urgent").unwrap();
        assert!(rule.badge(&tab()).unwrap().urgent);
        assert!(
            rule.badge(&BadgeInput {
                title_idle: None,
                ..tab()
            })
            .is_none()
        );
        assert!(
            rule.badge(&BadgeInput {
                title_idle: Some(Duration::from_secs(4)),
                ..tab()
            })
            .is_none()
        );
        assert!(
            rule.badge(&BadgeInput {
                unloaded: true,
                ..tab()
            })
            .is_none()
        );
    }

    #[test]
    fn badge_rule_options_accept_placeholders_bounds_and_trailing_separators() {
        // `value:.` shows an empty dot badge; stray separators are ignored.
        let dot = read_rule("value:.; urgent; ;").unwrap();
        assert_eq!(dot.badge(&tab()).unwrap().value, Some(" "));
        // Zero disables the idle requirement; the threshold itself qualifies.
        let no_idle = read_rule("minIdleTime:0; value:x").unwrap();
        let fresh = BadgeInput {
            title_idle: None,
            ..tab()
        };
        assert!(no_idle.badge(&fresh).is_some());
        let exact = read_rule("minIdleTime:8000; value:x").unwrap();
        assert!(exact.badge(&tab()).is_some());
        // Naming both pinned and normal matches either; normal alone excludes pins.
        let both = read_rule("pinned; normal; value:x").unwrap();
        assert!(both.badge(&tab()).is_some());
        assert!(
            read_rule("normal; value:x")
                .unwrap()
                .badge(&tab())
                .is_none()
        );
        // A URL capture wins over a title capture.
        let captures = read_rule(r"url:/(?<v>inbox); title:\((?<v>\d+)\)").unwrap();
        assert_eq!(captures.badge(&tab()).unwrap().value, Some("inbox"));
    }

    #[test]
    fn first_matching_badge_rule_takes_precedence_over_later_rules() {
        let specific = read_rule(r"title:^\((?<v>\d+)\); urgent").unwrap();
        let general = read_rule(r"url:mail\.example; value:Mail").unwrap();
        let rules = BadgeRules(vec![specific, general]);

        let badge = rules.matching(&tab()).unwrap();
        assert_eq!(badge.value, Some("42"));
        assert!(badge.urgent);

        let no_count = BadgeInput {
            title: "Inbox",
            ..tab()
        };
        let badge = rules.matching(&no_count).unwrap();
        assert_eq!(badge.value, Some("Mail"));
        assert!(!badge.urgent);
    }

    #[test]
    fn paths_of_one_domain_share_a_color() {
        assert_eq!(
            domain_color("https://news.example/first"),
            domain_color("https://news.example/second")
        );
        assert_ne!(
            domain_color("https://news.example/first"),
            domain_color("https://mail.example/first")
        );
        assert!(domain_color("about:config").is_none());
    }

    #[test]
    fn domain_color_matches_sideberys_color_from_string() {
        // Sidebery colorFromString("github.com", 60): character-pair sums give
        // hue 1008 % 181 = 103 (x2 degrees), saturation 60 + 1 * 5, lightness 60 + 2 * 10.
        assert_eq!(
            domain_color("https://github.com/owner/repo?tab=1"),
            Some(hsla(103. / 180., 0.65, 0.8, 1.))
        );
    }

    #[test]
    fn an_empty_capture_falls_back_to_the_fixed_value() {
        let rule = read_rule(r"title:^\((?<v>\d*)\); value:!").unwrap();
        let empty = BadgeInput {
            title: "() Inbox",
            ..tab()
        };
        assert_eq!(rule.badge(&empty).unwrap().value, Some("!"));
        assert_eq!(rule.badge(&tab()).unwrap().value, Some("42"));
    }
}
