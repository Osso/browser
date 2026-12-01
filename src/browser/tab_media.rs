//! Sidebar state for a tab media action in flight.

use std::sync::Arc;

use futures::channel::oneshot;
use gpui_kit::Context;

use crate::browser::{Browser, ViewLifecycle};
use crate::engine::{Command, TabId};

#[derive(Default)]
pub(in crate::browser) struct MediaControls {
    pub paused: bool,
    request: Option<Arc<()>>,
}

impl Browser {
    pub(in crate::browser) fn toggle_tab_playback(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        if tab.view == ViewLifecycle::Unloaded || tab.adornments.media.request.is_some() {
            return;
        }
        let media = &mut tab.adornments.media;
        let request = Arc::new(());
        media.request = Some(request.clone());
        let (reply, result) = oneshot::channel();
        self.engine.send(Command::SetMediaPaused {
            tab: id,
            paused: !media.paused,
            reply,
        });
        cx.spawn(async move |browser, cx| {
            let result = result
                .await
                .unwrap_or_else(|error| Err(format!("Media request interrupted: {error}")));
            let _ = browser.update(cx, |browser, cx| {
                browser.finish_tab_playback(id, request, result, cx)
            });
        })
        .detach();
    }

    fn finish_tab_playback(
        &mut self,
        id: TabId,
        request: Arc<()>,
        result: Result<bool, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        let media = &mut tab.adornments.media;
        if !media
            .request
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, &request))
        {
            return;
        }
        media.request = None;
        match result {
            Ok(paused) => media.paused = paused,
            Err(error) => log::warn!("tab {id}: {error}"),
        }
        cx.notify();
    }
}
