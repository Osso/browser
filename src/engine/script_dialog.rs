//! WPE owns the suspended script. Only its one-shot reply crosses the UI boundary.
use std::{cell::RefCell, rc::Rc};

use futures::channel::{mpsc::UnboundedSender, oneshot};
use wpe_platform::ViewExt as _;
use wpe_webkit::{LoadEvent, ScriptDialog, ScriptDialogType, WebView, WebViewExt as _};

use super::{Event, TabId, emit_event, shared_view};
use crate::shared_tab::DialogAction;

#[derive(Debug, PartialEq)]
pub(crate) enum Kind {
    Alert,
    Confirm,
    Prompt(String),
}

pub struct Request {
    pub origin: String,
    pub message: String,
    pub(crate) kind: Kind,
    /// Dropping the sender cancels. An empty reply is still an explicit OK.
    pub reply: oneshot::Sender<String>,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request").finish_non_exhaustive()
    }
}

enum Responder {
    Desktop(glib::JoinHandle<()>),
    Agent { id: String, info: String },
}

struct Pending {
    dialog: ScriptDialog,
    responder: Responder,
}

pub(super) struct Dialogs {
    tab: TabId,
    agent: bool,
    events: UnboundedSender<Event>,
    origin: RefCell<Option<String>>,
    pending: RefCell<Option<Pending>>,
    waiting: RefCell<Vec<oneshot::Sender<()>>>,
}

impl Dialogs {
    /// Resolves when the page asks for its next dialog, which suspends its scripts.
    pub(super) fn next_shown(&self) -> oneshot::Receiver<()> {
        let (shown, next) = oneshot::channel();
        let mut waiting = self.waiting.borrow_mut();
        waiting.retain(|earlier| !earlier.is_canceled());
        waiting.push(shown);
        next
    }

    fn announce(&self) {
        for shown in self.waiting.take() {
            // The command can have ended.
            let _ = shown.send(());
        }
    }

    pub(super) fn connect(
        tab: TabId,
        web: &WebView,
        events: &UnboundedSender<Event>,
        agent: bool,
        ephemeral: bool,
    ) -> Option<Rc<Self>> {
        if ephemeral || (!agent && crate::APP_ID != "browser") {
            return None;
        }
        let dialogs = Rc::new(Self {
            tab,
            agent,
            events: events.clone(),
            origin: RefCell::default(),
            pending: RefCell::default(),
            waiting: RefCell::default(),
        });
        let navigation = dialogs.clone();
        let displayed = RefCell::new(None);
        web.connect_load_changed(move |web, event| match event {
            LoadEvent::Started => navigation.invalidate(),
            LoadEvent::Committed => {
                // ScriptDialog has no frame URI. Label the committed tab, never a provisional URL.
                let origin = web.uri().as_deref().and_then(shared_view::origin);
                displayed.replace(origin.clone());
                navigation.origin.replace(origin);
            }
            // Without a commit since `Started`, the old document is still displayed.
            LoadEvent::Finished if navigation.origin.borrow().is_none() => {
                navigation.origin.replace(displayed.borrow().clone());
            }
            _ => {}
        });
        let process = dialogs.clone();
        web.connect_web_process_terminated(move |_, _| process.invalidate());
        let visibility = dialogs.clone();
        web.wpe_view()?.connect_mapped_notify(move |view| {
            if !visibility.agent && !view.is_mapped() {
                visibility.cancel();
            }
        });
        let owner = Rc::downgrade(&dialogs);
        web.connect_script_dialog(move |web, dialog| {
            if dialog.dialog_type() == ScriptDialogType::BeforeUnloadConfirm {
                return false;
            }
            if let Some(owner) = owner.upgrade()
                && (owner.agent || web.wpe_view().is_some_and(|view| view.is_mapped()))
            {
                owner.show(dialog);
            }
            true
        });
        Some(dialogs)
    }

    fn show(self: &Rc<Self>, dialog: &ScriptDialog) {
        self.announce();
        let Some(origin) = self.origin.borrow().clone() else {
            return;
        };
        if self.pending.borrow().is_some() {
            return;
        }
        let kind = match dialog.dialog_type() {
            ScriptDialogType::Alert => Kind::Alert,
            ScriptDialogType::Confirm => Kind::Confirm,
            ScriptDialogType::Prompt => {
                Kind::Prompt(dialog.prompt_get_default_text().unwrap_or_default().into())
            }
            _ => return,
        };
        if self.agent {
            self.hold_for_agent(dialog, &origin, kind);
            return;
        }
        let (reply, answer) = oneshot::channel();
        let request = Request {
            origin,
            message: dialog.message().unwrap_or_default().into(),
            kind,
            reply,
        };
        let owner = Rc::downgrade(self);
        let task = glib::MainContext::ref_thread_default().spawn_local(async move {
            let result = answer.await;
            if let Some(owner) = owner.upgrade() {
                owner.finish(result.ok());
            }
        });
        self.pending.replace(Some(Pending {
            dialog: dialog.clone(),
            responder: Responder::Desktop(task),
        }));
        self.notify(Some(request));
    }

    fn hold_for_agent(&self, dialog: &ScriptDialog, origin: &str, kind: Kind) {
        let id = glib::uuid_string_random().to_string();
        let name = match kind {
            Kind::Alert => "alert",
            Kind::Confirm => "confirm",
            Kind::Prompt(_) => "prompt",
        };
        let info = serde_json::json!({
            "id": id, "type": name, "origin": origin,
            "text": dialog.message().as_deref().unwrap_or_default(),
        })
        .to_string();
        self.pending.replace(Some(Pending {
            dialog: dialog.clone(),
            responder: Responder::Agent { id, info },
        }));
    }

    pub(super) fn agent_pending(&self) -> bool {
        self.agent && self.pending.borrow().is_some()
    }

    pub(super) fn agent_dialog(&self, action: DialogAction) -> Result<String, String> {
        if !self.agent {
            return Err("unavailable".into());
        }
        let pending = self.pending.borrow();
        let Some(Pending {
            dialog,
            responder: Responder::Agent { id, info },
        }) = pending.as_ref()
        else {
            return match action {
                DialogAction::Inspect => Ok("null".into()),
                _ => Err("stale dialog".into()),
            };
        };
        let answer = match action {
            DialogAction::Inspect => return Ok(info.clone()),
            DialogAction::Dismiss { id: key } if key == *id => None,
            DialogAction::Accept { id: key } if key == *id => {
                let text = if dialog.dialog_type() == ScriptDialogType::Prompt {
                    dialog.prompt_get_default_text().unwrap_or_default().into()
                } else {
                    String::new()
                };
                Some(text)
            }
            DialogAction::Answer { id: key, text } if key == *id => {
                if dialog.dialog_type() != ScriptDialogType::Prompt {
                    return Err("only prompts accept text".into());
                }
                Some(text)
            }
            _ => return Err("stale dialog".into()),
        };
        drop(pending);
        self.finish(answer);
        Ok("ok".into())
    }

    fn notify(&self, request: Option<Request>) {
        emit_event(
            &self.events,
            Event::ScriptDialog {
                tab: self.tab,
                request,
            },
        );
    }

    fn finish(&self, answer: Option<String>) {
        let Some(Pending { dialog, .. }) = self.pending.take() else {
            return;
        };
        if let Some(text) = answer {
            match dialog.dialog_type() {
                ScriptDialogType::Confirm => dialog.confirm_set_confirmed(true),
                ScriptDialogType::Prompt => dialog.prompt_set_text(&text),
                _ => {}
            }
        }
        dialog.close();
    }

    pub(super) fn invalidate(&self) {
        self.origin.take();
        self.cancel();
    }

    pub(super) fn cancel(&self) {
        if let Some(pending) = self.pending.take() {
            if let Responder::Desktop(task) = pending.responder {
                task.abort();
                self.notify(None);
            }
            pending.dialog.close();
        }
    }
}

#[cfg(test)]
mod tests;
