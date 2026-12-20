//! WPE owns the suspended script. Only its one-shot reply crosses the UI boundary.
use std::{cell::RefCell, rc::Rc};

use futures::channel::{mpsc::UnboundedSender, oneshot};
use wpe_platform::ViewExt as _;
use wpe_webkit::{LoadEvent, ScriptDialog, ScriptDialogType, WebView, WebViewExt as _};

use super::{Event, TabId, emit_event, shared_view};

#[derive(Debug, PartialEq)]
pub(crate) enum Kind {
    Alert,
    Confirm,
    Prompt(String),
}

pub(crate) struct Request {
    pub origin: String,
    pub message: String,
    pub kind: Kind,
    /// Dropping the sender cancels. An empty reply is still an explicit OK.
    pub reply: oneshot::Sender<String>,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request").finish_non_exhaustive()
    }
}

struct Pending {
    dialog: ScriptDialog,
    task: glib::JoinHandle<()>,
}

pub(super) struct Dialogs {
    tab: TabId,
    events: UnboundedSender<Event>,
    origin: RefCell<Option<String>>,
    pending: RefCell<Option<Pending>>,
}

impl Dialogs {
    pub(super) fn connect(
        tab: TabId,
        web: &WebView,
        events: &UnboundedSender<Event>,
        agent: bool,
        ephemeral: bool,
    ) -> Option<Rc<Self>> {
        if crate::APP_ID != "browser" || agent || ephemeral {
            return None;
        }
        let dialogs = Rc::new(Self {
            tab,
            events: events.clone(),
            origin: RefCell::default(),
            pending: RefCell::default(),
        });
        let navigation = dialogs.clone();
        web.connect_load_changed(move |web, event| match event {
            LoadEvent::Started => navigation.invalidate(),
            LoadEvent::Committed => {
                // ScriptDialog has no frame URI. Label the committed tab, never a provisional URL.
                let origin = web.uri().as_deref().and_then(shared_view::origin);
                navigation.origin.replace(origin);
            }
            _ => {}
        });
        let process = dialogs.clone();
        web.connect_web_process_terminated(move |_, _| process.invalidate());
        let visibility = dialogs.clone();
        web.wpe_view()?.connect_mapped_notify(move |view| {
            if !view.is_mapped() {
                visibility.cancel();
            }
        });
        let owner = Rc::downgrade(&dialogs);
        web.connect_script_dialog(move |web, dialog| {
            if dialog.dialog_type() == ScriptDialogType::BeforeUnloadConfirm {
                return false;
            }
            if let Some(owner) = owner.upgrade()
                && web.wpe_view().is_some_and(|view| view.is_mapped())
            {
                owner.show(dialog);
            }
            true
        });
        Some(dialogs)
    }

    fn show(self: &Rc<Self>, dialog: &ScriptDialog) {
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
            task,
        }));
        self.notify(Some(request));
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

    fn invalidate(&self) {
        self.origin.take();
        self.cancel();
    }

    pub(super) fn cancel(&self) {
        if let Some(pending) = self.pending.take() {
            pending.task.abort();
            self.notify(None);
            pending.dialog.close();
        }
    }
}

#[cfg(test)]
mod tests;
