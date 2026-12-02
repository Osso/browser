//! Wake a background target without mapping its surface or changing the active tab.
use super::{EngineState, TabId, shared_view};
use crate::shared_tab::SharedCommand;
use glib::object::ObjectExt as _;
use std::{
    rc::Rc,
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};
use wpe_webkit::WebViewExt as _;

impl EngineState {
    pub(super) fn dispatch_cli_page(
        &self,
        tab: TabId,
        command: SharedCommand,
        reply: SyncSender<Result<String, String>>,
    ) {
        let Some(entry) = self
            .tabs
            .get(&tab)
            .filter(|t| t.window.is_some_and(|w| self.sessions.private(w).is_none()))
        else {
            let _ = reply.send(Err("target no longer exists".into()));
            return;
        };
        let web_view = entry.web_view.downgrade();
        let document = Rc::downgrade(&entry.passkeys);
        glib::MainContext::default().spawn_local(async move {
            let deadline = Instant::now() + Duration::from_secs(3);
            while let (Some(view), Some(state)) = (web_view.upgrade(), document.upgrade()) {
                if !view.is_loading()
                    && state.borrow().document_id.is_some()
                    && let Some(url) = view.uri().and_then(|uri| url::Url::parse(&uri).ok())
                    && matches!(url.scheme(), "http" | "https")
                {
                    shared_view::execute(
                        &view,
                        &url.origin().ascii_serialization(),
                        command,
                        reply,
                    );
                    return;
                }
                if Instant::now() >= deadline {
                    break;
                }
                glib::timeout_future(Duration::from_millis(40)).await;
            }
            let _ = reply.send(Err("target document is not ready".into()));
        });
    }
}
