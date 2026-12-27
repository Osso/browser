//! Moves the pointer of browser-cli to a target, like a hand or in one step.

use std::{cell::Cell, rc::Rc, time::Instant};

use glib::object::ObjectExt as _;
use pointer_path::{Point, Rect, Step, correction, movement};
use wpe_platform::ViewExt as _;
use wpe_webkit::{WebView, WebViewExt as _};

use super::{
    ROUND_TRIP, TAB_CLOSED, find_target, move_pointer, wait_until_handled, while_page_stays,
};
use crate::{engine::script_dialog::Dialogs, shared_tab::PointerStyle};

/// How often the pointer moves to a target that moves away or gets covered.
const MOVEMENTS: usize = 3;

/// Plans the way from a point to a target in the view, with a seed.
type Path = fn(Point, Rect, Rect, u64) -> Vec<Step>;

/// Where browser-cli left the pointer in a tab.
pub(in crate::engine) type PointerPlace = Rc<Cell<Option<Point>>>;

/// Moves the pointer to `target` when it is ready. `operation` is `click` or `hover`. The
/// target can receive the pointer at the returned point.
pub(in crate::engine) async fn aim(
    view: WebView,
    allowed: &str,
    (operation, target, style): (&'static str, &str, PointerStyle),
    place: &PointerPlace,
    dialogs: Option<&Dialogs>,
) -> Result<Point, String> {
    let hand = Hand {
        view: view.downgrade(),
        allowed,
        operation,
        target,
        place,
    };
    drop(view);
    match style {
        PointerStyle::Direct => hand.jump().await,
        PointerStyle::Hand => while_page_stays(&hand.view, dialogs, hand.reach()).await?,
    }
}

pub(super) fn random_seed() -> u64 {
    u64::from(glib::random_int()) << 32 | u64::from(glib::random_int())
}

/// It does not keep a closed tab alive.
struct Hand<'a> {
    view: glib::WeakRef<WebView>,
    allowed: &'a str,
    operation: &'static str,
    target: &'a str,
    place: &'a PointerPlace,
}

impl Hand<'_> {
    async fn jump(&self) -> Result<Point, String> {
        let center = center(self.find(None).await?);
        self.move_to(center)?;
        Ok(center)
    }

    /// Moves to a point near the center, and checks the target there. The next movements go to
    /// the exact center, because the corners of a target can belong to another element.
    async fn reach(&self) -> Result<Point, String> {
        let mut rect = self.find(None).await?;
        let mut point = self.walk(rect, movement).await?;
        let mut failure = String::new();
        for corrections_left in (0..MOVEMENTS).rev() {
            self.settle().await?;
            match self.find(Some(fractions(point, rect))).await {
                Ok(now) if is_same(now, rect) => return Ok(point),
                Ok(now) => {
                    failure = format!("{} timed out: not stable", self.operation);
                    rect = now;
                }
                Err(error) if error.contains(" timed out: ") => failure = error,
                Err(error) => return Err(error),
            }
            if corrections_left > 0 {
                let Point { x, y } = center(rect);
                let (width, height) = (0.0, 0.0);
                let goal = Rect {
                    x,
                    y,
                    width,
                    height,
                };
                point = self.walk(goal, correction).await?;
            }
        }
        Err(failure)
    }

    /// The page can move the target when it handles the last move, so it must do that before the
    /// check of the target.
    async fn settle(&self) -> Result<(), String> {
        let view = self.view.upgrade().ok_or(TAB_CLOSED)?;
        wait_until_handled(&view, ROUND_TRIP, None).await;
        Ok(())
    }

    async fn find(&self, place: Option<[f64; 2]>) -> Result<Rect, String> {
        let view = self.view.upgrade().ok_or(TAB_CLOSED)?;
        find_target(&view, self.allowed, self.operation, self.target, place).await
    }

    async fn walk(&self, goal: Rect, path: Path) -> Result<Point, String> {
        let steps = self.plan(goal, path)?;
        let start = Instant::now();
        let mut steps = steps.iter().peekable();
        let mut last = None;
        while let Some(Step { at, point }) = steps.next() {
            if let Some(wait) = at.checked_sub(start.elapsed()) {
                glib::timeout_future(wait).await;
            }
            // A busy program sends fewer moves, not a longer movement.
            if steps.peek().is_some_and(|next| next.at <= start.elapsed()) {
                continue;
            }
            self.move_to(*point)?;
            last = Some(*point);
        }
        last.ok_or_else(|| "the pointer has no way to the target".to_owned())
    }

    fn plan(&self, goal: Rect, path: Path) -> Result<Vec<Step>, String> {
        let view = self.view.upgrade().ok_or(TAB_CLOSED)?;
        let surface = view.wpe_view().ok_or("WPE page view is unavailable")?;
        let area = Rect {
            x: 0.0,
            y: 0.0,
            width: surface.width().into(),
            height: surface.height().into(),
        };
        let from = self.place.get().filter(|place| is_inside(*place, area));
        let from = from.unwrap_or_else(|| pointer_path::start_point(area, random_seed()));
        Ok(path(from, goal, area, random_seed()))
    }

    fn move_to(&self, point: Point) -> Result<(), String> {
        move_pointer(&self.view.upgrade().ok_or(TAB_CLOSED)?, point)?;
        self.place.set(Some(point));
        Ok(())
    }
}

fn center(rect: Rect) -> Point {
    Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    }
}

fn fractions(point: Point, rect: Rect) -> [f64; 2] {
    [
        (point.x - rect.x) / rect.width,
        (point.y - rect.y) / rect.height,
    ]
}

fn is_inside(point: Point, area: Rect) -> bool {
    let [x, y] = fractions(point, area);
    (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y)
}

/// The page scales its values, so equal places can differ a little.
fn is_same(first: Rect, second: Rect) -> bool {
    let differences = [
        first.x - second.x,
        first.y - second.y,
        first.width - second.width,
        first.height - second.height,
    ];
    differences.iter().all(|difference| difference.abs() < 0.5)
}
