//! Named identities and the site rules in `containers.toml`.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

pub type ContainerId = String;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContainerColor {
    Blue,
    Turquoise,
    Green,
    Yellow,
    Orange,
    Red,
    Pink,
    Purple,
    Toolbar,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Container {
    pub id: ContainerId,
    pub name: String,
    pub color: ContainerColor,
    pub icon: String,
    #[serde(default)]
    sites: Vec<String>,
}

#[derive(Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Containers {
    #[serde(default, rename = "container", skip_serializing_if = "Vec::is_empty")]
    entries: Vec<Container>,
}

const TEMPLATE: &str = "# Edit this file and restart the browser to apply changes.\n\
# [[container]]\n\
# id = \"google\"\n\
# name = \"Google\"\n\
# color = \"orange\"\n\
# icon = \"fingerprint\"\n\
# sites = [\"google.com\", \"youtube.com\"]\n";

impl Containers {
    pub fn load_or_create(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let config = Self::default();
                config.save(path)?;
                Ok(config)
            }
            Err(error) => Err(format!("read {}: {error}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text =
            toml::to_string_pretty(self).map_err(|error| format!("encode containers: {error}"))?;
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)
                .map_err(|error| format!("create {}: {error}", directory.display()))?;
        }
        fs::write(path, format!("{TEMPLATE}\n{text}"))
            .map_err(|error| format!("write {}: {error}", path.display()))
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        let mut ids = HashSet::new();
        let mut sites = HashSet::new();
        for entry in &mut config.entries {
            if !valid_id(&entry.id) || !ids.insert(entry.id.clone()) {
                return Err(format!("invalid or duplicate container id {:?}", entry.id));
            }
            normalize_sites(&mut entry.sites, &mut sites)?;
        }
        Ok(config)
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
mod tests {
    use super::*;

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
        ];
        for (uri, expected) in cases {
            assert_eq!(config.assigned(uri).map(String::as_str), expected, "{uri}");
        }
    }

    #[test]
    fn round_trips_container_config_and_creates_a_template() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("browser/containers.toml");
        assert!(
            Containers::load_or_create(&path)
                .unwrap()
                .entries()
                .is_empty()
        );
        let config = Containers::parse(CONFIG).unwrap();
        config.save(&path).unwrap();
        assert_eq!(Containers::load_or_create(&path).unwrap(), config);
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
}
