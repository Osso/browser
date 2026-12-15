//! Wake a background target without mapping its surface or changing the active tab.
use super::{ENPASS_WORLD, EngineState, EngineTab, LoginBinding, TabId, ViewPasskeys, shared_view};
use crate::{
    enpass,
    shared_tab::{SharedCommand, caller_connected},
};
use futures::future::{Either, select};
use glib::object::ObjectExt as _;
use std::{
    cell::RefCell,
    os::unix::net::UnixStream,
    rc::{Rc, Weak},
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};
use wpe_webkit::{WebView, WebViewExt as _};

const AGENT_FILL_TIMEOUT: Duration = Duration::from_secs(65);
const CALLER_CHECK_INTERVAL: Duration = Duration::from_millis(40);
const AGENT_FILL_BODY: &str = concat!(
    "return ",
    include_str!("../../assets/enpass/fill.js"),
    "(origin, documentId, ...JSON.parse(login), false, requestId, preflight);",
);

type CliReply = SyncSender<Result<String, String>>;

pub(super) struct AgentFillOperation {
    id: String,
    task: glib::JoinHandle<()>,
}

impl AgentFillOperation {
    pub(super) fn abort(self) {
        self.task.abort();
    }
}

// Navigation or tab closure destroys the task; report failure even then.
struct AgentFillReply(Option<CliReply>);

impl AgentFillReply {
    fn finish(mut self, result: Result<String, String>) {
        if let Some(reply) = self.0.take() {
            let _ = reply.try_send(result);
        }
    }
}

impl Drop for AgentFillReply {
    fn drop(&mut self) {
        if let Some(reply) = self.0.take() {
            let _ = reply.try_send(Err("unavailable".into()));
        }
    }
}

struct AgentFill {
    tab: TabId,
    id: String,
    binding: LoginBinding,
    username: String,
    caller: UnixStream,
    view: glib::WeakRef<WebView>,
    state: Weak<RefCell<ViewPasskeys>>,
}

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
            let error = if matches!(command, SharedCommand::EnpassFill { .. }) {
                "unavailable"
            } else {
                "target no longer exists"
            };
            let _ = reply.send(Err(error.into()));
            return;
        };
        if matches!(
            command,
            SharedCommand::Count(_) | SharedCommand::WaitState(..)
        ) {
            return shared_view::poll_document(entry, command, reply);
        }
        if let SharedCommand::FailedRequests = command {
            let _ = reply.send(Ok(entry.failed_requests.snapshot_json()));
            return;
        }
        if let SharedCommand::EnpassFill {
            origin,
            username,
            caller,
        } = command
        {
            if let Some(caller) = caller {
                start_agent_fill(tab, entry, origin, username, caller, reply);
            } else {
                let _ = reply.try_send(Err("unavailable".into()));
            }
            return;
        }
        dispatch_when_ready(&entry.web_view, &entry.passkeys, command, reply);
    }
}

pub(super) fn dispatch_when_ready(
    view: &WebView,
    state: &super::ViewPasskeyState,
    command: SharedCommand,
    reply: CliReply,
) {
    // A receipt already names one document. Never wait for a replacement.
    #[cfg(feature = "panels")]
    if let SharedCommand::Upload(op @ crate::shared_tab::upload::Operation::Attach { .. }) = command
    {
        return dispatch_upload(view, &state.borrow(), op, reply);
    }
    let web_view = view.downgrade();
    let document = Rc::downgrade(state);
    glib::MainContext::default().spawn_local(async move {
        let deadline = Instant::now() + Duration::from_secs(3);
        while let (Some(view), Some(state)) = (web_view.upgrade(), document.upgrade()) {
            if !view.is_loading()
                && state.borrow().document_id.is_some()
                && let Some(url) = view.uri().and_then(|uri| url::Url::parse(&uri).ok())
                && matches!(url.scheme(), "http" | "https")
            {
                #[cfg(feature = "panels")]
                if let SharedCommand::Upload(op) = command {
                    return dispatch_upload(&view, &state.borrow(), op, reply);
                }
                shared_view::execute(&view, &url.origin().ascii_serialization(), command, reply);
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

#[cfg(feature = "panels")]
fn dispatch_upload(
    view: &WebView,
    state: &ViewPasskeys,
    mut op: crate::shared_tab::upload::Operation,
    reply: CliReply,
) {
    use crate::shared_tab::upload::Operation;
    let (Some(document), Some(origin)) = (&state.document_id, &state.committed_origin) else {
        let _ = reply.send(Err("document changed".into()));
        return;
    };
    // A history restore can revive the same JS world after a navigation.
    let nonce = match &mut op {
        Operation::Prepare { nonce, .. } | Operation::Attach { nonce, .. } => nonce,
    };
    nonce.push_str(document);
    shared_view::execute(view, origin, SharedCommand::Upload(op), reply);
}

fn start_agent_fill(
    tab: TabId,
    entry: &EngineTab,
    origin: String,
    username: String,
    caller: UnixStream,
    reply: CliReply,
) {
    let view = &entry.web_view;
    let state = &entry.passkeys;
    let mut current = state.borrow_mut();
    let binding = current
        .login_binding(view)
        .filter(|binding| binding.origin == origin);
    let Some(binding) = binding else {
        let _ = reply.try_send(Err("unavailable".into()));
        return;
    };
    if view.is_loading()
        || !caller_connected(&caller)
        || username.is_empty()
        || current.agent_fill.is_some()
        || current.logins.is_some()
        || current.pending.is_some()
    {
        let _ = reply.try_send(Err("unavailable".into()));
        return;
    }
    let id = glib::uuid_string_random().to_string();
    let fill = AgentFill {
        tab,
        id: id.clone(),
        binding,
        username,
        caller,
        view: view.downgrade(),
        state: Rc::downgrade(state),
    };
    let reply = AgentFillReply(Some(reply));
    let task = glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = match select(
            Box::pin(fill.run()),
            Box::pin(wait_for_cancellation(&fill.caller, AGENT_FILL_TIMEOUT)),
        )
        .await
        {
            Either::Left((result, _)) => result,
            Either::Right(_) => Err("unavailable".into()),
        };
        fill.clear_operation();
        reply.finish(result);
    });
    current.agent_fill = Some(AgentFillOperation { id, task });
}

async fn wait_for_cancellation(caller: &UnixStream, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while caller_connected(caller) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        glib::timeout_future(CALLER_CHECK_INTERVAL.min(remaining)).await;
    }
}

impl AgentFill {
    fn current_view(&self) -> Option<WebView> {
        if !caller_connected(&self.caller) {
            return None;
        }
        let state = self.state.upgrade()?;
        let view = self.view.upgrade()?;
        let current = state.borrow();
        let operation = current.agent_fill.as_ref()?;
        if operation.id != self.id
            || view.is_loading()
            || current.login_binding(&view).as_ref() != Some(&self.binding)
        {
            return None;
        }
        Some(view)
    }

    fn clear_operation(&self) {
        if let Some(state) = self.state.upgrade() {
            let mut state = state.borrow_mut();
            if state.agent_fill.as_ref().is_some_and(|op| op.id == self.id) {
                state.agent_fill.take();
            }
        }
    }

    async fn run(&self) -> Result<String, String> {
        if !self.evaluate("[null,null]", true).await {
            return Err("unavailable".into());
        }
        if self.current_view().is_none() {
            return Err("unavailable".into());
        }
        let credentials = match enpass::request_agent_fill(
            &self.binding.origin,
            &self.binding.document,
            self.tab,
            &self.username,
            &self.id,
        )
        .await
        {
            Ok(Some(enpass::PasswordReply::Password(credentials)))
                if credentials.matches_username(&self.username) =>
            {
                credentials
            }
            Ok(Some(enpass::PasswordReply::Denied)) => return Err("denied".into()),
            _ => return Err("unavailable".into()),
        };
        let login = credentials.into_json_argument();
        if self.evaluate(login.as_str(), false).await {
            Ok("filled".into())
        } else {
            Err("unavailable".into())
        }
    }

    async fn evaluate(&self, login: &str, preflight: bool) -> bool {
        let Some(view) = self.current_view() else {
            return false;
        };
        let args = glib::VariantDict::new(None);
        args.insert("origin", self.binding.origin.as_str());
        args.insert("documentId", self.binding.document.as_str());
        args.insert("requestId", self.id.as_str());
        args.insert("login", login);
        args.insert("preflight", i32::from(preflight));
        let result = view
            .call_async_javascript_function_future(
                AGENT_FILL_BODY,
                Some(&args.end()),
                Some(ENPASS_WORLD),
                None,
            )
            .await;
        result.is_ok_and(|value| value.to_boolean()) && self.current_view().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Shutdown;

    #[test]
    fn agent_fill_monitor_waits_for_full_close_and_cancels_before_timeout() {
        let (peer, caller) = UnixStream::pair().unwrap();
        peer.shutdown(Shutdown::Write).unwrap();
        glib::MainContext::new().block_on(async {
            let monitor = Box::pin(wait_for_cancellation(&caller, Duration::from_secs(2)));
            let close = Box::pin(async move {
                glib::timeout_future(CALLER_CHECK_INTERVAL * 2).await;
                drop(peer);
                Instant::now()
            });
            let (closed, monitor) = match select(monitor, close).await {
                Either::Left(_) => panic!("request half-close cancelled the operation"),
                Either::Right(result) => result,
            };
            monitor.await;
            assert!(closed.elapsed() < Duration::from_secs(1));
        });
    }
}
