//! Desktop URL activation is a separate, write-only interface. It has no tab IDs or CLI commands.
use super::{
    DISPATCH_TIMEOUT, IO_TIMEOUT, SharedListener, listen_at, peer_is_owner,
    prepare_private_directory, read_request, socket_path, write_response,
};
use crate::browser_app::{StartWindow, open_browser_window, windows};
use anyhow::{Context, Result, anyhow, ensure};
use futures::{StreamExt, channel::mpsc};
use gpui_kit::App;
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{SyncSender, sync_channel};
use url::Url;

type Reply = SyncSender<Result<String, String>>;

pub(crate) struct Launch {
    initial: Option<Url>,
    listener: SharedListener,
    requests: mpsc::UnboundedReceiver<(Url, Reply)>,
}

fn web_link(value: &str) -> Result<Url> {
    let url = Url::parse(value).context("invalid desktop link")?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "expected HTTP or HTTPS"
    );
    Ok(url)
}

/// Claim the endpoint before opening the profile. Concurrent cold launches queue on the first one.
pub(crate) fn prepare() -> Result<Launch> {
    let initial = std::env::args()
        .skip(1)
        .find(|arg| !arg.starts_with('-'))
        .as_deref()
        .map(web_link)
        .transpose()?;
    let path = socket_path()?.with_file_name("desktop.sock");
    let directory = path.parent().context("missing browser runtime directory")?;
    prepare_private_directory(directory)?;
    let lock = File::open(directory)?;
    lock.lock()?;
    if let Some(url) = &initial {
        match UnixStream::connect(&path) {
            Ok(stream) => {
                drop(lock);
                forward(stream, url)?;
                std::process::exit(0);
            }
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
            Err(e) => return Err(e).context("connect to browser"),
        }
    }
    let (tx, requests) = mpsc::unbounded();
    let listener = listen_at(path, move |mut stream| {
        let result = receive(&mut stream, &tx).map_err(|e| e.to_string());
        if let Err(e) = write_response(&mut stream, result) {
            log::warn!("reply to desktop launcher: {e}");
        }
    })?;
    Ok(Launch {
        initial,
        listener,
        requests,
    })
}

fn forward(mut stream: UnixStream, url: &Url) -> Result<()> {
    ensure!(peer_is_owner(&stream), "unexpected desktop listener owner");
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    stream.set_read_timeout(Some(DISPATCH_TIMEOUT + IO_TIMEOUT))?;
    writeln!(stream, "{}", serde_json::json!(url.as_str()))?;
    let reply = read_request(&mut stream).map_err(anyhow::Error::msg)?;
    ensure!(
        reply["ok"] == true,
        "desktop link rejected: {}",
        reply["error"]
    );
    Ok(())
}

fn receive(stream: &mut UnixStream, tx: &mpsc::UnboundedSender<(Url, Reply)>) -> Result<String> {
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    ensure!(peer_is_owner(stream), "unexpected desktop client owner");
    let request = read_request(stream).map_err(anyhow::Error::msg)?;
    let url = web_link(request.as_str().context("expected a desktop link")?)?;
    let (reply, result) = sync_channel(1);
    tx.unbounded_send((url, reply))
        .map_err(|_| anyhow!("browser closed"))?;
    result
        .recv_timeout(DISPATCH_TIMEOUT)?
        .map_err(anyhow::Error::msg)
}

impl Launch {
    pub(crate) fn start(self, cx: &mut App) -> Result<()> {
        let Self {
            initial,
            listener,
            mut requests,
        } = self;
        if let Some(url) = initial {
            open(&url, cx)?;
        }
        cx.spawn(async move |cx| {
            let _listener = listener;
            while let Some((url, reply)) = requests.next().await {
                let result = cx.update(|cx| open(&url, cx));
                let _ = reply.send(result.map(|()| String::new()).map_err(|e| e.to_string()));
            }
        })
        .detach();
        Ok(())
    }
}

fn open(url: &Url, cx: &mut App) -> Result<()> {
    let regular = windows(cx).into_iter().find(|window| !window.is_private());
    let owner = match regular {
        Some(owner) => owner,
        None => open_browser_window(StartWindow::Empty, cx)?,
    };
    owner.update(cx, |browser, window, cx| {
        browser.open_desktop_link(url, window, cx)
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_links_only_accept_web_urls() {
        for arg in [
            "file:///etc/hosts",
            "javascript:alert(1)",
            "about:config",
            "example.org",
        ] {
            assert!(web_link(arg).is_err());
        }
        for url in [
            "http://localhost:1234/test",
            "https://example.org/?a=b&c=%20#part",
        ] {
            assert_eq!(web_link(url).unwrap().as_str(), url);
        }
    }
}
