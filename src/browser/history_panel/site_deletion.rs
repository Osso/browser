use std::time::Duration;

use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::{HistoryPanel, panel_row, style};
use crate::history::Visit;

const DELETE_BATCH_SIZE: usize = 4096;
const SHOW_CANCEL_FOR: Duration = Duration::from_millis(300);
const BETWEEN_BATCHES: Duration = Duration::from_millis(16);

impl HistoryPanel {
    pub(super) fn start_site_deletion(&mut self, visits: &[Visit], cx: &mut Context<Self>) {
        if self.site_deletion.is_some() {
            return;
        }
        let Some(mut plan) = self.history.borrow().plan_site_deletion(visits) else {
            return;
        };
        self.clear_error = None;
        self.site_deletion = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(SHOW_CANCEL_FOR).await;
            while let Ok(false) = panel.update(cx, |this, _| {
                plan.scan_batch(&this.history.borrow(), DELETE_BATCH_SIZE)
            }) {
                cx.background_executor().timer(BETWEEN_BATCHES).await;
            }
            let _ = panel.update(cx, |this, cx| {
                let result = plan.commit(&mut this.history.borrow_mut());
                this.site_deletion.take();
                this.finish_deletion(result, cx);
            });
        }));
        cx.notify();
    }

    pub(super) fn render_site_deletion(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .flex_none()
            .justify_between()
            .px_2()
            .text_color(style::frame_fg())
            .child("Deleting sites…")
            .child(
                panel_row("cancel-site-deletion", "Cancel site deletion")
                    .w_auto()
                    .child("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.site_deletion.take();
                        cx.notify();
                    })),
            )
    }
}
