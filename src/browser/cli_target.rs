use super::{Browser, Command, Context, TabId, Window};
use crate::shared_tab::SharedCommand;
use std::sync::mpsc::SyncSender;

impl Browser {
    pub(crate) fn has_cli_tab(&self, id: TabId) -> bool {
        !self.private && self.tabs.contains_key(&id)
    }

    pub(crate) fn cli_rows(&self, instance: &str) -> Vec<serde_json::Value> {
        self.tree.session_nodes().filter_map(|node| {
            let tab = self.tabs.get(&node.id)?;
            Some(serde_json::json!({"id":node.id,"title":tab.title.as_ref(),"url":tab.url,"loaded":!self.is_unloaded(node.id),"instance":instance}))
        }).collect()
    }

    pub(crate) fn run_cli_command(
        &mut self,
        id: TabId,
        command: SharedCommand,
        reply: SyncSender<Result<String, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(&id) else {
            let _ = reply.send(Err("unknown tab".into()));
            return;
        };
        match command {
            SharedCommand::Open(url) => {
                let destination = url::Url::parse(&url)
                    .ok()
                    .filter(|url| matches!(url.scheme(), "http" | "https"));
                let Some(destination) = destination else {
                    let _ = reply.send(Err("expected a web URL".into()));
                    return;
                };
                self.wake_tab(id, window, cx);
                self.load_tab_url(id, destination.as_str(), window, cx);
                let _ = reply.send(Ok(destination.into()));
            }
            SharedCommand::Url => {
                let _ = reply.send(Ok(tab.url.clone()));
            }
            SharedCommand::Title => {
                let _ = reply.send(Ok(tab.title.to_string()));
            }
            _ => {
                self.wake_tab(id, window, cx);
                self.engine.send(Command::CliPage {
                    tab: id,
                    command,
                    reply,
                });
            }
        }
    }
}
