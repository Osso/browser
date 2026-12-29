//! Named identities and the site rules in `containers.toml`.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

pub use crate::colors::ContainerColor;

pub type ContainerId = String;

/// The identity of tabs in the Agent panel. Site rules never move tabs into or out of it.
pub const AGENT_CONTAINER: &str = "agent";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Container {
    pub id: ContainerId,
    pub name: String,
    pub color: ContainerColor,
    pub icon: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sites: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_agent: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Containers {
    #[serde(default, rename = "container", skip_serializing_if = "Vec::is_empty")]
    entries: Vec<Container>,
    #[serde(default)]
    next_id: u64,
}

const TEMPLATE: &str = "# Use Manage containers in the new-tab menu to edit these settings.\n\
# [[container]]\n\
# id = \"google\"\n\
# name = \"Google\"\n\
# color = \"orange\"\n\
# icon = \"fingerprint\"\n\
# sites = [\"google.com\", \"youtube.com\"]\n";

impl Containers {
    /// Loads the file, adding and saving the Agent identity when it is missing.
    pub fn load_or_create(path: &Path) -> Result<Self, String> {
        let mut config = match fs::read_to_string(path) {
            Ok(text) => {
                Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))?
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(format!("read {}: {error}", path.display())),
        };
        if config.ensure_agent() {
            config.save(path)?;
        }
        Ok(config)
    }

    /// Adds the Agent identity unless an entry already uses its ID; true when added.
    pub(crate) fn ensure_agent(&mut self) -> bool {
        if self.find(AGENT_CONTAINER).is_some() {
            return false;
        }
        self.entries.push(Container {
            id: AGENT_CONTAINER.into(),
            name: "Agent".into(),
            color: ContainerColor::Orange,
            ..Container::draft()
        });
        true
    }

    /// The container a load of `url` uses when `requested` was asked for. A site rule
    /// overrides the request, except that Agent tabs keep their own identity.
    pub fn route(&self, url: Option<&str>, requested: Option<ContainerId>) -> Option<ContainerId> {
        if requested.as_deref() == Some(AGENT_CONTAINER) {
            return requested;
        }
        url.and_then(|url| self.assigned(url).cloned())
            .or(requested)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text =
            toml::to_string_pretty(self).map_err(|error| format!("encode containers: {error}"))?;
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)
                .map_err(|error| format!("create {}: {error}", directory.display()))?;
        }
        use std::io::Write as _;
        let directory = path
            .parent()
            .ok_or("container file has no parent directory")?;
        let mut file = tempfile::NamedTempFile::new_in(directory)
            .map_err(|error| format!("create temporary container file: {error}"))?;
        write!(file, "{TEMPLATE}\n{text}")
            .map_err(|error| format!("write {}: {error}", path.display()))?;
        file.persist(path)
            .map_err(|error| format!("replace {}: {error}", path.display()))?;
        Ok(())
    }

    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        config.validate()?;
        Ok(config)
    }

    pub(crate) fn validate(&mut self) -> Result<(), String> {
        let mut ids = HashSet::new();
        let mut sites = HashSet::new();
        for entry in &mut self.entries {
            if !valid_id(&entry.id) || !ids.insert(entry.id.clone()) {
                return Err(format!("invalid or duplicate container id {:?}", entry.id));
            }
            if entry.name.trim().is_empty() {
                return Err("Enter a container name.".into());
            }
            validate_proxy(entry.proxy.as_deref())?;
            normalize_sites(&mut entry.sites, &mut sites)?;
        }
        Ok(())
    }

    /// Apply an edit only if the resulting configuration is valid.
    pub fn edit(&mut self, mut entry: Container) -> Result<ContainerId, String> {
        let mut draft = self.clone();
        if let Some(existing) = draft
            .entries
            .iter_mut()
            .find(|existing| existing.id == entry.id)
        {
            *existing = entry.clone();
        } else if !entry.id.is_empty() {
            return Err("This container no longer exists.".into());
        } else {
            loop {
                draft.next_id = draft
                    .next_id
                    .checked_add(1)
                    .ok_or("No container IDs remain")?;
                entry.id = format!("identity-{}", draft.next_id);
                if draft.find(&entry.id).is_none() {
                    break;
                }
            }
            draft.entries.push(entry.clone());
        }
        draft.validate()?;
        *self = draft;
        Ok(entry.id)
    }

    /// Removes an identity; the Agent identity is permanent.
    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        if id == AGENT_CONTAINER {
            return Err("The Agent container cannot be removed.".into());
        }
        self.entries.retain(|entry| entry.id != id);
        Ok(())
    }

    pub(crate) fn preserve_generated_ids(&mut self, current: &Self) {
        self.next_id = self.next_id.max(current.next_id);
    }

    pub fn set_site(&mut self, host: &str, container: Option<&str>) -> Result<(), String> {
        let site = normalize_site(host).ok_or("Enter a valid host name.")?;
        let destination = match container {
            Some(id) => Some(
                self.entries
                    .iter()
                    .position(|entry| entry.id == id)
                    .ok_or("Unknown container.")?,
            ),
            None => None,
        };
        for entry in &mut self.entries {
            entry.sites.retain(|rule| rule != &site);
        }
        if let Some(index) = destination {
            self.entries[index].sites.push(site);
        }
        Ok(())
    }

    pub fn ordered(&self, sort: bool) -> Vec<&Container> {
        let mut entries: Vec<_> = self.entries.iter().collect();
        if sort {
            entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
        }
        entries
    }

    pub fn entries(&self) -> &[Container] {
        &self.entries
    }

    pub fn find(&self, id: &str) -> Option<&Container> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn assigned(&self, uri: &str) -> Option<&ContainerId> {
        let url = Url::parse(uri).ok()?;
        if !matches!(url.scheme(), "https" | "http") {
            return None;
        }
        let url_host = url.host_str()?;
        let host = url_host.strip_suffix('.').unwrap_or(url_host);
        let (id, _) = self
            .rules()
            .filter(|(_, site)| site_matches(host, site))
            .max_by_key(|(_, site)| site.len())?;
        Some(id)
    }

    pub fn rules(&self) -> impl Iterator<Item = (&ContainerId, &str)> {
        self.entries
            .iter()
            .flat_map(|entry| entry.sites.iter().map(|site| (&entry.id, site.as_str())))
    }
}

impl Container {
    pub fn draft() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            color: ContainerColor::Blue,
            icon: "fingerprint".into(),
            sites: Vec::new(),
            proxy: None,
            user_agent: String::new(),
        }
    }
}

fn validate_proxy(proxy: Option<&str>) -> Result<(), String> {
    let Some(proxy) = proxy else { return Ok(()) };
    let url = Url::parse(proxy).map_err(|_| "Enter an HTTP or SOCKS5 proxy URL.")?;
    let supported = matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h");
    if !supported || url.host().is_none() || url.port_or_known_default().is_none() {
        return Err("Enter an HTTP or SOCKS5 proxy URL with a host and port.".into());
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err("A proxy URL cannot include a path, query or fragment.".into());
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn normalize_sites(sites: &mut [String], known: &mut HashSet<String>) -> Result<(), String> {
    for site in sites {
        let host = normalize_site(site).ok_or_else(|| format!("invalid site {site:?}"))?;
        if !known.insert(host.clone()) {
            return Err(format!("site {host:?} has more than one rule"));
        }
        *site = host;
    }
    Ok(())
}

fn normalize_site(site: &str) -> Option<String> {
    let host = Host::parse(site).ok()?.to_string();
    let host = host.strip_suffix('.').unwrap_or(&host);
    let valid_domain = host.split('.').all(valid_id);
    let ipv6 = host.starts_with('[');
    (valid_domain || ipv6).then(|| host.to_owned())
}

fn site_matches(host: &str, site: &str) -> bool {
    host == site
        || host
            .strip_suffix(site)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

#[cfg(test)]
#[path = "containers/invariant_fuzz.rs"]
mod invariant_fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_config_is_reported_and_left_untouched() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("containers.toml");
        fs::write(&path, b"name = \"\xff\"\n").unwrap();
        let error = Containers::load_or_create(&path).unwrap_err();
        assert!(error.starts_with("read "), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"name = \"\xff\"\n");
    }

    #[test]
    fn assigned_site_takes_precedence_over_requested_container_except_for_agent_tabs() {
        let config = Containers::parse(
            r#"
[[container]]
id = "work"
name = "Work"
color = "blue"
icon = "briefcase"
sites = ["work.example"]

[[container]]
id = "personal"
name = "Personal"
color = "green"
icon = "fingerprint"
"#,
        )
        .unwrap();
        let cases = [
            (
                Some("https://mail.work.example/"),
                Some("personal"),
                Some("work"),
            ),
            (Some("https://mail.work.example/"), None, Some("work")),
            (
                Some("https://unassigned.example/"),
                Some("personal"),
                Some("personal"),
            ),
            (Some("https://unassigned.example/"), None, None),
            (None, Some("personal"), Some("personal")),
            (
                Some("https://mail.work.example/"),
                Some("agent"),
                Some("agent"),
            ),
            (
                Some("https://unassigned.example/"),
                Some("agent"),
                Some("agent"),
            ),
        ];
        for (url, requested, expected) in cases {
            let result = config.route(url, requested.map(String::from));
            assert_eq!(result.as_deref(), expected, "{url:?}, {requested:?}");
        }
    }

    #[test]
    fn loading_adds_and_saves_the_agent_identity_once() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("containers.toml");
        fs::write(
            &path,
            "[[container]]\nid = \"work\"\nname = \"Work\"\ncolor = \"blue\"\nicon = \"briefcase\"\n",
        )
        .unwrap();
        let loaded = Containers::load_or_create(&path).unwrap();
        let ids: Vec<_> = loaded
            .entries()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, ["work", AGENT_CONTAINER]);
        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(Containers::parse(&saved).unwrap(), loaded);
        // A renamed Agent identity is kept as the user saved it.
        let renamed = saved.replace("name = \"Agent\"", "name = \"Robots\"");
        fs::write(&path, &renamed).unwrap();
        assert_eq!(
            Containers::load_or_create(&path)
                .unwrap()
                .find(AGENT_CONTAINER)
                .unwrap()
                .name,
            "Robots"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), renamed);
    }

    const CONFIG: &str = r#"
[[container]]
id = "google"
name = "Google"
color = "orange"
icon = "fingerprint"
sites = ["google.com", "youtube.com", "bücher.example"]

[[container]]
id = "accounts"
name = "Google Accounts"
color = "turquoise"
icon = "briefcase"
sites = ["ACCOUNTS.GOOGLE.COM.", "127.0.0.1"]
"#;

    #[test]
    fn routes_exact_hosts_and_subdomains_to_the_most_specific_rule() {
        let config = Containers::parse(CONFIG).unwrap();
        let cases = [
            ("https://google.com", Some("google")),
            ("http://MAIL.google.com:8000/x", Some("google")),
            ("https://www.accounts.google.com.", Some("accounts")),
            ("https://bücher.example/", Some("google")),
            ("http://127.0.0.1:8000/", Some("accounts")),
            ("https://notgoogle.com/", None),
            ("https://google.com.example/", None),
            ("https://google.com../", None),
            ("https://google.com@unassigned.example/", None),
            ("file:///google.com", None),
            ("ftp://google.com/", None),
        ];
        for (uri, expected) in cases {
            assert_eq!(config.assigned(uri).map(String::as_str), expected, "{uri}");
        }
    }

    #[test]
    fn round_trips_container_config_and_creates_a_template() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("browser/containers.toml");
        let template = Containers::load_or_create(&path).unwrap();
        let ids: Vec<_> = template
            .entries()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, [AGENT_CONTAINER]);
        let mut config = Containers::parse(CONFIG).unwrap();
        config.ensure_agent();
        config.save(&path).unwrap();
        assert_eq!(Containers::load_or_create(&path).unwrap(), config);
    }

    #[test]
    fn container_proxy_keeps_encoded_credentials_and_ipv6_port_after_reload() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("containers.toml");
        let mut config = Containers::default();
        let proxy = "socks5h://fixture:p%40ss%3Aword@[2001:db8::42]:1080";
        let id = config
            .edit(Container {
                name: "Research".into(),
                proxy: Some(proxy.into()),
                ..Container::draft()
            })
            .unwrap();
        config.save(&path).unwrap();

        let mut reopened = Containers::load_or_create(&path).unwrap();
        let mut edited = reopened.find(&id).unwrap().clone();
        assert_eq!(edited.proxy.as_deref(), Some(proxy));
        edited.proxy = Some(format!("{proxy}/unexpected"));
        let error = reopened.edit(edited.clone()).unwrap_err();
        assert_eq!(
            error,
            "A proxy URL cannot include a path, query or fragment."
        );
        assert_eq!(reopened.find(&id).unwrap().proxy.as_deref(), Some(proxy));

        reopened.remove(&id).unwrap();
        let before = reopened.clone();
        edited.proxy = None;
        assert!(reopened.edit(edited).is_err());
        assert_eq!(reopened, before);
    }

    #[test]
    fn proxy_needs_an_explicit_socks_port_and_no_fragment() {
        let address = "Enter an HTTP or SOCKS5 proxy URL with a host and port.";
        let extra = "A proxy URL cannot include a path, query or fragment.";
        // HTTP has a default port; SOCKS5 does not.
        assert_eq!(super::validate_proxy(Some("http://proxy.test")), Ok(()));
        assert_eq!(
            super::validate_proxy(Some("socks5://proxy.test")),
            Err(address.into())
        );
        assert_eq!(
            super::validate_proxy(Some("http://proxy.test:3128/#tag")),
            Err(extra.into())
        );
        assert_eq!(
            super::validate_proxy(Some("socks5h://proxy.test:1080?user=a")),
            Err(extra.into())
        );
        // A host and port do not make other schemes usable proxies.
        assert_eq!(
            super::validate_proxy(Some("ftp://proxy.test:21")),
            Err(address.into())
        );
    }

    #[test]
    fn edited_containers_keep_ids_across_reload_and_retired_ids_are_not_reused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("containers.toml");
        let mut config = Containers::default();
        let mut entry = Container::draft();
        entry.name = "Zulu".into();
        entry.proxy = Some("http://127.0.0.1:5080".into());
        let first = config.edit(entry).unwrap();
        let mut entry = Container::draft();
        // Sorting ignores case: "alpha" sorts before "Zulu".
        entry.name = "alpha".into();
        let second = config.edit(entry).unwrap();
        config.set_site("EXAMPLE.ORG.", Some(&first)).unwrap();
        config.set_site("example.org", Some(&second)).unwrap();
        assert_eq!(
            config.assigned("https://docs.example.org/").unwrap(),
            &second
        );
        assert_eq!(config.ordered(true)[0].id, second);
        assert_eq!(config.ordered(false)[0].id, first);
        config.remove(&first).unwrap();
        // Loading adds the permanent Agent identity.
        config.ensure_agent();
        config.save(&path).unwrap();
        let mut reopened = Containers::load_or_create(&path).unwrap();
        assert_eq!(reopened, config);
        let mut entry = Container::draft();
        entry.name = "Replacement".into();
        assert_ne!(reopened.edit(entry).unwrap(), first);
    }

    #[test]
    fn preserving_generated_ids_prevents_reuse_after_loading_older_config() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("containers.toml");
        let mut current = Containers::default();
        let first = current
            .edit(Container {
                name: "Personal".into(),
                ..Container::draft()
            })
            .unwrap();
        current.save(&path).unwrap();

        let retired = current
            .edit(Container {
                name: "Work".into(),
                ..Container::draft()
            })
            .unwrap();
        current.remove(&retired).unwrap();

        let mut reloaded = Containers::load_or_create(&path).unwrap();
        reloaded.preserve_generated_ids(&current);
        let replacement = reloaded
            .edit(Container {
                name: "Research".into(),
                ..Container::draft()
            })
            .unwrap();

        assert_ne!(replacement, retired);
        assert_eq!(reloaded.find(&first).unwrap().name, "Personal");
        assert!(reloaded.find(&retired).is_none());
        assert_eq!(reloaded.find(&replacement).unwrap().name, "Research");
    }

    #[test]
    fn generated_ids_skip_taken_ids_and_never_move_backwards() {
        let named = |name: &str| Container {
            name: name.into(),
            ..Container::draft()
        };
        // A hand-written entry already uses the next generated ID.
        let mut config = Containers::parse(
            "[[container]]\nid = \"identity-1\"\nname = \"Manual\"\ncolor = \"red\"\nicon = \"fingerprint\"\n",
        )
        .unwrap();
        assert_eq!(config.edit(named("New")).unwrap(), "identity-2");

        // A restored backup that generated more IDs keeps its own counter.
        let mut restored = config.clone();
        let retired = restored.edit(named("Retired")).unwrap();
        restored.remove(&retired).unwrap();
        restored.preserve_generated_ids(&config);
        assert_eq!(restored.edit(named("Next")).unwrap(), "identity-4");
    }

    #[test]
    fn removing_an_exact_site_rule_keeps_parent_and_unrelated_routes_after_reload() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("containers.toml");
        let mut config = Containers::parse(CONFIG).unwrap();
        let subdomain = "https://www.accounts.google.com/";
        let assignment = |config: &Containers, uri| config.assigned(uri).cloned();
        assert_eq!(assignment(&config, subdomain).as_deref(), Some("accounts"));

        config.set_site("ACCOUNTS.GOOGLE.COM.", None).unwrap();
        config.save(&path).unwrap();
        let reopened = Containers::load_or_create(&path).unwrap();

        assert_eq!(assignment(&reopened, subdomain).as_deref(), Some("google"));
        assert_eq!(
            assignment(&reopened, "https://google.com/").as_deref(),
            Some("google")
        );
        assert_eq!(
            assignment(&reopened, "http://127.0.0.1:8000/").as_deref(),
            Some("accounts")
        );
    }

    #[test]
    fn rejecting_an_unknown_container_keeps_the_existing_site_assignment() {
        let mut config = Containers::parse(CONFIG).unwrap();
        let before = config.clone();
        let subdomain = "https://www.accounts.google.com/";
        assert_eq!(
            config.assigned(subdomain).map(String::as_str),
            Some("accounts")
        );

        let error = config
            .set_site("ACCOUNTS.GOOGLE.COM.", Some("missing"))
            .unwrap_err();

        assert_eq!(error, "Unknown container.");
        assert_eq!(
            config.assigned(subdomain).map(String::as_str),
            Some("accounts")
        );
        assert_eq!(config, before);
    }

    #[test]
    fn rejecting_a_duplicate_site_keeps_the_original_container() {
        let mut config = Containers::parse(CONFIG).unwrap();
        let mut edited = config.find("accounts").unwrap().clone();
        edited.name = "Renamed".into();
        edited.sites = vec!["GOOGLE.COM.".into()];

        let error = config.edit(edited).unwrap_err();

        assert_eq!(error, "site \"google.com\" has more than one rule");
        assert_eq!(config, Containers::parse(CONFIG).unwrap());
    }

    #[test]
    fn rejecting_a_new_container_does_not_consume_its_id() {
        let mut config = Containers::default();
        let mut draft = Container::draft();
        assert_eq!(
            config.edit(draft.clone()).unwrap_err(),
            "Enter a container name."
        );
        assert!(config.entries().is_empty());
        draft.name = "  ".into();
        assert_eq!(
            config.edit(draft.clone()).unwrap_err(),
            "Enter a container name."
        );

        draft.name = "Research".into();
        let id = config.edit(draft).unwrap();
        assert_eq!(id, "identity-1");
        assert_eq!(config.find(&id).unwrap().name, "Research");
    }

    #[test]
    fn rejects_unsafe_ids_and_ambiguous_site_rules() {
        for text in [
            CONFIG.replace("id = \"google\"", "id = \"../../google\""),
            CONFIG.replace("id = \"accounts\"", "id = \"google\""),
            CONFIG.replace("ACCOUNTS.GOOGLE.COM.", "GOOGLE.COM."),
            CONFIG.replace("google.com\",", "google.com/path\","),
        ] {
            assert!(Containers::parse(&text).is_err());
        }
    }

    #[test]
    fn underscore_ids_and_ipv6_site_rules_are_valid() {
        let config =
            Containers::parse(&CONFIG.replace("id = \"google\"", "id = \"work_2\"")).unwrap();
        assert!(config.find("work_2").is_some());
        let mut config = Containers::parse(CONFIG).unwrap();
        config.set_site("[::1]", Some("google")).unwrap();
        assert_eq!(
            config
                .assigned("http://[::1]:8080/admin")
                .map(String::as_str),
            Some("google")
        );
    }
}
