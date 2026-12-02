//! Wake a background target without mapping its surface or changing the active tab.
use super::{
    ENPASS_WORLD, EngineState, LoginBinding, TabId, ViewPasskeyState, ViewPasskeys, shared_view,
};
use crate::{enpass, shared_tab::SharedCommand};
use futures::future::{Either, select};
use glib::object::ObjectExt as _;
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};
use wpe_webkit::{WebView, WebViewExt as _};

const AGENT_FILL_TIMEOUT: Duration = Duration::from_secs(65);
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
        if let SharedCommand::EnpassFill { origin, username } = command {
            start_agent_fill(
                tab,
                &entry.web_view,
                &entry.passkeys,
                origin,
                username,
                reply,
            );
            return;
        }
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

fn start_agent_fill(
    tab: TabId,
    view: &WebView,
    state: &ViewPasskeyState,
    origin: String,
    username: String,
    reply: CliReply,
) {
    let mut current = state.borrow_mut();
    let binding = current
        .login_binding(view)
        .filter(|binding| binding.origin == origin);
    let Some(binding) = binding else {
        let _ = reply.try_send(Err("unavailable".into()));
        return;
    };
    if view.is_loading()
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
        view: view.downgrade(),
        state: Rc::downgrade(state),
    };
    let reply = AgentFillReply(Some(reply));
    let task = glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = match select(
            Box::pin(fill.run()),
            Box::pin(glib::timeout_future(AGENT_FILL_TIMEOUT)),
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

impl AgentFill {
    fn current_view(&self) -> Option<WebView> {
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
