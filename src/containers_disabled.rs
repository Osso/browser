//! Empty container configuration used when the `containers` feature is off.
//!
//! No file is read or written and no container is ever found, so every tab
//! uses the shared default session.

use std::path::Path;

use serde::{Deserialize, Serialize};

pub type ContainerId = String;

/// The identity of tabs in the Agent panel. Site rules never move tabs into or out of it.
pub const AGENT_CONTAINER: &str = "agent";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Container {
    pub id: ContainerId,
    pub name: String,
    pub color: crate::colors::ContainerColor,
    pub icon: String,
    pub sites: Vec<String>,
    pub proxy: Option<String>,
    pub user_agent: String,
}

impl Default for Container {
    fn default() -> Self {
        Self::draft()
    }
}

impl Container {
    pub fn draft() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            color: crate::colors::ContainerColor::Blue,
            icon: "fingerprint".into(),
            sites: Vec::new(),
            proxy: None,
            user_agent: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Containers {
    entries: Vec<Container>,
}

impl Containers {
    pub fn load_or_create(_path: &Path) -> Result<Self, String> {
        Ok(Self::default())
    }

    pub(crate) fn ensure_agent(&mut self) -> bool {
        false
    }

    /// The container a load of `url` uses when `requested` was asked for. A site rule
    /// overrides the request, except that Agent tabs keep their own identity.
    pub fn route(&self, _url: Option<&str>, requested: Option<ContainerId>) -> Option<ContainerId> {
        requested.filter(|id| id == AGENT_CONTAINER)
    }

    pub fn save(&self, _path: &Path) -> Result<(), String> {
        Ok(())
    }

    pub(crate) fn parse(_text: &str) -> Result<Self, String> {
        Err("containers are disabled".into())
    }

    pub(crate) fn validate(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// Apply an edit only if the resulting configuration is valid.
    pub fn edit(&mut self, entry: Container) -> Result<ContainerId, String> {
        Err(format!("unknown container {:?}", entry.id))
    }

    /// Removes an identity; the Agent identity is permanent.
    pub fn remove(&mut self, _id: &str) -> Result<(), String> {
        Ok(())
    }

    pub(crate) fn preserve_generated_ids(&mut self, _current: &Self) {}

    pub fn set_site(&mut self, _host: &str, _container: Option<&str>) -> Result<(), String> {
        Err("containers are disabled".into())
    }

    pub fn ordered(&self, _sort: bool) -> Vec<&Container> {
        Vec::new()
    }

    pub fn entries(&self) -> &[Container] {
        &[]
    }

    pub fn find(&self, _id: &str) -> Option<&Container> {
        None
    }

    pub fn assigned(&self, _uri: &str) -> Option<&ContainerId> {
        None
    }

    pub fn rules(&self) -> impl Iterator<Item = (&ContainerId, &str)> {
        self.entries
            .iter()
            .flat_map(|entry| entry.sites.iter().map(|site| (&entry.id, site.as_str())))
    }
}
