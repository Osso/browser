//! Grows the row of an opened tab in and shrinks the row of a closed tab out.
//!
//! Closed rows are drawn above the row that followed them, inside its list
//! item, so that list indexes always match the rows of the tab tree.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::*;

/// A row that shrinks after its tab closed.
struct ClosedRow {
    id: TabId,
    tab: TabState,
    level: usize,
    /// The row it is drawn above, or `None` below the last row.
    above: Option<TabId>,
    started: Instant,
}

/// The rows of the active panel as last drawn, and those still in motion.
#[derive(Default)]
pub(in crate::browser) struct RowMotion {
    panel: Option<PanelId>,
    rows: Vec<Row>,
    newest: TabId,
    /// Tabs closed since the rows were last drawn.
    closed_tabs: HashMap<TabId, TabState>,
    opened: Vec<(TabId, Instant)>,
    closed: Vec<ClosedRow>,
    now: Option<Instant>,
    duration: Duration,
}

impl RowMotion {
    /// Keeps what a closed tab's row shows while it shrinks.
    pub(in crate::browser) fn tab_closed(&mut self, id: TabId, tab: &TabState) {
        let shown = TabState {
            title: tab.display_title().clone(),
            favicon: tab.favicon.clone(),
            ..TabState::default()
        };
        self.closed_tabs.insert(id, shown);
    }

    fn advance(
        &mut self,
        panel: PanelId,
        rows: Vec<Row>,
        newest: TabId,
        duration: Duration,
        now: Instant,
    ) {
        let mut closed_tabs = std::mem::take(&mut self.closed_tabs);
        if self.panel == Some(panel) {
            self.start_opened(&rows, now);
            self.keep_closed_in_place(&rows);
            self.start_closed(&rows, &mut closed_tabs, now);
        } else {
            self.opened.clear();
            self.closed.clear();
        }
        self.opened
            .retain(|(_, started)| now.duration_since(*started) < duration);
        self.closed
            .retain(|row| now.duration_since(row.started) < duration);
        self.panel = Some(panel);
        self.rows = rows;
        self.newest = self.newest.max(newest);
        self.now = Some(now);
        self.duration = duration;
    }

    fn start_opened(&mut self, rows: &[Row], now: Instant) {
        let newest = self.newest;
        let is_drawn = |id| self.rows.iter().any(|row| row.id == id);
        let opened = rows
            .iter()
            .filter(|row| row.id > newest && !is_drawn(row.id));
        self.opened.extend(opened.map(|row| (row.id, now)));
    }

    /// Moves closed rows above the next row when the row below them left.
    fn keep_closed_in_place(&mut self, rows: &[Row]) {
        for closed in &mut self.closed {
            let index = closed
                .above
                .and_then(|id| self.rows.iter().position(|row| row.id == id));
            if let Some(index) = index {
                closed.above = next_kept(&self.rows[index..], rows);
            }
        }
    }

    fn start_closed(
        &mut self,
        rows: &[Row],
        closed_tabs: &mut HashMap<TabId, TabState>,
        now: Instant,
    ) {
        for (index, row) in self.rows.iter().enumerate() {
            if let Some(tab) = closed_tabs.remove(&row.id) {
                self.closed.push(ClosedRow {
                    id: row.id,
                    tab,
                    level: row.level,
                    above: next_kept(&self.rows[index..], rows),
                    started: now,
                });
            }
        }
    }

    fn is_moving(&self) -> bool {
        !self.opened.is_empty() || !self.closed.is_empty()
    }

    /// How far a motion is, from 0 to 1.
    fn progress(&self, started: Instant) -> f32 {
        let Some(now) = self.now else {
            return 1.;
        };
        let elapsed = now.duration_since(started).as_secs_f32();
        ease_in_out((elapsed / self.duration.as_secs_f32()).min(1.))
    }

    /// The part of its height an opened row has, while it grows.
    fn opened_part(&self, id: TabId) -> Option<f32> {
        let (_, started) = self.opened.iter().find(|(opened, _)| *opened == id)?;
        Some(self.progress(*started))
    }

    fn closed_above(&self, above: Option<TabId>) -> impl Iterator<Item = (&ClosedRow, f32)> {
        self.closed
            .iter()
            .filter(move |row| row.above == above)
            .map(|row| (row, 1. - self.progress(row.started)))
    }

    /// The height of the rows in motion minus their height at rest, in rows.
    pub(super) fn extra_rows(&self) -> f32 {
        let missing: f32 = self
            .opened
            .iter()
            .map(|(_, started)| 1. - self.progress(*started))
            .sum();
        let closed: f32 = self
            .closed
            .iter()
            .map(|row| 1. - self.progress(row.started))
            .sum();
        closed - missing
    }
}

/// The first of the earlier rows that is still shown.
fn next_kept(earlier: &[Row], rows: &[Row]) -> Option<TabId> {
    let is_shown = |id| rows.iter().any(|row| row.id == id);
    earlier.iter().map(|row| row.id).find(|&id| is_shown(id))
}

impl Browser {
    /// Follows the tab rows into this frame and asks for the next one while a
    /// row still moves.
    pub(in crate::browser) fn advance_row_motion(&mut self, window: &Window) {
        let animation = self
            .sidebar_appearance
            .animation
            .filter(|_| !self.sidebar_is_previewing_or_filtering());
        let Some(duration) = animation else {
            self.row_motion = RowMotion::default();
            return;
        };
        let panel = self.active_panel;
        let rows = self.tree.rows(panel);
        let newest = self.tabs.keys().copied().max().unwrap_or(0);
        self.row_motion
            .advance(panel, rows, newest, duration, Instant::now());
        if self.row_motion.is_moving() {
            window.request_animation_frame();
        }
    }

    /// The closed rows that shrink above a row, or below the last one.
    pub(super) fn render_closed_rows(&self, above: Option<TabId>) -> Vec<Div> {
        self.row_motion
            .closed_above(above)
            .map(|(row, part)| self.render_shrinking_row(row, part))
            .collect()
    }

    fn render_shrinking_row(&self, row: &ClosedRow, part: f32) -> Div {
        let appearance = &self.sidebar_appearance;
        let offset = style::TAB_PADDING + style::FAV_MARGIN;
        let favicon = div()
            .absolute()
            .top(scaled_px(offset + appearance.height_delta / 2.))
            .left(scaled_px(offset))
            .child(favicon_box(
                appearance,
                Some(&row.tab),
                false,
                false,
                style::FAVICON,
            ));
        let body = div()
            .relative()
            .w_full()
            .pb(scaled_px(appearance.row_gap()))
            .child(favicon)
            .child(self.render_tab_title(row.id, Some(&row.tab), false));
        self.moving_row(part, body)
            .pl(scaled_px(row.level as f32 * style::INDENT))
    }

    /// Clips and fades an opened row while it grows.
    pub(super) fn grow_opened_row(&self, id: TabId, row: Div) -> Div {
        match self.row_motion.opened_part(id) {
            Some(part) => self.moving_row(part, row),
            None => row,
        }
    }

    /// Shows the upper part of a row. The negative margin keeps the row's own
    /// height, which GPUI rounds, so the rows below do not jump at full height.
    fn moving_row(&self, part: f32, row: Div) -> Div {
        let hidden = self.sidebar_appearance.row_pitch() * (1. - part);
        div()
            .w_full()
            .flex_none()
            .overflow_hidden()
            .opacity(part)
            .child(row.mb(scaled_px(-hidden)))
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{PanelId, Row, RowMotion, TabId, TabState};

    const DURATION: Duration = Duration::from_millis(100);

    fn rows(ids: &[TabId]) -> Vec<Row> {
        let row = |&id| Row {
            panel: 0,
            id,
            level: 0,
            is_parent: false,
            folded: false,
            branch_len: 0,
        };
        ids.iter().map(row).collect()
    }

    struct Fixture {
        motion: RowMotion,
        start: Instant,
    }

    impl Fixture {
        fn new(ids: &[TabId]) -> Self {
            let mut fixture = Self {
                motion: RowMotion::default(),
                start: Instant::now(),
            };
            fixture.draw(0, ids, 0);
            fixture
        }

        fn draw(&mut self, panel: PanelId, ids: &[TabId], millis: u64) {
            let newest = ids.iter().copied().max().unwrap_or(0);
            let now = self.start + Duration::from_millis(millis);
            self.motion.advance(panel, rows(ids), newest, DURATION, now);
        }

        fn close(&mut self, id: TabId) {
            self.motion.tab_closed(id, &TabState::default());
        }

        fn closed_above(&self) -> Vec<Option<TabId>> {
            self.motion.closed.iter().map(|row| row.above).collect()
        }
    }

    #[test]
    fn an_opened_row_grows_to_its_full_height() {
        let mut fixture = Fixture::new(&[1, 2]);
        assert!(!fixture.motion.is_moving());
        fixture.draw(0, &[1, 3, 2], 10);
        assert_eq!(fixture.motion.opened_part(3), Some(0.));
        assert_eq!(fixture.motion.extra_rows(), -1.);
        fixture.draw(0, &[1, 3, 2], 60);
        assert_eq!(fixture.motion.opened_part(3), Some(0.5));
        fixture.draw(0, &[1, 3, 2], 110);
        assert!(!fixture.motion.is_moving());
        assert_eq!(fixture.motion.extra_rows(), 0.);
    }

    #[test]
    fn a_closed_row_shrinks_above_the_row_that_followed_it() {
        let mut fixture = Fixture::new(&[1, 2, 3]);
        fixture.close(2);
        fixture.draw(0, &[1, 3], 10);
        assert_eq!(fixture.closed_above(), [Some(3)]);
        assert_eq!(fixture.motion.extra_rows(), 1.);
        fixture.close(3);
        fixture.draw(0, &[1], 60);
        assert_eq!(fixture.closed_above(), [None, None]);
        assert_eq!(fixture.motion.extra_rows(), 1.5);
        fixture.draw(0, &[1], 170);
        assert!(!fixture.motion.is_moving());
    }

    #[test]
    fn folding_and_panel_changes_do_not_move_rows() {
        let mut fixture = Fixture::new(&[1, 2, 3]);
        fixture.draw(0, &[1, 3], 10);
        fixture.draw(0, &[1, 2, 3], 20);
        assert!(!fixture.motion.is_moving());
        fixture.close(2);
        fixture.draw(1, &[4, 5], 30);
        assert!(!fixture.motion.is_moving());
    }
}
