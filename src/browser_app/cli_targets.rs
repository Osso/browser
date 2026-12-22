//! Tab discovery uses the window model, which includes sleeping and restored tabs.
use super::{App, BrowserWindow, windows};
use crate::engine::TabId;
use crate::shared_tab::{self, SharedCommand, SharedListener, SharedRequest};
use futures::{StreamExt as _, channel::mpsc};
use std::sync::{LazyLock, mpsc::SyncSender};

/// Tab IDs repeat after a restart; this identifies the process that gave them.
pub(crate) static INSTANCE: LazyLock<String> = LazyLock::new(|| glib::uuid_string_random().into());

pub(crate) fn listen(cx: &mut App) -> anyhow::Result<SharedListener> {
    let (sender, mut receiver) = mpsc::unbounded();
    let listener = shared_tab::listen(move |request, reply| {
        sender
            .unbounded_send((request, reply))
            .map_err(|_| "browser closed".to_string())
    })?;
    cx.spawn(async move |cx| {
        while let Some((request, reply)) = receiver.next().await {
            if request.instance.as_ref().is_some_and(|s| *s != *INSTANCE) {
                let _ = reply.send(Err("session tab no longer exists".into()));
                continue;
            }
            cx.update(|cx| dispatch(request, reply, cx));
        }
    })
    .detach();
    Ok(listener)
}

fn dispatch(request: SharedRequest, reply: SyncSender<Result<String, String>>, cx: &mut App) {
    let SharedRequest {
        tab: id,
        session,
        command,
        ..
    } = request;
    let regular = windows(cx).into_iter().filter(|w| !w.is_private());
    if let SharedCommand::New(url) = command {
        let Some(owner) = regular.into_iter().next() else {
            let _ = reply.send(Err("no browser window is open".into()));
            return;
        };
        let opened = owner
            .update(cx, |browser, window, cx| {
                browser.open_cli_tab(&url, session, window, cx)
            })
            .unwrap_or_else(|_| Err("browser window closed".into()));
        let _ = reply.send(opened);
        return;
    }
    if matches!(command, SharedCommand::List) {
        let rows = regular
            .filter_map(|w| w.entity())
            .flat_map(|entity| entity.read(cx).cli_rows(&session))
            .collect::<Vec<_>>();
        let _ = reply
            .send(serde_json::to_string(&rows).map_err(|_| "cannot encode tab list".to_owned()));
        return;
    }
    let owner = regular
        .filter_map(|w| w.entity().map(|entity| (w, entity)))
        .find(|(_, entity)| entity.read(cx).has_cli_tab(id, &session))
        .map(|(w, _)| w);
    dispatch_to_window(owner, id, command, reply, cx);
}

fn dispatch_to_window(
    owner: Option<BrowserWindow>,
    id: TabId,
    command: SharedCommand,
    reply: SyncSender<Result<String, String>>,
    cx: &mut App,
) {
    let Some(owner) = owner else {
        let _ = reply.send(Err("unknown tab".into()));
        return;
    };
    if owner
        .update(cx, |browser, window, cx| {
            browser.run_cli_command(id, command, reply.clone(), window, cx)
        })
        .is_err()
    {
        let _ = reply.send(Err("tab window closed".into()));
    }
}
