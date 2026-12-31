//! A connection to this same-UID socket requests one read-only process snapshot.
use super::{
    MAX_REPLY_BYTES, SharedListener, listen_at, peer_is_owner, prepare_private_directory,
    socket_path, write_response,
};
use anyhow::{Context, Result, bail, ensure};
use futures::{StreamExt as _, channel::mpsc};
use gpui_kit::App;
use std::io::{self, BufRead, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread;
use std::time::Duration;

type Reply = SyncSender<Result<String, String>>;

const DISPATCH_TIMEOUT: Duration = Duration::from_secs(3);
const IO_TIMEOUT: Duration = Duration::from_secs(1);
const CLIENT_TIMEOUT: Duration = Duration::from_secs(4);

fn processes_socket_path() -> Result<PathBuf> {
    Ok(socket_path()?.with_file_name("processes.sock"))
}

pub(crate) fn listen(cx: &mut App) -> Result<SharedListener> {
    let path = processes_socket_path()?;
    prepare_private_directory(path.parent().context("missing browser runtime directory")?)?;
    let (sender, mut receiver) = mpsc::unbounded();
    let listener = listen_at(path, move |stream| {
        let result = serve_snapshot(stream, |reply| {
            sender
                .unbounded_send(reply)
                .map_err(|_| "browser closed".to_owned())
        });
        if let Err(error) = result {
            log::debug!("processes socket: {error:#}");
        }
    })?;
    cx.spawn(async move |cx| {
        while let Some(reply) = receiver.next().await {
            cx.update(|cx| dispatch_snapshot(cx, reply));
        }
    })
    .detach();
    Ok(listener)
}

fn dispatch_snapshot(cx: &App, reply: Reply) {
    if let Err(error) = crate::browser_app::request_processes(cx, reply.clone()) {
        let _ = reply.try_send(Err(error));
    }
}

fn serve_snapshot(
    mut stream: UnixStream,
    dispatch: impl FnOnce(Reply) -> Result<(), String>,
) -> Result<()> {
    ensure!(
        peer_is_owner(&stream),
        "unexpected processes socket client owner"
    );
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let (reply, snapshot) = sync_channel(1);
    let result = dispatch(reply).and_then(|()| {
        snapshot
            .recv_timeout(DISPATCH_TIMEOUT)
            .map_err(|error| format!("processes dispatch failed: {error}"))?
    });
    write_response(&mut stream, result).context("write processes socket reply")
}

pub(crate) fn print_snapshot() -> Result<()> {
    // A full Unix socket backlog can block connect. Bound the entire CLI request, not just reads.
    let (reply, snapshot) = sync_channel(1);
    thread::Builder::new()
        .name("processes-client".into())
        .spawn(move || {
            let _ = reply.send(fetch_snapshot());
        })
        .context("start processes socket client")?;
    let snapshot = snapshot
        .recv_timeout(CLIENT_TIMEOUT)
        .map_err(|error| anyhow::anyhow!("wait for processes socket reply: {error}"))??;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{snapshot}").context("write processes snapshot to stdout")?;
    stdout.flush().context("flush processes snapshot to stdout")
}

fn fetch_snapshot() -> Result<String> {
    let path = processes_socket_path()?;
    let stream = UnixStream::connect(&path).with_context(|| {
        format!(
            "cannot connect to processes socket at {}; check that the browser is running",
            path.display()
        )
    })?;
    ensure!(
        peer_is_owner(&stream),
        "unexpected processes socket server owner"
    );
    stream.set_read_timeout(Some(CLIENT_TIMEOUT))?;
    read_snapshot(stream)
}

#[derive(serde::Deserialize)]
struct SnapshotReply {
    ok: bool,
    result: Option<String>,
    error: Option<String>,
}

fn read_snapshot(stream: UnixStream) -> Result<String> {
    let mut bytes = Vec::new();
    // Allow the framing newline and one extra byte to detect an oversized reply.
    BufReader::new(stream.take((MAX_REPLY_BYTES + 2) as u64))
        .read_until(b'\n', &mut bytes)
        .context("read processes socket reply")?;
    ensure!(
        bytes.len() <= MAX_REPLY_BYTES + 1,
        "processes reply exceeds size limit"
    );
    ensure!(bytes.ends_with(b"\n"), "incomplete processes socket reply");
    let reply: SnapshotReply =
        serde_json::from_slice(&bytes).context("invalid processes socket reply")?;
    if !reply.ok {
        let error = reply.error.context("missing processes socket error")?;
        bail!("processes snapshot failed: {error}");
    }
    let snapshot = reply.result.context("missing processes socket snapshot")?;
    serde_json::from_str::<Vec<serde_json::Value>>(&snapshot)
        .context("expected a processes snapshot JSON array")?;
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_the_process_snapshot_on_connection() {
        let (server, client) = UnixStream::pair().unwrap();
        let snapshot = r#"[{"pid":123}]"#;
        serve_snapshot(server, |reply| {
            reply.send(Ok(snapshot.into())).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(read_snapshot(client).unwrap(), snapshot);
    }

    #[test]
    fn reports_dispatch_failure_to_the_client() {
        let (server, client) = UnixStream::pair().unwrap();
        serve_snapshot(server, |_| Err("engine closed".into())).unwrap();
        let error = read_snapshot(client).unwrap_err();
        assert_eq!(
            error.to_string(),
            "processes snapshot failed: engine closed"
        );
    }
}
