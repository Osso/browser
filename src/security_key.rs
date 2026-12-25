//! Trusted provider selection for document-bound WebAuthn ceremonies.
use crate::engine::{Event, TabId};
use crate::enpass::{self, Attachment, BrowserWindow, Ceremony, Reply, Request};
use anyhow::{Context, Result, ensure};
use futures::channel::{mpsc::UnboundedSender, oneshot};
use gio::{SubprocessFlags, SubprocessLauncher};
use serde::de::DeserializeOwned;
use std::ffi::OsStr;

#[derive(Clone, Copy, Debug)]
pub enum Provider {
    Enpass,
    Usb,
    Denied,
}

/// Cancelling the owning WebKit task must also close the helper's dialogs and device.
struct HelperGroup(libc::pid_t);

impl Drop for HelperGroup {
    fn drop(&mut self) {
        // Only the child and its dialogs belong to the group created before exec.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }
}

#[derive(serde::Serialize)]
struct UsbMessage<'a> {
    #[serde(flatten)]
    request: &'a Request,
    app_id: Option<&'a str>,
}

async fn run_helper<T: DeserializeOwned>(mode: &str, message: &impl serde::Serialize) -> Result<T> {
    let input = glib::Bytes::from_owned(serde_json::to_vec(message)?);
    let path = std::env::current_exe()?.with_file_name("browser-security-key");
    let launcher =
        SubprocessLauncher::new(SubprocessFlags::STDIN_PIPE | SubprocessFlags::STDOUT_PIPE);
    launcher.set_child_setup(|| unsafe {
        if libc::setpgid(0, 0) != 0 {
            libc::_exit(126);
        }
    });
    let child = launcher.spawn(&[path.as_os_str(), OsStr::new(mode)])?;
    let pid = child
        .identifier()
        .context("security-key helper did not start")?
        .parse()?;
    let _group = HelperGroup(pid);
    let (out, _) = child.communicate_future(Some(&input)).await?;
    ensure!(child.is_successful(), "security-key helper failed");
    Ok(serde_json::from_slice(
        &out.context("empty security-key reply")?,
    )?)
}

#[derive(Debug)]
pub struct Chooser {
    pub origin: String,
    pub create: bool,
    /// The provider and the window the user chose it in.
    pub reply: oneshot::Sender<(Provider, BrowserWindow)>,
}

struct OpenChooser<'a> {
    tab: TabId,
    events: &'a UnboundedSender<Event>,
}

impl Drop for OpenChooser<'_> {
    fn drop(&mut self) {
        // Navigation can abort the WebKit task while the chooser is visible.
        crate::engine::emit_event(
            self.events,
            Event::PasskeyChooser {
                tab: self.tab,
                request: None,
            },
        );
    }
}

async fn choose_provider(
    tab: TabId,
    events: &UnboundedSender<Event>,
    request: &Request,
) -> (Provider, Option<BrowserWindow>) {
    if let Ceremony::Create(registration) = &request.ceremony
        && registration.attachment == Some(Attachment::Platform)
    {
        return (Provider::Enpass, None);
    }
    let _open = OpenChooser { tab, events };
    let (reply, choice) = oneshot::channel();
    let chooser = Chooser {
        origin: request.origin.clone(),
        create: matches!(request.ceremony, Ceremony::Create(_)),
        reply,
    };
    crate::engine::emit_event(
        events,
        Event::PasskeyChooser {
            tab,
            request: Some(chooser),
        },
    );
    match choice.await {
        Ok((provider, window)) => (provider, Some(window)),
        Err(_) => (Provider::Denied, None),
    }
}

pub async fn request_passkey(
    tab: TabId,
    events: &UnboundedSender<Event>,
    request: &Request,
) -> Result<(Reply, Option<Attachment>)> {
    let create = matches!(request.ceremony, Ceremony::Create(_));
    let (provider, window) = choose_provider(tab, events, request).await;
    let (reply, attachment) = match provider {
        Provider::Enpass => {
            let reply = enpass::request_passkey(request, window.as_ref()).await?;
            if matches!(reply, Reply::Assertion { .. }) {
                log::debug!(target: "browser::passkey_receipt", "tab {tab}: Enpass assertion for {}", request.origin);
            }
            (reply, Attachment::Platform)
        }
        Provider::Usb => {
            let mode = if create { "create" } else { "usb" };
            let message = UsbMessage {
                request,
                app_id: request.app_id.as_deref(),
            };
            (run_helper(mode, &message).await?, Attachment::CrossPlatform)
        }
        Provider::Denied => return Ok((Reply::Denied, None)),
    };
    match &reply {
        Reply::Assertion { .. } => ensure!(!create, "unexpected assertion during registration"),
        Reply::Attestation { .. } | Reply::Excluded => {
            ensure!(create, "unexpected registration during sign-in")
        }
        _ => (),
    }
    Ok((reply, Some(attachment)))
}
