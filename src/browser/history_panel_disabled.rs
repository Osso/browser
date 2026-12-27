//! Stand-in for the history panel module in builds without the `history`
//! feature. The panel entity, its event subscription, and every call into
//! it are cfg'd out with the feature; only `render_time` remains, for the
//! Recently Closed panel in `panels` builds.

#[cfg(feature = "panels")]
use gpui_kit::*;

#[cfg(feature = "panels")]
use crate::prefs::Prefs;

#[cfg(feature = "panels")]
pub(super) fn render_time(timestamp: i64, prefs: &Prefs) -> Div {
    use chrono::{Local, TimeZone as _};

    let offset_seconds = Local
        .timestamp_millis_opt(timestamp)
        .single()
        .map_or(0, |time| time.offset().local_minus_utc());
    let seconds = timestamp.div_euclid(1000) + i64::from(offset_seconds);
    let seconds_in_day = seconds.rem_euclid(86_400);
    let root = super::style::sidebar_root_font(prefs.str("sidebar.font_size"));
    gpui_kit::div()
        .flex_none()
        .text_color(super::style::address_detail_fg())
        .text_size(super::style::sidebar_text_size(root, 11.))
        .text_align(gpui_kit::TextAlign::Right)
        .child(format!(
            "{:02}:{:02}",
            seconds_in_day / 3600,
            seconds_in_day / 60 % 60
        ))
}
