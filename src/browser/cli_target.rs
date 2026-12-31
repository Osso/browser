//! The shared browser-cli socket reaches only tabs in the fixed Agent panel. A tab that a Pi
//! session opened, and the tabs its page opened, answer only to that session.

use super::{Browser, Command, Context, TabId, Window};
use crate::browser_app::cli_targets::INSTANCE;
use crate::shared_tab::SharedCommand;
use crate::tabs::{PanelId, Placement};
use std::sync::mpsc::SyncSender;

impl Browser {
    #[cfg(feature = "panels")]
    pub(super) fn agent_panel(&self) -> Option<PanelId> {
        self.prefs.borrow().panel_layout().agent_panel()
    }

    #[cfg(not(feature = "panels"))]
    pub(super) fn agent_panel(&self) -> Option<PanelId> {
        Some(self.active_panel)
    }

    pub(super) fn is_agent_tab(&self, id: TabId) -> bool {
        self.agent_panel()
            .is_some_and(|agent| self.tree.panel(id) == Some(agent))
    }

    /// Whether `session` may use this tab. A tab without an owner is open to every session.
    pub(crate) fn has_cli_tab(&self, id: TabId, session: &str) -> bool {
        self.is_cli_tab(id)
            && self.tabs[&id]
                .cli_owner
                .as_deref()
                .is_none_or(|owner| owner == session)
    }

    fn is_cli_tab(&self, id: TabId) -> bool {
        !self.private && self.tabs.contains_key(&id) && self.is_agent_tab(id)
    }

    #[cfg(feature = "panels")]
    pub(crate) fn process_tabs(&self) -> Vec<crate::engine::processes::Tab> {
        self.tabs
            .iter()
            .map(|(&id, tab)| {
                crate::engine::processes::Tab::new(
                    id,
                    self.private,
                    self.is_agent_tab(id),
                    tab.cli_owner.as_deref(),
                )
            })
            .collect()
    }

    pub(crate) fn cli_rows(&self, session: &str) -> Vec<serde_json::Value> {
        let Some(agent) = self.agent_panel().filter(|_| !self.private) else {
            return Vec::new();
        };
        self.tree
            .session_nodes()
            .filter(|node| node.panel == agent && self.has_cli_tab(node.id, session))
            .filter_map(|node| self.cli_row(node.id))
            .collect()
    }

    fn cli_row(&self, id: TabId) -> Option<serde_json::Value> {
        let tab = self.tabs.get(&id)?;
        Some(serde_json::json!({
            "id": id,
            "title": tab.title.as_ref(),
            "url": tab.url,
            "loaded": !self.is_unloaded(id),
            "instance": *INSTANCE,
            "opener": tab.opener.filter(|&opener| self.is_cli_tab(opener)),
        }))
    }

    /// The reply to a click in `opener`: rows of the tabs it opened, `first_opened` and later.
    pub(super) fn cli_opened_tabs(
        &self,
        opener: TabId,
        first_opened: TabId,
    ) -> Result<String, String> {
        let mut opened = self
            .tabs
            .iter()
            .filter(|&(&id, tab)| {
                id >= first_opened && tab.opener == Some(opener) && self.is_cli_tab(id)
            })
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        opened.sort_unstable();
        let rows = opened
            .into_iter()
            .filter_map(|id| self.cli_row(id))
            .collect::<Vec<_>>();
        Ok(serde_json::json!({ "opened": rows }).to_string())
    }

    /// Opens a background tab at the end of the Agent panel, optionally loading `url`.
    pub(crate) fn open_cli_tab(
        &mut self,
        url: &str,
        session: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let destination = (!url.is_empty()).then(|| web_url(url)).transpose()?;
        let agent = self
            .agent_panel()
            .filter(|_| !self.private)
            .ok_or("this window cannot host CLI tabs")?;
        let id = self
            .create_web_tab(agent, Placement::PanelEnd, window, cx)
            .ok_or("could not open a CLI tab")?;
        self.update_tab(id, |tab| tab.cli_owner = Some(session));
        self.engine.send(Command::EnableAgentDialogs(id));
        if let Some(destination) = destination {
            self.load_tab_url(id, destination.as_str(), window, cx);
        }
        self.session_changed(cx);
        cx.notify();
        let row = self.cli_row(id).ok_or("the new tab closed")?;
        serde_json::to_string(&row).map_err(|_| "cannot encode the new tab".into())
    }

    fn close_cli_tab(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        // The daemon must still be available after closing its last tab.
        if self.tabs.len() == 1 {
            self.create_web_tab(self.active_panel, Placement::PanelEnd, window, cx)
                .ok_or("unavailable")?;
        }
        self.retire_controlled_tab(id, window, cx);
        if self.tabs.contains_key(&id) {
            return Err("unavailable".into());
        }
        self.engine.send(Command::Close(id));
        Ok("ok".into())
    }

    /// Runs a command from a session that `has_cli_tab` admitted.
    pub(crate) fn run_cli_command(
        &mut self,
        id: TabId,
        command: SharedCommand,
        reply: SyncSender<Result<String, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restart_idle_sleep(id, cx);
        let Some(tab) = self.tabs.get(&id) else {
            let _ = reply.send(Err("unknown tab".into()));
            return;
        };
        match command {
            SharedCommand::Close => {
                let result = self.close_cli_tab(id, window, cx);
                let _ = reply.send(result);
            }
            SharedCommand::Open(url) => {
                let destination = match web_url(&url) {
                    Ok(destination) => destination,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return;
                    }
                };
                self.wake_tab(id, window, cx);
                self.set_page_stopped(id, false, cx);
                self.load_tab_url(id, destination.as_str(), window, cx);
                let _ = reply.send(Ok(destination.into()));
            }
            SharedCommand::Url => {
                let _ = reply.send(Ok(tab.url.clone()));
            }
            SharedCommand::Title if self.is_unloaded(id) || tab.url.is_empty() => {
                let _ = reply.send(Ok(tab.title.to_string()));
            }
            SharedCommand::Back | SharedCommand::Forward | SharedCommand::Reload => {
                let navigates = match command {
                    SharedCommand::Back => tab.can_back,
                    SharedCommand::Forward => tab.can_forward,
                    _ => true,
                };
                self.wake_tab(id, window, cx);
                if navigates {
                    self.set_page_stopped(id, false, cx);
                }
                self.engine.send(match command {
                    SharedCommand::Back => Command::Back(id),
                    SharedCommand::Forward => Command::Forward(id),
                    _ => Command::Reload(id),
                });
                let _ = reply.send(Ok("ok".into()));
            }
            command if self.is_page_stopped(id) && reads_page(&command) => {
                let _ = reply.send(Err("page crashed".into()));
            }
            command if tab.is_osso() && reads_page(&command) => {
                let _ = reply.send(Err("the tab uses the Osso engine".into()));
            }
            command => {
                match &command {
                    SharedCommand::Dialog(_) if tab.cli_owner.is_none() => {
                        let _ = reply.send(Err("denied".into()));
                        return;
                    }
                    SharedCommand::Dialog(_) if self.is_unloaded(id) => {
                        let _ = reply.send(Err("tab is sleeping".into()));
                        return;
                    }
                    SharedCommand::Dialog(_) => {}
                    _ => {
                        self.wake_tab(id, window, cx);
                    }
                }
                self.engine.send(Command::CliPage {
                    tab: id,
                    command,
                    reply,
                });
            }
        }
    }
}

/// Whether `command` needs the page's process. Dialogs and the logs do not.
fn reads_page(command: &SharedCommand) -> bool {
    !matches!(
        command,
        SharedCommand::Dialog(_) | SharedCommand::FailedRequests | SharedCommand::Downloads
    )
}

fn web_url(url: &str) -> Result<url::Url, String> {
    url::Url::parse(url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or_else(|| "expected a web URL".into())
}
