//! Empty container configuration used when the `containers` feature is off.
//!
//! No file is read or written and no container is ever found, so every tab
//! uses the shared default session.

pub type ContainerId = String;

/// The identity of tabs in the Agent panel. Site rules never move tabs into or out of it.
pub const AGENT_CONTAINER: &str = "agent";

#[derive(Clone, Debug, Default)]
pub struct Containers {}

impl Containers {
    pub fn find(&self, _id: &str) -> Option<()> {
        None
    }
}
