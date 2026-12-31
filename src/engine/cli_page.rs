//! Wake a background target without mapping its surface or changing the active tab.
use super::{
    ENPASS_WORLD, EngineState, EngineTab, Event, LoginBinding, TabId, ViewPasskeyState,
    ViewPasskeys,
    downloads::Downloads,
    failed_requests::FailedRequests,
    send_event,
    shared_view::{self, page_input},
};
use crate::{
    enpass,
    shared_tab::{CliCaller, PointerStyle, SharedCommand},
};
use futures::future::{Either, select};
use glib::object::ObjectExt as _;
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::{atomic::Ordering, mpsc::SyncSender},
    time::{Duration, Instant},
};
use wpe_webkit::{WebView, WebViewExt as _};

const AGENT_FILL_TIMEOUT: Duration = Duration::from_secs(65);
const CALLER_CHECK_INTERVAL: Duration = Duration::from_millis(40);
const AGENT_FILL_BODY: &str = "return globalThis.__enpassFill(origin, documentId, ...JSON.parse(login), false, requestId, preflight, secondStep);";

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
            let _ = reply.try_send(Err(unavailable(PAGE_CHANGED)));
        }
    }
}

/// `browser-cli` has a text for each reason.
fn unavailable(reason: &str) -> String {
    format!("unavailable: {reason}")
}

const PAGE_CHANGED: &str = "page_changed";

/// How long a page command waits for a document.
const DOCUMENT_WAIT: Duration = Duration::from_secs(3);
/// Actions that then retry their target for three seconds wait less for a page to finish
/// loading. Otherwise they could act after the caller got a timeout.
const RETRIED_LOAD_WAIT: Duration = Duration::from_secs(1);

struct AgentFill {
    tab: TabId,
    id: String,
    binding: LoginBinding,
    account: enpass::AgentAccount,
    second_step: bool,
    caller: CliCaller,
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
        if let SharedCommand::Dialog(action) = command {
            let result = entry
                .dialogs
                .as_ref()
                .ok_or_else(|| "unavailable".to_string())
                .and_then(|dialogs| dialogs.agent_dialog(action));
            let _ = reply.send(result);
            return;
        }
        // These records are in this process, so that a dialog does not hold them.
        if let SharedCommand::FailedRequests = command {
            let _ = reply.send(Ok(entry.failed_requests.snapshot_json()));
            return;
        }
        if let SharedCommand::Downloads = command {
            let downloads = entry.downloads.as_ref().filter(|list| list.is_listed());
            let _ = reply.send(
                downloads
                    .map(Downloads::to_json)
                    .ok_or("unavailable".into()),
            );
            return;
        }
        if entry
            .dialogs
            .as_ref()
            .is_some_and(|dialogs| dialogs.agent_pending())
        {
            let _ = reply.send(Err("JavaScript dialog pending".into()));
            return;
        }
        if matches!(
            command,
            SharedCommand::Count(_) | SharedCommand::WaitState(..)
        ) {
            return match entry.failed_requests.page_error() {
                Some(error) => drop(reply.send(Err(error))),
                None => shared_view::poll_document(entry, command, reply),
            };
        }
        if let SharedCommand::EnpassFill {
            account,
            second_step,
            caller,
        } = command
        {
            if let Some(caller) = caller {
                start_agent_fill(
                    tab,
                    &entry.web_view,
                    &entry.passkeys,
                    (account, second_step),
                    caller,
                    reply,
                );
            } else {
                let _ = reply.try_send(Err("unavailable".into()));
            }
            return;
        }
        match command {
            SharedCommand::Click(target, style) => {
                self.click_when_ready(tab, entry, (target, style), reply)
            }
            SharedCommand::Hover(target, style) => hover_when_ready(entry, target, style, reply),
            SharedCommand::Press(key) => press_when_ready(entry, key, reply),
            command => dispatch_when_ready(entry.document(), command, reply),
        }
    }

    /// Replies through the events, so that the window knows every tab the click opened.
    fn click_when_ready(
        &self,
        tab: TabId,
        entry: &EngineTab,
        (target, style): (String, PointerStyle),
        reply: CliReply,
    ) {
        let ready = ready_document(entry.document(), RETRIED_LOAD_WAIT);
        let dialogs = entry.dialogs.clone();
        let place = entry.cli_pointer.clone();
        let events = self.events.clone();
        let tab_ids = self.tab_ids.clone();
        glib::MainContext::default().spawn_local(async move {
            let clicked = async {
                let (view, origin) = ready.await?;
                let page = view.downgrade();
                let order = ("click", target.as_str(), style);
                let dialogs = dialogs.as_deref();
                let point = page_input::aim(view, &origin, order, &place, dialogs).await?;
                let first_opened = tab_ids.load(Ordering::Relaxed);
                page_input::click(&page, point, style, dialogs).await?;
                Ok::<_, String>(first_opened)
            };
            match clicked.await {
                Ok(first_opened) => send_event(
                    &events,
                    Event::CliClicked {
                        tab,
                        first_opened,
                        reply,
                    },
                ),
                Err(error) => drop(reply.send(Err(error))),
            }
        });
    }
}

fn hover_when_ready(entry: &EngineTab, target: String, style: PointerStyle, reply: CliReply) {
    let ready = ready_document(entry.document(), RETRIED_LOAD_WAIT);
    let dialogs = entry.dialogs.clone();
    let place = entry.cli_pointer.clone();
    glib::MainContext::default().spawn_local(async move {
        let hovered = async {
            let (view, origin) = ready.await?;
            let order = ("hover", target.as_str(), style);
            page_input::aim(view, &origin, order, &place, dialogs.as_deref()).await
        };
        let _ = reply.send(hovered.await.map(|_| "ok".into()));
    });
}

fn press_when_ready(entry: &EngineTab, key: String, reply: CliReply) {
    let ready = ready_document(entry.document(), DOCUMENT_WAIT);
    let dialogs = entry.dialogs.clone();
    glib::MainContext::default().spawn_local(async move {
        let pressed = async {
            let (view, _) = ready.await?;
            page_input::press(&view, &key, dialogs.as_deref()).await
        };
        let _ = reply.send(pressed.await.map(|()| "✓ Pressed".into()));
    });
}

/// Where the page commands of a tab find its document.
#[derive(Clone, Copy)]
pub(super) struct TabDocument<'a> {
    pub(super) view: &'a WebView,
    pub(super) state: &'a super::ViewPasskeyState,
    pub(super) failures: &'a FailedRequests,
    pub(super) dialogs: Option<&'a Rc<super::script_dialog::Dialogs>>,
}

impl super::EngineTab {
    fn document(&self) -> TabDocument<'_> {
        TabDocument {
            view: &self.web_view,
            state: &self.passkeys,
            failures: &self.failed_requests,
            dialogs: self.dialogs.as_ref(),
        }
    }
}

pub(super) fn dispatch_when_ready(document: TabDocument, command: SharedCommand, reply: CliReply) {
    let ready = displayed_document(document, load_wait(&command));
    let failures = document.failures.clone();
    let dialogs = document.dialogs.cloned();
    glib::MainContext::default().spawn_local(async move {
        let mut ready = ready.await;
        // A picture of an error page is still useful.
        if !matches!(command, SharedCommand::Screenshot) {
            ready = without_page_error(ready, &failures);
        }
        match ready {
            Ok((view, origin)) => shared_view::execute(&view, &origin, command, dialogs, reply),
            Err(error) => drop(reply.send(Err(error))),
        }
    });
}

fn load_wait(command: &SharedCommand) -> Duration {
    match command {
        SharedCommand::Check(..) | SharedCommand::Select(..) => RETRIED_LOAD_WAIT,
        _ => DOCUMENT_WAIT,
    }
}

type ReadyDocument = Result<(WebView, String), String>;

/// Like `displayed_document`, but fails with the reason if the tab shows an error page.
fn ready_document(
    document: TabDocument,
    load_wait: Duration,
) -> impl Future<Output = ReadyDocument> + 'static {
    let ready = displayed_document(document, load_wait);
    let failures = document.failures.clone();
    async move { without_page_error(ready.await, &failures) }
}

fn without_page_error(ready: ReadyDocument, failures: &FailedRequests) -> ReadyDocument {
    failures.page_error().map_or(ready, Err)
}

/// Waits for a loaded web document, and returns its view and origin. After `load_wait`, a
/// displayed document is enough: one stalled resource can keep a page loading.
fn displayed_document(
    document: TabDocument,
    load_wait: Duration,
) -> impl Future<Output = ReadyDocument> + 'static {
    let web_view = document.view.downgrade();
    let document = Rc::downgrade(document.state);
    async move {
        let start = Instant::now();
        while let (Some(view), Some(state)) = (web_view.upgrade(), document.upgrade()) {
            let waited = start.elapsed();
            if (waited >= load_wait || !view.is_loading())
                && state.borrow().document_id.is_some()
                && let Some(origin) = view.uri().as_deref().and_then(shared_view::origin)
            {
                return Ok((view, origin));
            }
            if waited >= DOCUMENT_WAIT {
                break;
            }
            glib::timeout_future(Duration::from_millis(40)).await;
        }
        Err("target document is not ready".into())
    }
}

fn start_agent_fill(
    tab: TabId,
    view: &WebView,
    state: &ViewPasskeyState,
    (account, second_step): (enpass::AgentAccount, bool),
    caller: CliCaller,
    reply: CliReply,
) {
    let mut current = state.borrow_mut();
    let binding = match current.login_binding(view) {
        _ if view.is_loading() => Err("loading"),
        Some(binding) if binding.origin == account.origin => Ok(binding),
        _ => Err("other_origin"),
    };
    let is_busy =
        current.agent_fill.is_some() || current.logins.is_some() || current.pending.is_some();
    let binding = match binding {
        Ok(_) if is_busy => Err("busy"),
        binding => binding,
    };
    let binding = match binding {
        Ok(binding) => binding,
        Err(reason) => {
            let _ = reply.try_send(Err(unavailable(reason)));
            return;
        }
    };
    let id = glib::uuid_string_random().to_string();
    let fill = AgentFill {
        tab,
        id: id.clone(),
        binding,
        account,
        second_step,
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
            Either::Right(_) => Err(unavailable("timeout")),
        };
        fill.clear_operation();
        reply.finish(result);
    });
    current.agent_fill = Some(AgentFillOperation { id, task });
}

async fn wait_for_cancellation(caller: &CliCaller, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while caller.connected() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        glib::timeout_future(CALLER_CHECK_INTERVAL.min(remaining)).await;
    }
}

impl AgentFill {
    fn current_view(&self) -> Option<WebView> {
        if !self.caller.connected() {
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
        let step = self.evaluate("[null,null]", true).await;
        let (login, result) = match step.as_deref() {
            Some("code") if self.second_step => (self.request_login().await?, "code filled"),
            Some("password") if !self.second_step => (self.request_login().await?, "filled"),
            // The caller already knows the username, so Enpass is not needed.
            Some("username") if !self.second_step => (
                enpass::username_argument(&self.account.username),
                "username filled",
            ),
            Some(
                reason @ ("no_login_field"
                | "several_login_fields"
                | "no_code_field"
                | "several_code_fields"),
            ) => {
                return Err(unavailable(reason));
            }
            _ => return Err(unavailable(PAGE_CHANGED)),
        };
        match self.evaluate(login.as_str(), false).await.as_deref() {
            Some("true") => Ok(result.into()),
            _ => Err(unavailable(PAGE_CHANGED)),
        }
    }

    async fn request_login(&self) -> Result<enpass::SecretString, String> {
        let reply = enpass::request_agent_fill(
            &self.account,
            &self.binding.document,
            self.tab,
            &self.id,
            self.caller.identity,
            self.second_step,
        )
        .await;
        match reply {
            Ok(Some(enpass::PasswordReply::Password(credentials)))
                if !self.second_step && credentials.matches_username(&self.account.username) =>
            {
                Ok(credentials.into_json_argument())
            }
            Ok(Some(enpass::PasswordReply::Code { code })) if self.second_step => code
                .into_code_argument()
                .ok_or_else(|| unavailable("enpass_error")),
            Ok(Some(enpass::PasswordReply::Denied(denial))) => Err(denial.to_string()),
            Ok(None) => Err(enpass::NoConnection.to_string()),
            _ => Err(unavailable("enpass_error")),
        }
    }

    /// Returns the answer of the fill script as text, or `None` if the document has changed.
    async fn evaluate(&self, login: &str, preflight: bool) -> Option<String> {
        let view = self.current_view()?;
        let args = glib::VariantDict::new(None);
        args.insert("origin", self.binding.origin.as_str());
        args.insert("documentId", self.binding.document.as_str());
        args.insert("requestId", self.id.as_str());
        args.insert("login", login);
        args.insert("preflight", i32::from(preflight));
        args.insert("secondStep", i32::from(self.second_step));
        let answer = view
            .call_async_javascript_function_future(
                AGENT_FILL_BODY,
                Some(&args.end()),
                Some(ENPASS_WORLD),
                None,
            )
            .await
            .ok()?;
        self.current_view().map(|_| answer.to_str().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Shutdown;

    #[test]
    #[ignore = "requires headless WPE and a fresh isolated XDG_STATE_HOME"]
    fn agent_fill_cancels_on_navigation_and_reports_a_denial() {
        use crate::engine::{
            connect_enpass, enpass_content_manager,
            page_context_menu::tests::{fixture_view_with, wait_for_load},
        };
        use std::{
            io::{Read, Write},
            os::unix::net::{UnixListener, UnixStream},
            path::PathBuf,
        };
        let dir = PathBuf::from(std::env::var_os("XDG_STATE_HOME").unwrap()).join("enpass-gui");
        std::fs::create_dir(&dir).expect("use a fresh XDG_STATE_HOME");
        let listener = UnixListener::bind(dir.join("socket")).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (client, socket) = UnixStream::pair().unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        glib::MainContext::default().block_on(async {
            let view = fixture_view_with(&enpass_content_manager());
            let (events, _events) = futures::channel::mpsc::unbounded();
            let state = connect_enpass(7, &view, &Default::default(), &events, false);
            let load = || {
                view.load_html(
                    "<form><input type=password></form>",
                    Some("http://localhost/"),
                )
            };
            wait_for_load(&view, load).await;
            let binding = state.borrow().login_binding(&view).unwrap();
            let start = |origin: &str| {
                start_agent_fill(
                    7,
                    &view,
                    &state,
                    (
                        enpass::AgentAccount {
                            origin: origin.into(),
                            username: "fixture".into(),
                            item: Some("11111111-1111-4111-8111-111111111111".into()),
                        },
                        false,
                    ),
                    CliCaller::fixture(&socket),
                    tx.clone(),
                )
            };
            start("http://localhost:8181");
            let answer = rx.try_recv().unwrap();
            assert_eq!(answer.unwrap_err(), "unavailable: other_origin");
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            start(&binding.origin);
            let mut provider = accept_request(&listener).await;
            wait_for_load(&view, load).await;
            let next = state.borrow().login_binding(&view).unwrap();
            assert_eq!(next.origin, binding.origin);
            assert_ne!(next.document, binding.document);
            let answer = rx.try_recv().unwrap();
            assert_eq!(answer.unwrap_err(), "unavailable: page_changed");
            provider
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut frame = Vec::new();
            provider.read_to_end(&mut frame).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&frame[4..]).unwrap();
            assert_eq!(request["type"], "agent_fill_v2");
            assert_eq!(request["item"], "11111111-1111-4111-8111-111111111111");
            assert_eq!(request["document"], binding.document);
            assert_eq!(request["origin"], binding.origin);
            assert!(
                view.evaluate_javascript_future(
                    "document.querySelector('input').value === ''",
                    None,
                    None
                )
                .await
                .unwrap()
                .to_boolean()
            );

            start(&next.origin);
            let mut provider = accept_request(&listener).await;
            let denial = br#"{"type":"denied","reason":"locked"}"#;
            provider
                .write_all(&(denial.len() as u32).to_le_bytes())
                .unwrap();
            provider.write_all(denial).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let answer = loop {
                if let Ok(answer) = rx.try_recv() {
                    break answer;
                }
                assert!(Instant::now() < deadline, "no answer to the denied fill");
                glib::timeout_future(Duration::from_millis(10)).await;
            };
            assert_eq!(answer.unwrap_err(), "denied: locked");
        });
    }

    async fn accept_request(
        listener: &std::os::unix::net::UnixListener,
    ) -> std::os::unix::net::UnixStream {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((conn, _)) => return conn,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "no Enpass fill request");
                    glib::timeout_future(Duration::from_millis(10)).await;
                }
                Err(e) => panic!("{e}"),
            }
        }
    }

    #[test]
    fn agent_fill_monitor_waits_for_full_close_and_cancels_before_timeout() {
        let (peer, socket) = std::os::unix::net::UnixStream::pair().unwrap();
        let caller = CliCaller::fixture(&socket);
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
