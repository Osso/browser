//! Sample live views on the WebKit thread. A navigation can replace the process.
use super::{EngineState, TabId};
use glib::object::ObjectExt as _;
use serde::Serialize;
use std::collections::BTreeMap;
use wpe_webkit::WebViewExt as _;

#[derive(Debug, Serialize)]
pub struct Tab {
    id: TabId,
    kind: &'static str,
    owner_session: Option<String>,
    hostname: Option<String>,
}

impl Tab {
    pub(crate) fn new(id: TabId, private: bool, agent: bool, owner: Option<&str>) -> Self {
        let kind = if private {
            "private"
        } else if agent {
            "agent"
        } else {
            "user"
        };
        Self {
            id,
            kind,
            owner_session: if private {
                None
            } else {
                owner.map(str::to_owned)
            },
            hostname: None,
        }
    }
}

impl EngineState {
    pub(super) fn process_snapshot(&self, tabs: Vec<Tab>) -> Result<String, String> {
        let mut groups = BTreeMap::new();
        for tab in tabs {
            let Some(entry) = self.tabs.get(&tab.id) else {
                continue;
            };
            let view = &entry.web_view;
            if !view.has_property("web-process-pid") {
                return Err("WPE does not provide web-process-pid".into());
            }
            let pid = view.property::<u32>("web-process-pid");
            add_view(&mut groups, pid, tab, view.uri().as_deref());
        }
        Ok(encode(groups))
    }
}

fn add_view(groups: &mut BTreeMap<u32, Vec<Tab>>, pid: u32, mut tab: Tab, uri: Option<&str>) {
    if pid == 0 {
        return;
    }
    if tab.kind != "private" {
        tab.hostname = uri
            .and_then(|s| url::Url::parse(s).ok())
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .and_then(|url| url.host_str().map(str::to_owned));
    }
    groups.entry(pid).or_default().push(tab);
}

fn encode(groups: BTreeMap<u32, Vec<Tab>>) -> String {
    let rows: Vec<_> = groups
        .into_iter()
        .map(|(pid, mut tabs)| {
            tabs.sort_unstable_by_key(|tab| tab.id);
            serde_json::json!({"pid":pid, "tabs":tabs})
        })
        .collect();
    serde_json::Value::Array(rows).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_processes_group_tabs_and_redact_private_sites() {
        let mut groups = BTreeMap::new();
        let uri = Some("https://name:password@Example.org:8080/path?query#fragment");
        add_view(
            &mut groups,
            42,
            Tab::new(3, false, true, Some("session")),
            uri,
        );
        add_view(&mut groups, 42, Tab::new(2, false, false, None), uri);
        add_view(&mut groups, 53, Tab::new(4, true, false, None), uri);
        add_view(&mut groups, 0, Tab::new(5, false, false, None), uri);
        let rows: serde_json::Value = serde_json::from_str(&encode(groups)).unwrap();
        assert_eq!(
            rows,
            serde_json::json!([
                {"pid":42,"tabs":[{"id":2,"kind":"user","owner_session":null,"hostname":"example.org"},{"id":3,"kind":"agent","owner_session":"session","hostname":"example.org"}]},
                {"pid":53,"tabs":[{"id":4,"kind":"private","owner_session":null,"hostname":null}]}
            ])
        );
    }
}
