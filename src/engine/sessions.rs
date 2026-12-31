//! Network sessions and top-document site routing on WPE WebKit 2.54.

use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
#[cfg(feature = "containers")]
use std::fs;
#[cfg(feature = "containers")]
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;

use gio::TlsCertificate;
use gpui_kit::WindowId;
#[cfg(feature = "containers")]
use serde_json::json;
#[cfg(feature = "containers")]
use wpe_webkit::NetworkSessionExtManual as _;
#[cfg(feature = "containers")]
use wpe_webkit::{
    CookiePersistentStorage, NetworkProxyMode, NetworkProxySettings, UserContentFilterStore,
};
use wpe_webkit::{NetworkSession, UserContentFilter, UserContentManager};

#[cfg(feature = "containers")]
use super::session_cookies::SessionCookies;
use super::site_zoom::SiteZoom;
#[cfg(feature = "containers")]
use crate::containers::{AGENT_CONTAINER, Container, ContainerId, Containers};
#[cfg(not(feature = "containers"))]
use crate::containers::{ContainerId, Containers};
pub(super) type ZoomStore = Rc<RefCell<SiteZoom>>;

pub(super) struct Session {
    pub network: NetworkSession,
    zoom: ZoomStore,
    filter: Option<UserContentFilter>,
}

impl Session {
    fn new(
        network: NetworkSession,
        filter: Option<UserContentFilter>,
        zoom: ZoomStore,
    ) -> Result<Self, String> {
        let manager = network
            .website_data_manager()
            .ok_or("session has no website data manager")?;
        manager.set_favicons_enabled(true);
        Ok(Self {
            network,
            filter,
            zoom,
        })
    }

    pub fn add_site_filter(&self, manager: &UserContentManager) {
        if let Some(filter) = &self.filter {
            manager.add_filter(filter);
        }
    }
}

pub(super) struct Sessions {
    pub(super) cosmetic: UserContentFilter,
    shared: Session,
    #[cfg(feature = "containers")]
    named: HashMap<ContainerId, Session>,
    #[cfg(feature = "containers")]
    session_cookies: Vec<Rc<SessionCookies>>,
    private: HashMap<WindowId, Session>,
}

impl Sessions {
    pub async fn open(containers: &Containers) -> Result<Self, String> {
        #[cfg(feature = "containers")]
        let mut session_cookies = Vec::new();
        #[cfg(feature = "containers")]
        let network = {
            let directories = SessionDirectories::new("no-container".as_ref())?;
            open_persistent_session(&directories, &mut session_cookies).await?
        };
        #[cfg(not(feature = "containers"))]
        let network = NetworkSession::new_ephemeral();
        super::certificate_exceptions::restore(&network).map_err(|e| format!("{e:#}"))?;
        let zoom = if crate::automation::Profile::is_enabled() {
            SiteZoom::temporary()
        } else {
            SiteZoom::open().map_err(|error| format!("Load site zoom: {error:#}"))?
        };
        let cosmetic = super::cosmetic::load(&xdg_root("XDG_CACHE_HOME", ".cache")?).await?;
        #[cfg(feature = "containers")]
        let sessions = {
            let mut sessions = Self {
                cosmetic,
                shared: Session::new(network, None, Rc::new(RefCell::new(zoom)))?,
                named: HashMap::new(),
                session_cookies,
                private: HashMap::new(),
            };
            sessions.reconfigure(containers).await?;
            sessions
        };
        #[cfg(not(feature = "containers"))]
        let sessions = Self {
            cosmetic,
            shared: Session::new(network, None, Rc::new(RefCell::new(zoom)))?,
            private: HashMap::new(),
        };
        #[cfg(not(feature = "containers"))]
        let _ = containers;
        Ok(sessions)
    }

    pub fn open_private(&mut self, window: WindowId) {
        let network = NetworkSession::new_ephemeral();
        network.set_itp_enabled(self.shared.network.is_itp_enabled());
        // Do not enable the favicon database or install profile site rules.
        self.private.insert(
            window,
            Session {
                network,
                filter: None,
                zoom: Rc::new(RefCell::new(SiteZoom::temporary())),
            },
        );
    }

    pub fn private(&self, window: WindowId) -> Option<&Session> {
        self.private.get(&window)
    }

    pub(super) fn zoom_store(&self, private: Option<WindowId>) -> ZoomStore {
        match private {
            Some(id) => self.private[&id].zoom.clone(),
            None => self.shared.zoom.clone(),
        }
    }

    pub fn find_for_window(
        &self,
        window: WindowId,
        container: Option<&ContainerId>,
    ) -> Option<&Session> {
        self.private(window).or_else(|| self.find(container))
    }

    pub fn close_private(&mut self, window: WindowId) {
        self.private.remove(&window);
    }

    pub fn private_networks(&self) -> impl Iterator<Item = &NetworkSession> {
        self.private.values().map(|session| &session.network)
    }

    #[cfg(feature = "containers")]
    pub async fn reconfigure(&mut self, containers: &Containers) -> Result<(), String> {
        let cache = xdg_root("XDG_CACHE_HOME", ".cache")?;
        let filters = UserContentFilterStore::new(path_str(&cache.join("site-rules"))?);
        let shared = compile_filter(&filters, containers, None).await?;
        let mut named = HashMap::new();
        for entry in containers.entries() {
            let filter = compile_filter(&filters, containers, Some(&entry.id)).await?;
            let network = self.network_for(&entry.id).await?;
            named.insert(
                entry.id.clone(),
                Session::new(network, filter, self.shared.zoom.clone())?,
            );
        }
        for entry in containers.entries() {
            apply_proxy(&named[&entry.id].network, entry);
        }
        self.shared.filter = shared;
        self.named = named;
        Ok(())
    }

    #[cfg(feature = "containers")]
    async fn network_for(&mut self, id: &ContainerId) -> Result<NetworkSession, String> {
        if let Some(session) = self.named.get(id) {
            return Ok(session.network.clone());
        }
        let directories = SessionDirectories::new(&Path::new("containers").join(id))?;
        let network = open_persistent_session(&directories, &mut self.session_cookies).await?;
        super::certificate_exceptions::restore(&network).map_err(|e| format!("{e:#}"))?;
        Ok(network)
    }

    /// Writes the last changes before the browser stops.
    #[cfg(feature = "containers")]
    pub async fn save_cookies(&self) {
        for cookies in &self.session_cookies {
            cookies.save().await;
        }
    }

    pub fn find(&self, id: Option<&ContainerId>) -> Option<&Session> {
        #[cfg(feature = "containers")]
        {
            match id {
                Some(id) => self.named.get(id),
                None => Some(&self.shared),
            }
        }
        #[cfg(not(feature = "containers"))]
        {
            let _ = id;
            Some(&self.shared)
        }
    }

    pub fn approve_certificate(
        &self,
        host: &str,
        leaf: &TlsCertificate,
        root_pem: Option<&str>,
    ) -> anyhow::Result<()> {
        super::certificate_exceptions::persist(host, leaf, root_pem)?;
        for network in self.iter() {
            network.allow_tls_certificate_for_host(leaf, host);
        }
        Ok(())
    }

    pub fn iter(&self) -> impl Iterator<Item = &NetworkSession> {
        #[cfg(feature = "containers")]
        {
            std::iter::once(&self.shared)
                .chain(self.named.values())
                .map(|session| &session.network)
        }
        #[cfg(not(feature = "containers"))]
        {
            std::iter::once(&self.shared).map(|session| &session.network)
        }
    }
}

#[cfg(feature = "containers")]
fn apply_proxy(session: &NetworkSession, entry: &Container) {
    let Some(proxy) = entry.proxy.as_deref() else {
        session.set_proxy_settings(NetworkProxyMode::NoProxy, None);
        return;
    };
    let mut settings = NetworkProxySettings::new(Some(proxy), &[]);
    session.set_proxy_settings(NetworkProxyMode::Custom, Some(&mut settings));
}

/// Where a session keeps its cookies and site storage, and its cache.
#[cfg(feature = "containers")]
struct SessionDirectories {
    data: PathBuf,
    cache: PathBuf,
}

#[cfg(feature = "containers")]
impl SessionDirectories {
    fn new(name: &Path) -> Result<Self, String> {
        let directories = Self {
            data: xdg_root("XDG_DATA_HOME", ".local/share")?
                .join(name)
                .join("data"),
            cache: xdg_root("XDG_CACHE_HOME", ".cache")?.join(name),
        };
        for path in [&directories.data, &directories.cache] {
            fs::create_dir_all(path)
                .map_err(|error| format!("create {}: {error}", path.display()))?;
        }
        Ok(directories)
    }
}

#[cfg(feature = "containers")]
async fn open_persistent_session(
    SessionDirectories { data, cache }: &SessionDirectories,
    session_cookies: &mut Vec<Rc<SessionCookies>>,
) -> Result<NetworkSession, String> {
    let session = NetworkSession::new(Some(path_str(data)?), Some(path_str(cache)?));
    let manager = session
        .cookie_manager()
        .ok_or_else(|| format!("no cookie manager for {}", data.display()))?;
    manager.set_persistent_storage(
        path_str(&data.join("cookies.sqlite"))?,
        CookiePersistentStorage::Sqlite,
    );
    // A file that cannot be read stays as it is, and the session works without it.
    match SessionCookies::open(&session, data.join("session-cookies.json")).await {
        Ok(cookies) => session_cookies.push(cookies),
        Err(error) => log::error!("session cookies: {error:#}"),
    }
    Ok(session)
}

fn xdg_root(variable: &str, home_relative: &str) -> Result<PathBuf, String> {
    let base = crate::session::xdg_base(env::var_os(variable), env::var_os("HOME"), home_relative)
        .ok_or("HOME is not set")?;
    Ok(base.join(crate::APP_ID))
}

#[cfg(feature = "containers")]
fn path_str(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("WebKit requires a UTF-8 path: {}", path.display()))
}

#[cfg(feature = "containers")]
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

#[cfg(feature = "containers")]
pub(super) fn site_filter(
    containers: &Containers,
    current: Option<&ContainerId>,
) -> Option<String> {
    // Agent tabs keep their identity, so no site needs to be blocked for rerouting.
    if current.is_some_and(|id| id == AGENT_CONTAINER) {
        return None;
    }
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

#[cfg(feature = "containers")]
fn site_pattern(site: &str) -> String {
    let site = site
        .replace('.', "\\.")
        .replace('[', "\\[")
        .replace(']', "\\]");
    // Subdomain labels may hold any character a WHATWG host allows (for example `~` or `!`),
    // so the label class only excludes characters that end a label or the host.
    format!(r"^https?://([^/@]*@)?([^./:?#@]+\.)*{site}\.?[:/]")
}

#[cfg(all(test, feature = "containers"))]
mod tests {
    use super::site_filter;
    use crate::containers::{ContainerId, Containers};

    const CONFIG: &str = r#"
[[container]]
id = "work"
name = "Work"
color = "blue"
icon = "briefcase"
sites = ["example.com", "deep.docs.example.com", "10.0.0.1"]

[[container]]
id = "docs"
name = "Docs"
color = "green"
icon = "fingerprint"
sites = ["docs.example.com", "[::1]"]
"#;
    const SUBDOMAINS: &[&str] = &[
        "", "www.", "a~b.", "x!y.z.", "a(b).", "a$b'c.", "u:p@", "u@a=b.",
    ];
    const HOSTS: &[&str] = &[
        "example.com",
        "docs.example.com",
        "deep.docs.example.com",
        "10.0.0.1",
        "[::1]",
        "evilexample.com",
        "example.com.evil.net",
        "other.net",
    ];
    const TAILS: &[&str] = &["/", ":8080/p", "./", "/?q=@example.com/", "#@example.com/"];

    /// WebKit content-blocker semantics: rules run in order; a matching `block` blocks,
    /// and a matching `ignore-previous-rules` discards the earlier matches.
    fn blocked(filter: Option<&str>, url: &str) -> bool {
        let Some(filter) = filter else { return false };
        let rules: Vec<serde_json::Value> = serde_json::from_str(filter).unwrap();
        rules.iter().fold(false, |blocked, rule| {
            let pattern = rule["trigger"]["url-filter"].as_str().unwrap();
            let matched = regex::Regex::new(&format!("(?i){pattern}"))
                .unwrap()
                .is_match(url);
            if matched {
                rule["action"]["type"] == "block"
            } else {
                blocked
            }
        })
    }

    fn urls() -> Vec<String> {
        let mut urls = Vec::new();
        for scheme in ["http", "https"] {
            for subdomain in SUBDOMAINS {
                for host in HOSTS {
                    for tail in TAILS {
                        let raw = format!("{scheme}://{subdomain}{host}{tail}");
                        if let Ok(url) = url::Url::parse(&raw) {
                            urls.push(url.to_string());
                        }
                    }
                }
            }
        }
        urls
    }

    #[test]
    fn site_filter_blocks_exactly_the_urls_routed_to_another_container() {
        let config = Containers::parse(CONFIG).unwrap();
        let work: ContainerId = "work".into();
        let docs: ContainerId = "docs".into();
        let urls = urls();
        assert!(urls.iter().any(|url| url.contains("a~b.docs.example.com")));
        let mut routed = 0;
        for current in [None, Some(&work), Some(&docs)] {
            let filter = site_filter(&config, current);
            for url in &urls {
                let expected = config.assigned(url).is_some_and(|id| Some(id) != current);
                routed += usize::from(expected);
                assert_eq!(
                    blocked(filter.as_deref(), url),
                    expected,
                    "{url} from {current:?}"
                );
            }
        }
        assert!(routed > urls.len(), "the fixture must route many URLs");
    }

    #[test]
    fn a_session_whose_rules_are_all_its_own_installs_no_filter() {
        let work: ContainerId = "work".into();
        assert_eq!(site_filter(&Containers::default(), None), None);
        let only_work =
            Containers::parse(&CONFIG.replace("sites = [\"docs.example.com\", \"[::1]\"]", ""))
                .unwrap();
        assert_eq!(site_filter(&only_work, Some(&work)), None);
        assert!(site_filter(&only_work, None).is_some());
        // The Agent session blocks nothing: its tabs are never rerouted.
        let agent: ContainerId = crate::containers::AGENT_CONTAINER.into();
        assert_eq!(
            site_filter(&Containers::parse(CONFIG).unwrap(), Some(&agent)),
            None
        );
    }
}
