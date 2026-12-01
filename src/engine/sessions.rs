//! Network sessions and top-document site routing on WPE WebKit 2.54.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;
use wpe_webkit::{
    CookiePersistentStorage, NetworkSession, UserContentFilter, UserContentFilterStore,
    UserContentManager,
};

use crate::containers::{ContainerId, Containers};

pub(super) struct Session {
    pub network: NetworkSession,
    filter: Option<UserContentFilter>,
}

impl Session {
    fn new(network: NetworkSession, filter: Option<UserContentFilter>) -> Result<Self, String> {
        let manager = network
            .website_data_manager()
            .ok_or("session has no website data manager")?;
        manager.set_favicons_enabled(true);
        Ok(Self { network, filter })
    }

    pub fn add_site_filter(&self, manager: &UserContentManager) {
        if let Some(filter) = &self.filter {
            manager.add_filter(filter);
        }
    }
}

pub(super) struct Sessions {
    shared: Session,
    named: HashMap<ContainerId, Session>,
}

impl Sessions {
    pub async fn open(containers: &Containers) -> Result<Self, String> {
        let cache = xdg_root("XDG_CACHE_HOME", ".cache")?;
        let data = xdg_root("XDG_DATA_HOME", ".local/share")?;
        let filters = UserContentFilterStore::new(path_str(&cache.join("site-rules"))?);
        let shared_filter = compile_filter(&filters, containers, None).await?;
        let shared = Session::new(NetworkSession::new_ephemeral(), shared_filter)?;
        let mut named = HashMap::new();
        for container in containers.entries() {
            let id = &container.id;
            let network = open_persistent_session(&data, &cache, id)?;
            let filter = compile_filter(&filters, containers, Some(id)).await?;
            named.insert(id.clone(), Session::new(network, filter)?);
        }
        Ok(Self { shared, named })
    }

    pub fn find(&self, id: Option<&ContainerId>) -> Option<&Session> {
        match id {
            Some(id) => self.named.get(id),
            None => Some(&self.shared),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &NetworkSession> {
        std::iter::once(&self.shared)
            .chain(self.named.values())
            .map(|session| &session.network)
    }
}

fn open_persistent_session(data: &Path, cache: &Path, id: &str) -> Result<NetworkSession, String> {
    let data = data.join("containers").join(id).join("data");
    let cache = cache.join("containers").join(id);
    for path in [&data, &cache] {
        fs::create_dir_all(path).map_err(|error| format!("create {}: {error}", path.display()))?;
    }
    let session = NetworkSession::new(Some(path_str(&data)?), Some(path_str(&cache)?));
    let cookies = session
        .cookie_manager()
        .ok_or_else(|| format!("container {id}: no cookie manager"))?;
    cookies.set_persistent_storage(
        path_str(&data.join("cookies.sqlite"))?,
        CookiePersistentStorage::Sqlite,
    );
    Ok(session)
}

fn xdg_root(variable: &str, home_relative: &str) -> Result<PathBuf, String> {
    let base = match env::var_os(variable) {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env::var_os("HOME").ok_or("HOME is not set")?).join(home_relative),
    };
    Ok(base.join("browser"))
}

fn path_str(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("WebKit requires a UTF-8 path: {}", path.display()))
}

async fn compile_filter(
    store: &UserContentFilterStore,
    containers: &Containers,
    current: Option<&ContainerId>,
) -> Result<Option<UserContentFilter>, String> {
    let Some(text) = site_filter(containers, current) else {
        return Ok(None);
    };
    // The shared session cannot collide with a named session's compiled file.
    let key = current.map_or_else(|| "shared".into(), |id| format!("container-{id}"));
    let source = glib::Bytes::from_owned(text.into_bytes());
    store
        .save_future(&key, &source)
        .await
        .map(Some)
        .map_err(|error| format!("compile site rules for {key}: {error}"))
}

fn site_filter(containers: &Containers, current: Option<&ContainerId>) -> Option<String> {
    let mut rules: Vec<_> = containers.rules().collect();
    if rules.iter().all(|(target, _)| Some(*target) == current) {
        return None;
    }
    // A later, more specific allow rule can clear a broad block, and a later
    // block can reapply it for a more specific descendant of the allow rule.
    rules.sort_by_key(|(_, site)| site.len());
    let entries: Vec<_> = rules
        .into_iter()
        .map(|(id, site)| {
            let action = if Some(id) == current {
                "ignore-previous-rules"
            } else {
                "block"
            };
            json!({
                "trigger": {
                    "url-filter": site_pattern(site),
                    "load-context": ["top-frame"],
                    "resource-type": ["document"],
                },
                "action": { "type": action },
            })
        })
        .collect();
    Some(json!(entries).to_string())
}

fn site_pattern(site: &str) -> String {
    let site = site
        .replace('.', "\\.")
        .replace('[', "\\[")
        .replace(']', "\\]");
    format!(r"^https?://([^/@]*@)?([a-z0-9_-]+\.)*{site}\.?[:/]")
}
