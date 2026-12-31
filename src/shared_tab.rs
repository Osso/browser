use crate::enpass::{AgentAccount, Denial, NoConnection};
use anyhow::{Context, bail};
use serde_json::{Value, json};
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

mod capability;
#[cfg(feature = "panels")]
pub(crate) mod desktop;
pub(crate) mod pin;
#[cfg(feature = "panels")]
pub(crate) mod processes;
pub(crate) mod upload;

const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_REPLY_BYTES: usize = 1024 * 1024;
const MAX_SCREENSHOT_BYTES: usize = 32 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const DISPATCH_TIMEOUT: Duration = Duration::from_secs(5);
/// The wait for the target, the movement of the pointer and the reaction of the page.
/// browser-cli waits 12 seconds for the reply.
const POINTER_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DialogAction {
    #[serde(skip_deserializing)]
    Inspect,
    Accept {
        id: String,
    },
    Dismiss {
        id: String,
    },
    Answer {
        id: String,
        text: String,
    },
}

impl fmt::Debug for DialogAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Inspect => "Inspect",
            Self::Accept { .. } => "Accept(<redacted>)",
            Self::Dismiss { .. } => "Dismiss(<redacted>)",
            Self::Answer { .. } => "Answer(<redacted>)",
        })
    }
}

/// One authorized socket request. `session` comes from its Pi capability.
pub struct SharedRequest {
    pub tab: u64,
    pub instance: Option<String>,
    pub session: String,
    pub command: SharedCommand,
}

pub enum SharedCommand {
    List,
    Close,
    FailedRequests,
    Downloads,
    RuntimeConsole,
    RuntimeExceptions,
    /// Attach caller-named files, already read, to one file input.
    Attach(upload::Upload),
    Url,
    Title,
    Text(String),
    Eval(String),
    Snapshot {
        scope: String,
        diff: bool,
        /// The next diff starts here.
        baseline: bool,
    },
    /// Base64 PNG of the tab's visible viewport.
    Screenshot,
    ScreenshotElement(String),
    ScreenshotAnnotated,
    /// Base64 PNG of the whole document.
    ScreenshotFull,
    Back,
    Forward,
    Reload,
    /// Number of elements matching a CSS selector, for `wait <selector>`.
    Count(String),
    /// Live value of one form field.
    FieldValue(String),
    /// One attribute of one element, as JSON text.
    Attr(String, String),
    /// Inner HTML of one element, without password values.
    Html(String),
    WaitState(String, String),
    Click(String, PointerStyle),
    Hover(String, PointerStyle),
    Check(String, bool),
    Select(String, String),
    Scroll(String, i32, i32),
    Press(String),
    Open(String),
    /// Open a background Agent-panel tab; an empty argument leaves it blank.
    New(String),
    Dialog(DialogAction),
    Fill(String, String),
    Type(String, String),
    EnpassFill {
        account: AgentAccount,
        second_step: bool,
        caller: Option<CliCaller>,
    },
}

/// How the pointer gets to the target of a click or hover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerStyle {
    /// Many moves, like a hand.
    Hand,
    /// One move to the center.
    Direct,
}

impl fmt::Debug for SharedCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::List => formatter.write_str("List"),
            Self::Close => formatter.write_str("Close"),
            Self::FailedRequests => formatter.write_str("FailedRequests"),
            Self::Downloads => formatter.write_str("Downloads"),
            Self::RuntimeConsole => formatter.write_str("RuntimeConsole"),
            Self::RuntimeExceptions => formatter.write_str("RuntimeExceptions"),
            Self::Attach(_) => formatter.write_str("Attach(<redacted>)"),
            Self::EnpassFill { .. } => formatter.write_str("EnpassFill(<redacted>)"),
            Self::Url => formatter.write_str("Url"),
            Self::Title => formatter.write_str("Title"),
            Self::Snapshot { .. } => formatter.write_str("Snapshot"),
            Self::Eval(_) => formatter.debug_tuple("Eval").field(&"<redacted>").finish(),
            Self::Screenshot => formatter.write_str("Screenshot"),
            Self::ScreenshotElement(_) => formatter.write_str("ScreenshotElement(<redacted>)"),
            Self::ScreenshotAnnotated => formatter.write_str("ScreenshotAnnotated"),
            Self::ScreenshotFull => formatter.write_str("ScreenshotFull"),
            Self::FieldValue(_) => formatter.write_str("FieldValue(<redacted>)"),
            Self::Attr(..) => formatter.write_str("Attr(<redacted>)"),
            Self::Html(_) => formatter.write_str("Html(<redacted>)"),
            Self::Back => formatter.write_str("Back"),
            Self::Forward => formatter.write_str("Forward"),
            Self::Reload => formatter.write_str("Reload"),
            Self::WaitState(..) => formatter.write_str("WaitState(<redacted>)"),
            Self::Count(_) => formatter.debug_tuple("Count").field(&"<redacted>").finish(),
            Self::Text(_) => formatter.debug_tuple("Text").field(&"<redacted>").finish(),
            Self::Hover(..) => formatter.write_str("Hover(<redacted>)"),
            Self::Check(..) => formatter.write_str("Check(<redacted>)"),
            Self::Select(..) => formatter.write_str("Select(<redacted>)"),
            Self::Scroll(..) => formatter.write_str("Scroll(<redacted>)"),
            Self::Click(..) => formatter.debug_tuple("Click").field(&"<redacted>").finish(),
            Self::Press(_) => formatter.debug_tuple("Press").field(&"<redacted>").finish(),
            Self::Open(_) => formatter.debug_tuple("Open").field(&"<redacted>").finish(),
            Self::New(_) => formatter.debug_tuple("New").field(&"<redacted>").finish(),
            Self::Dialog(_) => formatter.write_str("Dialog(<redacted>)"),
            Self::Fill(_, _) => formatter
                .debug_tuple("Fill")
                .field(&"<redacted>")
                .field(&"<redacted>")
                .finish(),
            Self::Type(_, _) => formatter
                .debug_tuple("Type")
                .field(&"<redacted>")
                .field(&"<redacted>")
                .finish(),
        }
    }
}

pub(crate) struct SharedListener {
    path: PathBuf,
    socket_identity: (u64, u64),
    stop: Option<UnixStream>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for SharedListener {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("socket listener panicked: {}", self.path.display());
        }
        remove_owned_socket(&self.path, self.socket_identity);
    }
}

pub(crate) fn listen(
    dispatch: impl Fn(SharedRequest, SyncSender<Result<String, String>>) -> Result<(), String>
    + Send
    + Sync
    + 'static,
) -> anyhow::Result<SharedListener> {
    capability::initialize();
    let dispatch = Arc::new(dispatch);
    let path = socket_path()?;
    prepare_private_directory(path.parent().context("shared-tab socket has no parent")?)?;
    listen_at(path, move |stream| {
        // An unreadable pin is treated like a missing one: every command is unavailable.
        handle_connection(stream, pin::Pin::load().ok().flatten(), &dispatch)
    })
}

fn listen_at(
    path: PathBuf,
    handle: impl Fn(UnixStream) + Send + 'static,
) -> anyhow::Result<SharedListener> {
    remove_stale_socket(&path)?;

    let listener = UnixListener::bind(&path).context("bind shared-tab socket")?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
        .context("set shared-tab socket permissions")?;
    let metadata = fs::symlink_metadata(&path).context("inspect shared-tab socket")?;
    if !metadata.file_type().is_socket() || metadata.uid() != unsafe { libc::getuid() } {
        bail!("shared-tab socket is not an owned socket");
    }
    let socket_identity = (metadata.dev(), metadata.ino());
    listener
        .set_nonblocking(true)
        .context("set shared-tab listener nonblocking")?;

    let (stop, thread_stop) = UnixStream::pair().context("create listener shutdown signal")?;
    let server = thread::Builder::new()
        .name(
            path.file_stem()
                .context("missing socket name")?
                .to_string_lossy()
                .into_owned(),
        )
        .spawn(move || serve(listener, handle, thread_stop))
        .context("start shared-tab listener")?;

    Ok(SharedListener {
        path,
        socket_identity,
        stop: Some(stop),
        thread: Some(server),
    })
}

fn socket_path() -> anyhow::Result<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    if runtime.is_empty() {
        bail!("XDG_RUNTIME_DIR is empty");
    }
    let runtime = PathBuf::from(runtime);
    if !runtime.is_absolute() {
        bail!("XDG_RUNTIME_DIR must be absolute");
    }
    let metadata = fs::symlink_metadata(&runtime).context("inspect XDG_RUNTIME_DIR")?;
    if !metadata.is_dir()
        || metadata.uid() != unsafe { libc::getuid() }
        || metadata.mode() & 0o7777 != 0o700
    {
        bail!(
            "XDG_RUNTIME_DIR is not a trusted private directory (uid {}, mode {:#o})",
            metadata.uid(),
            metadata.mode() & 0o7777
        );
    }
    Ok(runtime.join(crate::APP_ID).join("shared-tab.sock"))
}

fn prepare_private_directory(path: &Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Err(error) = fs::DirBuilder::new().mode(0o700).create(path)
                && error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(error).context("create shared-tab directory");
            }
        }
        Err(error) => return Err(error).context("inspect shared-tab directory"),
    }
    // Verify after creating too: the directory may have been replaced meanwhile.
    let metadata = fs::symlink_metadata(path).context("verify shared-tab directory")?;
    // symlink_metadata does not follow links, so a symlink is not a directory.
    if !metadata.is_dir() {
        bail!("shared-tab directory is not a real directory");
    }
    if metadata.uid() != unsafe { libc::getuid() } {
        bail!("shared-tab directory has a different owner");
    }
    if metadata.mode() & 0o7777 != 0o700 {
        bail!("shared-tab directory does not have owner-only permissions");
    }
    Ok(())
}

fn remove_stale_socket(path: &Path) -> anyhow::Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("inspect existing shared-tab socket"),
    };
    if !metadata.file_type().is_socket() || metadata.uid() != unsafe { libc::getuid() } {
        bail!("refusing to replace an untrusted shared-tab socket entry");
    }
    match UnixStream::connect(path) {
        Ok(_) => bail!("shared-tab socket already has a listener"),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) =>
        {
            let current = fs::symlink_metadata(path).context("recheck stale shared-tab socket")?;
            if !current.file_type().is_socket()
                || current.uid() != unsafe { libc::getuid() }
                || current.dev() != metadata.dev()
                || current.ino() != metadata.ino()
            {
                bail!("shared-tab socket changed while checking stale entry");
            }
            fs::remove_file(path).context("remove stale shared-tab socket")?;
        }
        Err(error) => return Err(error).context("check existing shared-tab socket"),
    }
    Ok(())
}

fn remove_owned_socket(path: &Path, identity: (u64, u64)) {
    if let Ok(metadata) = fs::symlink_metadata(path)
        && metadata.file_type().is_socket()
        && (metadata.dev(), metadata.ino()) == identity
    {
        let _ = fs::remove_file(path);
    }
}

fn serve(listener: UnixListener, handle: impl Fn(UnixStream), stop: UnixStream) {
    let mut sockets = [listener.as_raw_fd(), stop.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        // SAFETY: both sockets stay open for the entire wait. Dropping the peer wakes poll.
        if unsafe { libc::poll(sockets.as_mut_ptr(), sockets.len() as _, -1) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            log::error!("listener poll failed: {error}");
            return;
        }
        if sockets[1].revents != 0 {
            return;
        }
        match listener.accept() {
            Ok((stream, _)) => handle(stream),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => {
                log::warn!("listener accept failed: {error}");
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn handle_connection(
    mut stream: UnixStream,
    pin: Option<pin::Pin>,
    dispatch: &Arc<
        impl Fn(SharedRequest, SyncSender<Result<String, String>>) -> Result<(), String>
        + Send
        + Sync
        + 'static,
    >,
) {
    if stream.set_read_timeout(Some(IO_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(IO_TIMEOUT)).is_err()
        || !peer_is_owner(&stream)
    {
        return;
    }
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(error) => {
            let _ = write_response(&mut stream, Err(error));
            return;
        }
    };
    let session = match authorize(&request, pin.as_ref()) {
        Ok(session) => session,
        Err(error) => {
            if let Err(error) = write_response(&mut stream, Err(error)) {
                log::debug!("capability refusal reply failed: {error}");
            }
            return;
        }
    };
    let name = request.get("command").and_then(Value::as_str);
    if name == Some("capabilities") && request["tab"] == 0 && request["argument"] == "" {
        let result = capabilities(&stream).to_string();
        if let Err(error) = write_response(&mut stream, Ok(result)) {
            log::debug!("capability reply failed: {error}");
        }
        return;
    }
    let pending = parse_request(&request, session)
        .and_then(|request| verify_fill_caller(request, &stream))
        .and_then(|request| dispatch_command(request, dispatch.as_ref()));
    let limit = match name {
        Some("screenshot" | "screenshot_element" | "screenshot_annotated" | "screenshot_full") => {
            MAX_SCREENSHOT_BYTES
        }
        _ => MAX_REPLY_BYTES,
    };
    // A command can take seconds, and the other callers must not wait for it.
    let reply = move || {
        let result = pending.and_then(PendingReply::wait);
        if let Err(error) = write_limited_response(&mut stream, result, limit) {
            log::debug!("shared tab reply failed: {error}");
        }
    };
    if let Err(error) = thread::Builder::new().name("cli-reply".into()).spawn(reply) {
        log::warn!("shared tab reply has no thread: {error}");
    }
}

/// An Enpass fill also needs the installed `browser-cli` as its peer.
fn verify_fill_caller(
    mut request: SharedRequest,
    stream: &UnixStream,
) -> Result<SharedRequest, String> {
    if let SharedCommand::EnpassFill { caller, .. } = &mut request.command {
        *caller = Some(CliCaller::authenticate(stream).map_err(|error| {
            log::debug!("Enpass CLI verification refused: {error}");
            if error.is::<Denial>() || error.is::<NoConnection>() {
                error.to_string()
            } else {
                "denied".into()
            }
        })?);
    }
    Ok(request)
}

/// Returns the session ID only after approving a fresh Pi capability for the exact request.
fn authorize(request: &Value, pin: Option<&pin::Pin>) -> Result<String, String> {
    let pin = pin.ok_or("unavailable")?;
    let token = request
        .get("capability")
        .and_then(Value::as_str)
        .ok_or("capability required")?;
    capability::approve(token, &capability::Op::of(request), pin)
}

/// The CLI shuts down writing after its request, but still holds the read half for the reply.
/// A full close sets POLLHUP; POLLRDHUP alone is expected and is not cancellation.
pub(crate) fn caller_connected(stream: &UnixStream) -> bool {
    let mut poll = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: poll borrows a single initialized entry without blocking.
    unsafe { libc::poll(&mut poll, 1, 0) == 0 }
}

fn peer_is_owner(stream: &UnixStream) -> bool {
    let mut credentials = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt initializes the correctly sized ucred buffer on success.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            credentials.as_mut_ptr().cast(),
            &mut length,
        )
    };
    if result != 0 || length as usize != std::mem::size_of::<libc::ucred>() {
        return false;
    }
    // SAFETY: successful getsockopt above initialized the entire structure.
    unsafe { credentials.assume_init().uid == libc::getuid() }
}

fn read_request(stream: &mut UnixStream) -> Result<Value, String> {
    let mut bytes = Vec::with_capacity(1024);
    let mut chunk = [0; 1024];
    loop {
        let count = stream
            .read(&mut chunk)
            .map_err(|_| "request read failed".to_string())?;
        if count == 0 {
            return Err("request ended before newline".into());
        }
        let remaining = MAX_REQUEST_BYTES.saturating_sub(bytes.len());
        let consumed = count.min(remaining + 1);
        // At most one byte past the limit is consumed, so a newline found here is within it.
        if let Some(newline) = chunk[..consumed].iter().position(|byte| *byte == b'\n') {
            bytes.extend_from_slice(&chunk[..newline]);
            return serde_json::from_slice(&bytes).map_err(|_| "invalid request JSON".into());
        }
        bytes.extend_from_slice(&chunk[..consumed]);
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err("request exceeds size limit".into());
        }
    }
}

fn capabilities(stream: &UnixStream) -> Value {
    let mut commands = vec![
        "capabilities",
        "list",
        "close",
        "new",
        "open",
        "dialog",
        "dialog_reply",
        "url",
        "title",
        "snapshot",
        "snapshot_refs",
        "screenshot",
        "screenshot_element",
        "screenshot_annotated",
        "screenshot_full",
        "back",
        "forward",
        "reload",
        "count",
        "wait_state",
        "text",
        "value",
        "attr",
        "html",
        "eval",
        "click",
        "click_direct",
        "click_opened",
        "select",
        "check",
        "uncheck",
        "hover",
        "hover_direct",
        "scroll",
        "press",
        "press_modifiers",
        "fill",
        "type",
        "failed_requests",
        "downloads",
        "runtime_console",
        "runtime_exceptions",
        "attach",
    ];
    if CliCaller::authenticate(stream).is_ok() {
        commands.extend(["enpass_fill", "enpass_second_step"]);
    }
    json!(commands)
}

fn parse_request(request: &Value, session: String) -> Result<SharedRequest, String> {
    let object = request.as_object().ok_or("request must be a JSON object")?;
    let tab = object
        .get("tab")
        .and_then(Value::as_u64)
        .ok_or("tab must be an unsigned integer")?;
    let instance = match object.get("instance") {
        None => None,
        Some(Value::String(instance)) => Some(instance.clone()),
        Some(_) => return Err("instance must be a string".into()),
    };
    let name = object
        .get("command")
        .and_then(Value::as_str)
        .ok_or("command must be a string")?;
    let argument = || {
        object
            .get("argument")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| "command requires a string argument".to_string())
    };
    let command = match name {
        "list" => SharedCommand::List,
        "close" if argument()?.is_empty() => SharedCommand::Close,
        "failed_requests" if argument()?.is_empty() => SharedCommand::FailedRequests,
        "downloads" if argument()?.is_empty() => SharedCommand::Downloads,
        "runtime_console" if argument()?.is_empty() => SharedCommand::RuntimeConsole,
        "runtime_exceptions" if argument()?.is_empty() => SharedCommand::RuntimeExceptions,
        "attach" => SharedCommand::Attach(upload::parse(&argument()?)?),
        "enpass_fill" | "enpass_second_step" => {
            let argument = argument()?;
            if instance.as_deref().is_none_or(str::is_empty) {
                return Err(format!("{name} requires a Browser instance"));
            }
            parse_enpass_fill(&argument, name == "enpass_second_step")?
        }
        "url" => SharedCommand::Url,
        "title" => SharedCommand::Title,
        "snapshot" => parse_snapshot(&argument()?)?,
        "screenshot" => SharedCommand::Screenshot,
        "screenshot_element" => SharedCommand::ScreenshotElement(argument()?),
        "screenshot_annotated" if argument()?.is_empty() => SharedCommand::ScreenshotAnnotated,
        "screenshot_full" if argument()?.is_empty() => SharedCommand::ScreenshotFull,
        "back" => SharedCommand::Back,
        "forward" => SharedCommand::Forward,
        "reload" => SharedCommand::Reload,
        "count" => SharedCommand::Count(argument()?),
        "wait_state" => parse_wait(&argument()?)?,
        "text" => SharedCommand::Text(argument()?),
        "value" => SharedCommand::FieldValue(argument()?),
        "attr" => {
            let [target, name] = parse_selector_text(&argument()?)?;
            SharedCommand::Attr(target, name)
        }
        "html" => SharedCommand::Html(argument()?),
        "eval" => SharedCommand::Eval(argument()?),
        "click" => SharedCommand::Click(argument()?, PointerStyle::Hand),
        "click_direct" => SharedCommand::Click(argument()?, PointerStyle::Direct),
        "hover" => SharedCommand::Hover(argument()?, PointerStyle::Hand),
        "hover_direct" => SharedCommand::Hover(argument()?, PointerStyle::Direct),
        "check" | "uncheck" => SharedCommand::Check(argument()?, name == "check"),
        "select" => {
            #[derive(serde::Deserialize)]
            struct Selection {
                target: String,
                value: String,
            }
            let Selection { target, value } =
                serde_json::from_str(&argument()?).map_err(|_| "invalid argument")?;
            SharedCommand::Select(target, value)
        }
        "scroll" => {
            #[derive(serde::Deserialize)]
            struct Scroll {
                target: String,
                x: i32,
                y: i32,
            }
            let Scroll { target, x, y } =
                serde_json::from_str(&argument()?).map_err(|_| "invalid argument")?;
            SharedCommand::Scroll(target, x, y)
        }
        "press" => SharedCommand::Press(argument()?),
        "open" => SharedCommand::Open(argument()?),
        "new" => SharedCommand::New(argument()?),
        "dialog" | "dialog_reply" => SharedCommand::Dialog(parse_dialog_action(
            name,
            instance.as_deref(),
            &argument()?,
        )?),
        "fill" => {
            let [selector, text] = parse_selector_text(&argument()?)?;
            SharedCommand::Fill(selector, text)
        }
        "type" => {
            let [selector, text] = parse_selector_text(&argument()?)?;
            SharedCommand::Type(selector, text)
        }
        _ => return Err("unknown command".into()),
    };
    Ok(SharedRequest {
        tab,
        instance,
        session,
        command,
    })
}

#[path = "shared_cli_peer.rs"]
mod cli_peer;
pub(crate) use cli_peer::CliCaller;

fn parse_dialog_action(
    command: &str,
    instance: Option<&str>,
    argument: &str,
) -> Result<DialogAction, String> {
    if instance.is_none_or(str::is_empty) {
        return Err("dialog commands require a Browser instance".into());
    }
    if command == "dialog" {
        return if argument.is_empty() {
            Ok(DialogAction::Inspect)
        } else {
            Err("dialog requires an empty argument".into())
        };
    }
    let invalid_reply = "invalid dialog_reply argument";
    // Require a JSON object, not Serde's alternate sequence form for structs.
    if !argument.trim_start().starts_with('{') {
        return Err(invalid_reply.into());
    }
    let action = serde_json::from_str(argument).map_err(|_| invalid_reply)?;
    if matches!(&action, DialogAction::Answer { text, .. } if text.contains('\0')) {
        return Err(invalid_reply.into());
    }
    Ok(action)
}

fn parse_snapshot(argument: &str) -> Result<SharedCommand, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Options {
        scope: Option<String>,
        diff: bool,
        baseline: Option<bool>,
    }
    if argument.is_empty() {
        return Ok(SharedCommand::Snapshot {
            scope: String::new(),
            diff: false,
            baseline: true,
        });
    }
    let Options {
        scope,
        diff,
        baseline,
    } = serde_json::from_str(argument).map_err(|_| "invalid argument")?;
    if scope.as_deref().is_some_and(|s| s.trim().is_empty()) {
        return Err("invalid argument".into());
    }
    Ok(SharedCommand::Snapshot {
        scope: scope.unwrap_or_default(),
        diff,
        baseline: baseline.unwrap_or(true),
    })
}

fn parse_wait(argument: &str) -> Result<SharedCommand, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Condition {
        kind: String,
        target: String,
    }
    let Condition { kind, target } =
        serde_json::from_str(argument).map_err(|_| "invalid argument")?;
    let valid = match kind.as_str() {
        "visible" | "attached" | "ready" | "text" | "url" => !target.trim().is_empty(),
        "load" => matches!(target.as_str(), "interactive" | "complete"),
        _ => false,
    };
    if !valid {
        return Err("invalid argument".into());
    }
    Ok(SharedCommand::WaitState(target, kind))
}

fn parse_enpass_fill(argument: &str, second_step: bool) -> Result<SharedCommand, String> {
    let account: AgentAccount =
        serde_json::from_str(argument).map_err(|_| "invalid account request")?;
    let AgentAccount {
        origin, username, ..
    } = &account;
    if crate::enpass::origin_of(origin).as_deref() != Some(origin.as_str())
        || username.trim().is_empty()
        || username.len() > 320
        || username.chars().any(char::is_control)
    {
        return Err("invalid account request".into());
    }
    Ok(SharedCommand::EnpassFill {
        account,
        second_step,
        caller: None,
    })
}

#[cfg(test)]
#[test]
fn agent_fill_cancels_on_full_close_not_request_half_close() {
    let (client, server) = UnixStream::pair().unwrap();
    client.shutdown(std::net::Shutdown::Write).unwrap();
    assert!(caller_connected(&server));
    drop(client);
    assert!(!caller_connected(&server));
}

fn parse_selector_text(argument: &str) -> Result<[String; 2], String> {
    serde_json::from_str(argument)
        .map_err(|_| "command argument must be a JSON array of two strings".to_string())
}

struct PendingReply {
    receiver: mpsc::Receiver<Result<String, String>>,
    timeout: Duration,
}

impl PendingReply {
    fn wait(self) -> Result<String, String> {
        self.receiver
            .recv_timeout(self.timeout)
            .map_err(|_| "command dispatch timed out".to_string())?
    }
}

fn dispatch_command(
    request: SharedRequest,
    dispatch: &impl Fn(SharedRequest, SyncSender<Result<String, String>>) -> Result<(), String>,
) -> Result<PendingReply, String> {
    let timeout = match request.command {
        SharedCommand::EnpassFill { .. } => Duration::from_secs(66),
        SharedCommand::Click(..) | SharedCommand::Hover(..) => POINTER_TIMEOUT,
        _ => DISPATCH_TIMEOUT,
    };
    let (sender, receiver) = mpsc::sync_channel(1);
    dispatch(request, sender)?;
    Ok(PendingReply { receiver, timeout })
}

fn write_response(stream: &mut UnixStream, result: Result<String, String>) -> std::io::Result<()> {
    write_limited_response(stream, result, MAX_REPLY_BYTES)
}

fn write_limited_response(
    stream: &mut UnixStream,
    result: Result<String, String>,
    limit: usize,
) -> std::io::Result<()> {
    let response = match result {
        Ok(result) => {
            let encoded = serde_json::to_vec(&json!({"ok": true, "result": result}))?;
            if encoded.len() > limit {
                serde_json::to_vec(&json!({"ok": false, "error": "reply exceeds size limit"}))?
            } else {
                encoded
            }
        }
        Err(error) => {
            let encoded = serde_json::to_vec(&json!({"ok": false, "error": error}))?;
            if encoded.len() > MAX_REPLY_BYTES {
                serde_json::to_vec(
                    &json!({"ok": false, "error": "error reply exceeds size limit"}),
                )?
            } else {
                encoded
            }
        }
    };
    stream.write_all(&response)?;
    stream.write_all(b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn parse_request(request: &Value) -> Result<(u64, Option<String>, SharedCommand), String> {
        super::parse_request(request, "fixture-session".into())
            .map(|request| (request.tab, request.instance, request.command))
    }

    #[test]
    fn peer_ownership_accepts_the_same_user_and_fails_closed_without_credentials() {
        let (_client, server) = UnixStream::pair().unwrap();
        assert!(peer_is_owner(&server));
        // A descriptor that is not a socket has no peer credentials to check.
        let file = tempfile::tempfile().unwrap();
        let not_socket = UnixStream::from(std::os::fd::OwnedFd::from(file));
        assert!(!peer_is_owner(&not_socket));
    }

    #[test]
    fn dropping_an_idle_listener_wakes_it_without_a_client() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("idle.sock");
        let listener = listen_at(path.clone(), |_| panic!("unexpected connection")).unwrap();
        let (done, stopped) = std::sync::mpsc::channel();
        let cleanup = thread::spawn(move || {
            drop(listener);
            done.send(()).unwrap();
        });
        stopped.recv_timeout(Duration::from_secs(2)).unwrap();
        cleanup.join().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn serves_command_and_removes_socket_on_drop() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().unwrap();
        let _runtime = RuntimeDir::set(directory.path());
        let (signer, _config) = Signer::pinned(directory.path());
        let listener = listen(|request, reply| {
            assert_eq!(request.tab, 9);
            assert_eq!(request.instance, None);
            assert!(matches!(request.command, SharedCommand::Url));
            reply.send(Ok("https://example.test/".into())).unwrap();
            Ok(())
        })
        .unwrap();
        let path = listener.path.clone();
        assert_eq!(
            fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o7777,
            0o700
        );
        assert_eq!(fs::symlink_metadata(&path).unwrap().mode() & 0o7777, 0o600);
        let mut client = UnixStream::connect(&path).unwrap();
        client
            .write_all(&signer.line(json!({"tab":9,"command":"url"})))
            .unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&response).unwrap(),
            json!({"ok": true, "result": "https://example.test/"})
        );
        drop(listener);
        assert!(!path.exists());
    }

    #[test]
    fn forwards_request_tab_and_instance_and_rejects_unknown_commands() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().unwrap();
        let _runtime = RuntimeDir::set(directory.path());
        let (signer, _config) = Signer::pinned(directory.path());
        let listener = listen(|request, reply| {
            assert_eq!(request.tab, 8);
            assert_eq!(request.instance.as_deref(), Some("browser-2"));
            assert!(matches!(request.command, SharedCommand::Url));
            reply.send(Err("unknown tab".into())).unwrap();
            Ok(())
        })
        .unwrap();
        let mut client = UnixStream::connect(&listener.path).unwrap();
        client
            .write_all(&signer.line(json!({"tab":8,"instance":"browser-2","command":"url"})))
            .unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&response).unwrap(),
            json!({"ok": false, "error": "unknown tab"})
        );
        drop(listener);

        let listener =
            listen(|_request, _reply| panic!("unknown commands must not dispatch")).unwrap();
        let mut client = UnixStream::connect(&listener.path).unwrap();
        client
            .write_all(&signer.line(json!({"tab":9,"command":"unknown","argument":"1+1"})))
            .unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&response).unwrap()["ok"],
            false
        );
    }

    #[test]
    fn parses_fill_and_type_arguments_and_redacts_values() {
        let fill = json!({"tab": 9, "command": "fill", "argument": "[\"#search\",\"query\"]"});
        let (tab, instance, command) = parse_request(&fill).unwrap();
        assert_eq!(tab, 9);
        assert_eq!(instance, None);
        assert!(matches!(
            &command,
            SharedCommand::Fill(selector, text) if selector == "#search" && text == "query"
        ));
        assert!(!format!("{command:?}").contains("#search"));
        assert!(!format!("{command:?}").contains("query"));

        let kind = json!({"tab": 9, "command": "type", "argument": "[\"#search\",\"next\"]"});
        let (_, _, command) = parse_request(&kind).unwrap();
        assert!(matches!(
            &command,
            SharedCommand::Type(selector, text) if selector == "#search" && text == "next"
        ));
        assert!(!format!("{command:?}").contains("#search"));
        assert!(!format!("{command:?}").contains("next"));
        assert!(
            !format!("{:?}", SharedCommand::Text("page contents".into())).contains("page contents")
        );

        for argument in ["not-json", "[\"#search\"]", "[\"#search\",1]"] {
            let request = json!({"tab": 9, "command": "fill", "argument": argument});
            assert!(parse_request(&request).is_err());
        }

        let (tab, instance, command) =
            parse_request(&json!({"tab": 0, "instance": "session-a", "command": "list"})).unwrap();
        assert_eq!(tab, 0);
        assert_eq!(instance.as_deref(), Some("session-a"));
        assert!(matches!(command, SharedCommand::List));
        assert!(parse_request(&json!({"tab": 0, "instance": 1, "command": "list"})).is_err());
        assert!(parse_request(&json!({"tab": 9, "command": "email", "argument": "x"})).is_err());
    }

    #[test]
    fn close_accepts_only_an_empty_argument() {
        let mut request = json!({"tab":7,"instance":"fixture","command":"close","argument":""});
        assert!(matches!(
            parse_request(&request),
            Ok((7, Some(_), SharedCommand::Close))
        ));
        request["argument"] = json!("all");
        assert!(parse_request(&request).is_err());
    }

    #[test]
    fn rejects_non_unsigned_integer_tab_ids() {
        for tab in [json!(-1), json!(1.5), json!("9"), Value::Null] {
            let request = json!({"tab": tab, "command": "url"});
            assert_eq!(
                parse_request(&request).unwrap_err(),
                "tab must be an unsigned integer"
            );
        }
        assert_eq!(
            parse_request(&json!({"command": "url"})).unwrap_err(),
            "tab must be an unsigned integer"
        );
    }

    #[test]
    fn refuses_shared_tab_directory_with_unexpected_permissions() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().unwrap();
        let _runtime = RuntimeDir::set(directory.path());
        let socket_directory = directory.path().join(crate::APP_ID);
        fs::create_dir(&socket_directory).unwrap();
        fs::set_permissions(&socket_directory, fs::Permissions::from_mode(0o755)).unwrap();
        let result = listen(|_request, _reply| Ok(()));
        assert_eq!(
            result.err().unwrap().to_string(),
            "shared-tab directory does not have owner-only permissions"
        );
        assert_eq!(
            fs::symlink_metadata(socket_directory).unwrap().mode() & 0o777,
            0o755
        );
    }

    #[test]
    fn refuses_non_socket_entries() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().unwrap();
        let _runtime = RuntimeDir::set(directory.path());
        let socket_directory = directory.path().join(crate::APP_ID);
        prepare_private_directory(&socket_directory).unwrap();
        fs::write(socket_directory.join("shared-tab.sock"), "keep").unwrap();
        let result = listen(|_request, _reply| Ok(()));
        assert_eq!(
            result.err().unwrap().to_string(),
            "refusing to replace an untrusted shared-tab socket entry"
        );
        assert_eq!(
            fs::read(socket_directory.join("shared-tab.sock")).unwrap(),
            b"keep"
        );
    }

    #[test]
    fn rejects_missing_or_non_string_command_arguments() {
        for command in [
            "text",
            "click",
            "press",
            "open",
            "count",
            "fill",
            "type",
            "enpass_fill",
        ] {
            for request in [
                json!({"tab": 9, "command": command}),
                json!({"tab": 9, "command": command, "argument": 42}),
            ] {
                assert_eq!(
                    parse_request(&request).unwrap_err(),
                    "command requires a string argument"
                );
            }
        }
    }

    #[test]
    fn parses_queries_and_redacts_action_arguments() {
        for (name, expected) in [
            ("list", "List"),
            ("url", "Url"),
            ("title", "Title"),
            ("screenshot", "Screenshot"),
            ("back", "Back"),
            ("forward", "Forward"),
            ("reload", "Reload"),
        ] {
            let (_, _, command) = parse_request(&json!({"tab": 3, "command": name})).unwrap();
            assert_eq!(format!("{command:?}"), expected);
        }
        let (_, _, snapshot) =
            parse_request(&json!({"tab":3,"command":"snapshot","argument":""})).unwrap();
        assert_eq!(format!("{snapshot:?}"), "Snapshot");
        let argument = "private fixture";
        for (name, expected) in [
            ("text", "Text"),
            ("eval", "Eval"),
            ("click", "Click"),
            ("click_direct", "Click"),
            ("press", "Press"),
            ("open", "Open"),
            ("new", "New"),
            ("count", "Count"),
        ] {
            let (_, _, command) =
                parse_request(&json!({"tab": 3, "command": name, "argument": argument})).unwrap();
            let value = match &command {
                SharedCommand::Text(value)
                | SharedCommand::Eval(value)
                | SharedCommand::Click(value, _)
                | SharedCommand::Press(value)
                | SharedCommand::Open(value)
                | SharedCommand::Count(value) => value,
                SharedCommand::New(value) => value,
                other => panic!("unexpected command: {other:?}"),
            };
            assert_eq!(value, argument);
            assert_eq!(
                format!("{command:?}"),
                format!("{expected}(\"<redacted>\")")
            );
        }
    }

    #[test]
    fn parses_field_reads_and_full_screenshot() {
        let parse = |command: &str, argument: &str| {
            parse_request(&json!({"tab": 3, "command": command, "argument": argument}))
                .map(|(_, _, command)| command)
        };
        assert!(
            matches!(parse("value", "#a").unwrap(), SharedCommand::FieldValue(target) if target == "#a")
        );
        assert!(
            matches!(parse("html", "#a").unwrap(), SharedCommand::Html(target) if target == "#a")
        );
        let attribute = parse("attr", r##"["#a","href"]"##).unwrap();
        assert_eq!(format!("{attribute:?}"), "Attr(<redacted>)");
        assert!(
            matches!(attribute, SharedCommand::Attr(target, name) if target == "#a" && name == "href")
        );
        assert!(parse("attr", "#a").is_err());
        assert!(matches!(
            parse("screenshot_full", "").unwrap(),
            SharedCommand::ScreenshotFull
        ));
        assert!(parse("screenshot_full", "#a").is_err());
    }

    fn dialog_request(command: &str, argument: &str) -> Value {
        json!({"tab": 3, "instance": "browser-2", "command": command, "argument": argument})
    }

    #[test]
    fn parses_dialog_inspect_and_replies_and_redacts_debug() {
        let (_, _, inspect) = parse_request(&dialog_request("dialog", "")).unwrap();
        assert!(matches!(
            inspect,
            SharedCommand::Dialog(DialogAction::Inspect)
        ));
        for (name, expected_text) in [
            ("accept", None),
            ("dismiss", None),
            ("answer", Some("private-text")),
        ] {
            let mut argument = json!({"action": name, "id": "private-id"});
            if let Some(text) = expected_text {
                argument["text"] = json!(text);
            }
            let request = dialog_request("dialog_reply", &argument.to_string());
            let (_, _, command) = parse_request(&request).unwrap();
            assert_eq!(format!("{command:?}"), "Dialog(<redacted>)");
            let SharedCommand::Dialog(action) = command else {
                panic!("expected dialog reply");
            };
            assert!(!format!("{action:?}").contains("private-"));
            let (action_name, id, text) = match action {
                DialogAction::Accept { id } => ("accept", id, None),
                DialogAction::Dismiss { id } => ("dismiss", id, None),
                DialogAction::Answer { id, text } => ("answer", id, Some(text)),
                DialogAction::Inspect => panic!("expected dialog reply"),
            };
            assert_eq!(
                (action_name, id.as_str(), text.as_deref()),
                (name, "private-id", expected_text)
            );
        }
    }

    #[test]
    fn rejects_invalid_dialog_arguments_and_missing_instances() {
        let valid_reply = r#"{"action":"dismiss","id":"dialog-id"}"#;
        for (name, argument) in [("dialog", ""), ("dialog_reply", valid_reply)] {
            let mut request = dialog_request(name, argument);
            request["instance"] = json!("");
            assert!(parse_request(&request).is_err());
            request.as_object_mut().unwrap().remove("instance");
            assert!(parse_request(&request).is_err());
            request = dialog_request(name, argument);
            request["argument"] = json!({});
            assert!(parse_request(&request).is_err());
        }
        assert!(parse_request(&dialog_request("dialog", " ")).is_err());
        for invalid in [
            "",
            r#"["accept","id"]"#,
            r#"{"action":"inspect","id":"id"}"#,
            r#"{"action":"accept"}"#,
            r#"{"action":"dismiss","id":1}"#,
            r#"{"action":"accept","id":"id","text":null}"#,
            r#"{"action":"dismiss","id":"id","extra":true}"#,
            r#"{"action":"answer","id":"id"}"#,
            r#"{"action":"answer","id":"id","text":1}"#,
            r#"{"action":"answer","id":"id","text":"value\u0000"}"#,
        ] {
            assert!(parse_request(&dialog_request("dialog_reply", invalid)).is_err());
        }
    }

    const ACCOUNT_ORIGIN: &str = "https://example.test";
    const ACCOUNT_USERNAME: &str = "alice";

    fn account_request(origin: &str, username: &str) -> Value {
        json!({
            "tab": 3,
            "instance": "11111111-1111-4111-8111-111111111111",
            "command": "enpass_fill",
            "argument": account_argument(origin, username),
        })
    }

    fn account_argument(origin: &str, username: &str) -> String {
        json!({"origin": origin, "username": username}).to_string()
    }

    #[test]
    fn rejects_invalid_account_origins_and_usernames() {
        for origin in [
            "https://example.test/path",
            "http://example.test",
            "not a URL",
        ] {
            assert_eq!(
                parse_request(&account_request(origin, "alice")).unwrap_err(),
                "invalid account request"
            );
        }
        for username in ["  ", "alice\nexample", &"a".repeat(321)] {
            assert_eq!(
                parse_request(&account_request("https://example.test", username)).unwrap_err(),
                "invalid account request"
            );
        }
    }

    #[test]
    fn rejects_malformed_account_arguments() {
        for argument in [
            "not JSON",
            r#"{"origin":"https://example.test"}"#,
            r#"{"origin":"https://example.test","username":"alice","extra":true}"#,
        ] {
            let mut request = account_request(ACCOUNT_ORIGIN, ACCOUNT_USERNAME);
            request["argument"] = json!(argument);
            assert_eq!(
                parse_request(&request).unwrap_err(),
                "invalid account request"
            );
        }
    }

    #[test]
    fn accepts_account_at_username_limit_and_redacts_identity() {
        let origin = "https://example.test";
        let username = "a".repeat(320);
        let (_, _, command) = parse_request(&account_request(origin, &username)).unwrap();
        assert!(matches!(
            &command,
            SharedCommand::EnpassFill {
                account: super::AgentAccount { origin: actual_origin, username: actual_username, item: None },
                second_step: false,
                caller: None,
            } if actual_origin == origin && actual_username == &username
        ));
        assert_eq!(format!("{command:?}"), "EnpassFill(<redacted>)");
    }

    #[test]
    fn accepts_signed_enpass_second_step() {
        let signer = Signer::new();
        let mut request = account_request(ACCOUNT_ORIGIN, ACCOUNT_USERNAME);
        request["command"] = json!("enpass_second_step");
        request["capability"] = json!(signer.token(&request));
        let session = authorize(&request, Some(&signer.pin)).unwrap();
        let request = super::parse_request(&request, session).unwrap();
        assert_eq!(request.session, "s1");
        assert!(matches!(
            request.command,
            SharedCommand::EnpassFill {
                account: super::AgentAccount { origin, username, item: None },
                second_step: true,
                caller: None,
            } if origin == ACCOUNT_ORIGIN && username == ACCOUNT_USERNAME
        ));
    }

    fn rejected_request_response(request: &[u8]) -> Value {
        response_with_pin(request, None)
    }

    fn response_with_pin(request: &[u8], pin: Option<pin::Pin>) -> Value {
        response_with_dispatch(request, pin, |_, _| panic!("request must not dispatch"))
    }

    fn response_with_dispatch(
        request: &[u8],
        pin: Option<pin::Pin>,
        dispatch: impl Fn(SharedRequest, SyncSender<Result<String, String>>) -> Result<(), String>
        + Send
        + Sync
        + 'static,
    ) -> Value {
        let (mut client, server) = UnixStream::pair().unwrap();
        client.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
        client.write_all(request).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        handle_connection(server, pin, &Arc::new(dispatch));
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        serde_json::from_str(&response).unwrap()
    }

    struct Signer {
        key: openssl::pkey::PKey<openssl::pkey::Private>,
        pin: pin::Pin,
    }

    impl Signer {
        fn new() -> Self {
            capability::initialize();
            let (key, pin) = capability::tests::signer();
            Self { key, pin }
        }

        /// Saves the pin in a private config home; the caller holds ENV_LOCK.
        fn pinned(directory: &Path) -> (Self, EnvVar) {
            let signer = Self::new();
            let config = EnvVar::set("XDG_CONFIG_HOME", &directory.join("config"));
            pin::save_to(&pin::pin_path(), &signer.pin).unwrap();
            (signer, config)
        }

        fn token(&self, request: &Value) -> String {
            let op = json!(capability::Op::of(request));
            capability::tests::issue(&self.key, &op)
        }

        fn line(&self, mut request: Value) -> Vec<u8> {
            request["capability"] = json!(self.token(&request));
            let mut line = serde_json::to_vec(&request).unwrap();
            line.push(b'\n');
            line
        }
    }

    fn line(request: &Value) -> Vec<u8> {
        let mut line = serde_json::to_vec(request).unwrap();
        line.push(b'\n');
        line
    }

    #[test]
    fn every_command_needs_a_fresh_capability_for_its_exact_fields() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let _state = EnvVar::set("XDG_STATE_HOME", dir.path());
        let signer = Signer::new();
        let pin = || Some(signer.pin.clone());
        let capabilities = json!({"tab":0,"command":"capabilities","argument":""});
        let reply = response_with_pin(&signer.line(capabilities.clone()), pin());
        let commands: Vec<String> =
            serde_json::from_str(reply["result"].as_str().unwrap()).unwrap();
        for advertised in ["attach", "dialog", "dialog_reply"] {
            assert!(commands.iter().any(|name| name == advertised));
        }
        assert!(!commands.iter().any(|name| name == "pick_files"));

        let url = json!({"tab":1,"command":"url"});
        for (request, pin, error) in [
            (line(&capabilities), None, "unavailable"),
            (signer.line(url.clone()), None, "unavailable"),
            (line(&url), pin(), "capability required"),
            (
                line(&json!({"tab":1,"command":"url","capability":"x"})),
                pin(),
                "invalid capability format",
            ),
        ] {
            assert_eq!(response_with_pin(&request, pin)["error"], error);
        }

        let mut changed = url.clone();
        changed["capability"] = json!(signer.token(&json!({"tab":2,"command":"url"})));
        assert_eq!(
            response_with_pin(&line(&changed), pin())["error"],
            "operation mismatch"
        );
        let mut argument = json!({"tab":1,"command":"open","argument":"https://a.test/"});
        argument["capability"] =
            json!(signer.token(&json!({"tab":1,"command":"open","argument":"https://b.test/"})));
        assert_eq!(
            response_with_pin(&line(&argument), pin())["error"],
            "operation mismatch"
        );

        let mut replay = capabilities.clone();
        replay["capability"] = json!(signer.token(&capabilities));
        assert_eq!(response_with_pin(&line(&replay), pin())["ok"], true);
        assert_eq!(
            response_with_pin(&line(&replay), pin())["error"],
            "capability nonce already used"
        );
        let other = Signer::new();
        assert_eq!(
            response_with_pin(&other.line(url), pin())["error"],
            "invalid signature for pinned Pi server"
        );
    }

    #[test]
    fn every_command_uses_only_the_claimed_session() {
        let signer = Signer::new();
        for (name, argument) in [
            ("list", ""),
            ("url", ""),
            ("close", ""),
            ("new", ""),
            ("dialog", ""),
            ("dialog_reply", r#"{"action":"accept","id":"dialog-id"}"#),
        ] {
            let mut request = dialog_request(name, argument);
            request["session"] = json!("untrusted-session");
            let response = response_with_dispatch(
                &signer.line(request),
                Some(signer.pin.clone()),
                |request, reply| {
                    assert_eq!(request.tab, 3);
                    assert_eq!(request.instance.as_deref(), Some("browser-2"));
                    reply.send(Ok(request.session)).unwrap();
                    Ok(())
                },
            );
            assert_eq!(response, json!({"ok":true,"result":"s1"}));
        }
    }

    #[test]
    fn signed_dialog_reply_rejects_changes_to_the_destination_or_reply() {
        let signer = Signer::new();
        let request = dialog_request(
            "dialog_reply",
            r#"{"action":"answer","id":"id","text":"one"}"#,
        );
        for (field, value) in [
            ("command", json!("dialog")),
            ("tab", json!(4)),
            ("instance", json!("browser-3")),
            (
                "argument",
                json!(r#"{"action":"answer","id":"id","text":"two"}"#),
            ),
        ] {
            let mut mutated = request.clone();
            mutated["capability"] = json!(signer.token(&request));
            mutated[field] = value;
            let response = response_with_pin(&line(&mutated), Some(signer.pin.clone()));
            assert_eq!(response["error"], "operation mismatch");
        }
    }

    #[test]
    fn signed_attach_reads_files_before_dispatch() {
        let signer = Signer::new();
        let missing = json!({"target":"#f","files":["/nonexistent/browser-attach"]}).to_string();
        let request = json!({"tab":1,"command":"attach","argument":missing});
        assert_eq!(
            response_with_pin(&signer.line(request), Some(signer.pin.clone()))["error"],
            "file unavailable"
        );
    }

    #[test]
    fn rejects_unterminated_and_oversized_requests_before_dispatch() {
        assert_eq!(
            rejected_request_response(br#"{"tab":3,"command":"url"}"#),
            json!({"ok": false, "error": "request ended before newline"})
        );
        let mut request = vec![b' '; MAX_REQUEST_BYTES + 1];
        request.push(b'\n');
        assert_eq!(
            rejected_request_response(&request),
            json!({"ok": false, "error": "request exceeds size limit"})
        );
    }

    #[test]
    fn accepts_request_at_exact_byte_limit() {
        let mut request = br#"{"tab":3,"command":"url"}"#.to_vec();
        request.resize(MAX_REQUEST_BYTES, b' ');
        request.push(b'\n');
        let (mut client, mut server) = UnixStream::pair().unwrap();
        client.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
        client.write_all(&request).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(
            read_request(&mut server).unwrap(),
            json!({"tab": 3, "command": "url"})
        );
    }

    #[test]
    fn reports_socket_read_failure() {
        let (_client, mut server) = UnixStream::pair().unwrap();
        server.set_nonblocking(true).unwrap();
        assert_eq!(
            read_request(&mut server).unwrap_err(),
            "request read failed"
        );
    }

    fn assert_account_instance_required(request: Value) {
        let signer = Signer::new();
        assert_eq!(
            response_with_pin(&signer.line(request), Some(signer.pin)),
            json!({"ok": false, "error": "enpass_fill requires a Browser instance"})
        );
    }

    #[test]
    fn rejects_signed_enpass_fill_without_instance() {
        let mut request = account_request(ACCOUNT_ORIGIN, ACCOUNT_USERNAME);
        request.as_object_mut().unwrap().remove("instance");
        assert_account_instance_required(request);
    }

    #[test]
    fn rejects_signed_enpass_fill_with_empty_instance() {
        let mut request = account_request(ACCOUNT_ORIGIN, ACCOUNT_USERNAME);
        request["instance"] = json!("");
        assert_account_instance_required(request);
    }

    fn assert_account_capability_mismatch(field: &str, replacement: Value) {
        let signer = Signer::new();
        let mut request = account_request(ACCOUNT_ORIGIN, ACCOUNT_USERNAME);
        request["capability"] = json!(signer.token(&request));
        request[field] = replacement;
        assert_eq!(
            response_with_pin(&line(&request), Some(signer.pin)),
            json!({"ok": false, "error": "operation mismatch"})
        );
    }

    #[test]
    fn rejects_enpass_fill_capability_with_mutated_operation() {
        assert_account_capability_mismatch("command", json!("url"));
    }

    #[test]
    fn rejects_enpass_fill_capability_for_enpass_second_step() {
        assert_account_capability_mismatch("command", json!("enpass_second_step"));
    }

    #[test]
    fn rejects_enpass_fill_capability_with_mutated_tab() {
        assert_account_capability_mismatch("tab", json!(4));
    }

    #[test]
    fn rejects_enpass_fill_capability_with_mutated_instance() {
        assert_account_capability_mismatch(
            "instance",
            json!("22222222-2222-4222-8222-222222222222"),
        );
    }

    #[test]
    fn rejects_enpass_fill_capability_with_mutated_account() {
        assert_account_capability_mismatch(
            "argument",
            json!(account_argument(ACCOUNT_ORIGIN, "bob")),
        );
    }

    #[test]
    fn enpass_item_is_signed_and_must_be_a_uuid() {
        let item = "11111111-1111-4111-8111-111111111111";
        let argument = |item: Value| {
            json!({"origin": ACCOUNT_ORIGIN, "username": ACCOUNT_USERNAME, "item": item})
                .to_string()
        };
        assert_account_capability_mismatch("argument", json!(argument(json!(item))));
        let mut request = account_request(ACCOUNT_ORIGIN, ACCOUNT_USERNAME);
        for invalid in [
            json!(null),
            json!(""),
            json!("name"),
            json!(format!("{item}\0")),
        ] {
            request["argument"] = json!(argument(invalid));
            assert_eq!(
                parse_request(&request).unwrap_err(),
                "invalid account request"
            );
        }
        request["argument"] = json!(argument(json!(item)));
        for name in ["enpass_fill", "enpass_second_step"] {
            request["command"] = json!(name);
            let (_, _, command) = parse_request(&request).unwrap();
            assert!(
                matches!(&command, SharedCommand::EnpassFill { account, .. } if account.item.as_deref() == Some(item))
            );
            assert_eq!(format!("{command:?}"), "EnpassFill(<redacted>)");
        }
    }

    #[test]
    fn rejects_enpass_fill_capability_with_mutated_origin() {
        assert_account_capability_mismatch(
            "argument",
            json!(account_argument(
                "https://other.example.test",
                ACCOUNT_USERNAME
            )),
        );
    }

    #[test]
    fn denies_account_request_without_an_enpass_verifier() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let _state = EnvVar::set("XDG_STATE_HOME", dir.path());
        let signer = Signer::new();
        for command in ["enpass_fill", "enpass_second_step"] {
            let mut request = account_request(ACCOUNT_ORIGIN, ACCOUNT_USERNAME);
            request["command"] = json!(command);
            assert_eq!(
                response_with_pin(&signer.line(request), Some(signer.pin.clone())),
                json!({"ok": false, "error": "unavailable: no_connection"})
            );
        }
    }

    #[test]
    fn delivers_replies_at_exact_size_limit() {
        // Both envelopes, `{"ok":true,"result":""}` and `{"error":"","ok":false}`, are 23 bytes.
        let text = "a".repeat(MAX_REPLY_BYTES - 23);
        for (result, expected) in [
            (Ok(text.clone()), json!({"ok": true, "result": text})),
            (Err(text.clone()), json!({"ok": false, "error": text})),
        ] {
            let (client, mut server) = UnixStream::pair().unwrap();
            server.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
            // A 1 MiB reply exceeds the socket buffer, so read while writing.
            let reader = std::thread::spawn(move || {
                let mut response = String::new();
                BufReader::new(client)
                    .read_to_string(&mut response)
                    .unwrap();
                response
            });
            write_response(&mut server, result).unwrap();
            drop(server);
            let response = reader.join().unwrap();
            assert_eq!(response.len(), MAX_REPLY_BYTES + 1);
            assert_eq!(serde_json::from_str::<Value>(&response).unwrap(), expected);
        }
    }

    #[test]
    fn screenshot_limit_only_expands_success() {
        let text = "a".repeat(MAX_REPLY_BYTES);
        for (result, expected) in [
            (Ok(text.clone()), json!({"ok":true,"result":text})),
            (
                Err(text.clone()),
                json!({"ok":false,"error":"error reply exceeds size limit"}),
            ),
        ] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            let writer = std::thread::spawn(move || {
                write_limited_response(&mut server, result, MAX_SCREENSHOT_BYTES)
            });
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            writer.join().unwrap().unwrap();
            assert_eq!(serde_json::from_str::<Value>(&response).unwrap(), expected);
        }
    }

    #[test]
    fn bounds_success_and_error_replies() {
        for (result, expected) in [
            (Ok("a".repeat(MAX_REPLY_BYTES)), "reply exceeds size limit"),
            (
                Err("a".repeat(MAX_REPLY_BYTES)),
                "error reply exceeds size limit",
            ),
        ] {
            let (client, mut server) = UnixStream::pair().unwrap();
            server.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
            write_response(&mut server, result).unwrap();
            drop(server);
            let mut response = String::new();
            BufReader::new(client)
                .read_to_string(&mut response)
                .unwrap();
            assert!(response.ends_with('\n'));
            assert_eq!(
                serde_json::from_str::<Value>(&response).unwrap(),
                json!({"ok": false, "error": expected})
            );
        }
    }

    #[test]
    fn rejects_missing_empty_and_relative_runtime_paths() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _unset = RuntimeDir::replace(None);
        assert_eq!(
            socket_path().unwrap_err().to_string(),
            "XDG_RUNTIME_DIR is not set"
        );
        for (path, expected) in [
            ("", "XDG_RUNTIME_DIR is empty"),
            ("relative", "XDG_RUNTIME_DIR must be absolute"),
        ] {
            let _runtime = RuntimeDir::replace(Some(Path::new(path)));
            assert_eq!(socket_path().unwrap_err().to_string(), expected);
        }
        assert!(std::env::var_os("XDG_RUNTIME_DIR").is_none());
    }

    #[test]
    fn rejects_untrusted_runtime_directory() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let _runtime = RuntimeDir::replace(Some(directory.path()));
        let message = socket_path().unwrap_err().to_string();
        assert_eq!(
            message,
            format!(
                "XDG_RUNTIME_DIR is not a trusted private directory (uid {}, mode 0o755)",
                unsafe { libc::getuid() }
            )
        );
        assert_eq!(
            fs::metadata(directory.path()).unwrap().mode() & 0o777,
            0o755
        );
    }

    #[test]
    fn private_directories_need_exactly_owner_only_permissions() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().unwrap();
        let socket_directory = directory.path().join(crate::APP_ID);
        fs::create_dir(&socket_directory).unwrap();
        // A sticky or read-only owner directory has no group or other bits but is still refused.
        for mode in [0o1700, 0o500] {
            fs::set_permissions(&socket_directory, fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(
                prepare_private_directory(&socket_directory)
                    .unwrap_err()
                    .to_string(),
                "shared-tab directory does not have owner-only permissions"
            );
        }
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o1700)).unwrap();
        let _runtime = RuntimeDir::replace(Some(directory.path()));
        assert!(socket_path().is_err());
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn drop_cleanup_leaves_a_socket_that_replaced_ours() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shared-tab.sock");
        drop(UnixListener::bind(&path).unwrap());
        let ours = fs::symlink_metadata(&path).unwrap();
        // Keep our inode in use so the replacement cannot reuse its number.
        fs::rename(&path, directory.path().join("ours.sock")).unwrap();
        let _replacement = UnixListener::bind(&path).unwrap();
        remove_owned_socket(&path, (ours.dev(), ours.ino()));
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
    }

    #[test]
    fn refuses_symlink_directory_and_socket_entries() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target");
        prepare_private_directory(&target).unwrap();
        let link = directory.path().join("link");
        symlink(&target, &link).unwrap();
        assert_eq!(
            prepare_private_directory(&link).unwrap_err().to_string(),
            "shared-tab directory is not a real directory"
        );
        assert_eq!(fs::read_link(&link).unwrap(), target);

        let socket = target.join("socket");
        drop(UnixListener::bind(&socket).unwrap());
        let socket_link = directory.path().join("socket-link");
        symlink(&socket, &socket_link).unwrap();
        assert_eq!(
            remove_stale_socket(&socket_link).unwrap_err().to_string(),
            "refusing to replace an untrusted shared-tab socket entry"
        );
        assert_eq!(fs::read_link(socket_link).unwrap(), socket);
        assert!(
            fs::symlink_metadata(socket)
                .unwrap()
                .file_type()
                .is_socket()
        );
    }

    #[test]
    fn rejects_symlink_runtime_directory() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("private");
        prepare_private_directory(&target).unwrap();
        let link = directory.path().join("runtime");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let _runtime = RuntimeDir::replace(Some(&link));
        assert!(
            socket_path()
                .unwrap_err()
                .to_string()
                .starts_with("XDG_RUNTIME_DIR is not a trusted private directory")
        );
        assert_eq!(fs::read_link(link).unwrap(), target);
    }

    #[test]
    fn rejects_private_regular_file_as_runtime_directory() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::set_permissions(file.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let _runtime = RuntimeDir::replace(Some(file.path()));
        assert_eq!(
            socket_path().unwrap_err().to_string(),
            format!(
                "XDG_RUNTIME_DIR is not a trusted private directory (uid {}, mode 0o700)",
                unsafe { libc::getuid() }
            )
        );
    }

    #[test]
    fn reports_path_inspection_errors_without_creating_entries() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path().join("child");
        assert_eq!(
            prepare_private_directory(&path).unwrap_err().to_string(),
            "inspect shared-tab directory"
        );
        assert_eq!(
            remove_stale_socket(&path).unwrap_err().to_string(),
            "inspect existing shared-tab socket"
        );
        assert!(file.path().is_file());
    }

    #[test]
    fn preserves_active_socket_but_removes_stale_socket() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("socket");
        let listener = UnixListener::bind(&path).unwrap();
        assert_eq!(
            remove_stale_socket(&path).unwrap_err().to_string(),
            "shared-tab socket already has a listener"
        );
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
        drop(listener);
        remove_stale_socket(&path).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn does_not_remove_socket_when_connection_is_denied() {
        if unsafe { libc::geteuid() } == 0 {
            return; // Root can ignore filesystem permissions.
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("socket");
        let _listener = UnixListener::bind(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            remove_stale_socket(&path).unwrap_err().to_string(),
            "check existing shared-tab socket"
        );
        let metadata = fs::symlink_metadata(&path).unwrap();
        assert!(metadata.file_type().is_socket());
        assert_eq!(metadata.mode() & 0o7777, 0);
    }

    #[test]
    fn reports_dispatch_timeout_when_no_reply_arrives() {
        let pending = std::sync::Mutex::new(None);
        let request =
            super::parse_request(&json!({"tab": 3, "command": "url"}), "s1".into()).unwrap();
        let result = dispatch_command(request, &|_, reply| {
            *pending.lock().unwrap() = Some(reply);
            Ok(())
        });
        assert_eq!(
            result.and_then(PendingReply::wait).unwrap_err(),
            "command dispatch timed out"
        );
    }

    #[test]
    fn account_dispatch_waits_longer_than_ordinary_dispatch() {
        let request = account_request(ACCOUNT_ORIGIN, ACCOUNT_USERNAME);
        let request = super::parse_request(&request, "s1".into()).unwrap();
        let result = thread::scope(|scope| {
            dispatch_command(request, &|_, reply| {
                scope.spawn(move || {
                    thread::sleep(DISPATCH_TIMEOUT + Duration::from_secs(1));
                    reply
                        .send(Ok("done".into()))
                        .expect("account reply receiver closed too early");
                });
                Ok(())
            })
            .and_then(PendingReply::wait)
        });
        assert_eq!(result.unwrap(), "done");
    }

    #[test]
    fn a_waiting_command_does_not_hold_the_next_caller() {
        let signer = Signer::new();
        let (keep, kept) = mpsc::channel();
        let dispatch = Arc::new(
            move |request: SharedRequest, reply: SyncSender<Result<String, String>>| {
                match request.command {
                    SharedCommand::Click(..) => keep.send(reply).unwrap(),
                    _ => reply.send(Ok("title".into())).unwrap(),
                }
                Ok(())
            },
        );
        let send = |command: &str| {
            let (mut client, server) = UnixStream::pair().unwrap();
            let request = json!({"tab": 3, "command": command, "argument": "#go"});
            client.write_all(&signer.line(request)).unwrap();
            handle_connection(server, Some(signer.pin.clone()), &dispatch);
            BufReader::new(client)
        };
        let read = |mut client: BufReader<UnixStream>| {
            let mut line = String::new();
            client.read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()["result"].clone()
        };
        let click = send("click");
        assert_eq!(read(send("title")), "title");
        kept.recv().unwrap().send(Ok("clicked".into())).unwrap();
        assert_eq!(read(click), "clicked");
    }

    struct EnvVar {
        name: &'static str,
        previous: Option<std::ffi::OsString>,
    }

    impl EnvVar {
        fn set(name: &'static str, path: &Path) -> Self {
            Self::replace(name, Some(path))
        }

        fn replace(name: &'static str, path: Option<&Path>) -> Self {
            let previous = std::env::var_os(name);
            // Tests run serially in this module to keep process-global variables isolated.
            match path {
                Some(path) => unsafe { std::env::set_var(name, path) },
                None => unsafe { std::env::remove_var(name) },
            }
            Self { name, previous }
        }
    }

    impl Drop for EnvVar {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(value) => unsafe { std::env::set_var(self.name, value) },
                None => unsafe { std::env::remove_var(self.name) },
            }
        }
    }

    struct RuntimeDir;

    impl RuntimeDir {
        fn set(path: &Path) -> EnvVar {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
            EnvVar::set("XDG_RUNTIME_DIR", path)
        }

        fn replace(path: Option<&Path>) -> EnvVar {
            EnvVar::replace("XDG_RUNTIME_DIR", path)
        }
    }
}
