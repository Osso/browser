//! EasyList element hiding, separate from container navigation rules.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;
use sha2::{Digest, Sha256};
use wpe_webkit::{UserContentFilter, UserContentFilterError, UserContentFilterStore};

const RULES: &str = include_str!("../../assets/easylist/cosmetic-rules.json");
const EXCEPTIONS: &str = include_str!("../../assets/easylist/disabled-domains.json");

fn frame_url(host: &str) -> String {
    // EasyList's literal host scope includes subdomains, not look-alike suffixes.
    // Subdomain labels may hold any character a WHATWG host allows (for example `~`),
    // and WebKit keeps any userinfo in the frame URL.
    format!(
        r"^https?://([^/@]*@)?([^./:?#@]+\.)*{}\.?[:/]",
        host.replace('.', r"\.")
    )
}

fn webkit_rules() -> Result<Vec<u8>, serde_json::Error> {
    webkit_rules_from_assets(RULES, EXCEPTIONS)
}

fn webkit_rules_from_assets(rules: &str, exceptions: &str) -> Result<Vec<u8>, serde_json::Error> {
    let domains: BTreeMap<&str, Vec<String>> = serde_json::from_str(rules)?;
    let exceptions: Vec<&str> = serde_json::from_str(exceptions)?;
    let mut rules = Vec::with_capacity(domains.len() + 1);
    for (host, selectors) in domains {
        rules.push(json!({
            "trigger": {"url-filter": ".*", "if-frame-url": [frame_url(host)]},
            "action": {"type": "css-display-none", "selector": selectors.join(",")}
        }));
    }
    if !exceptions.is_empty() {
        rules.push(json!({
            "trigger": {"url-filter": ".*", "if-frame-url": exceptions.into_iter().map(frame_url).collect::<Vec<_>>()},
            "action": {"type": "ignore-previous-rules"}
        }));
    }
    serde_json::to_vec(&rules)
}

#[cfg(test)]
mod parser_fuzz;

pub(super) async fn load(cache: &Path) -> Result<UserContentFilter, String> {
    let source =
        webkit_rules().map_err(|error| format!("decode bundled EasyList rules: {error}"))?;
    let key = format!("easylist-{:x}", Sha256::digest(&source));
    let path = cache.join("cosmetic-rules");
    let store =
        UserContentFilterStore::new(path.to_str().ok_or("invalid cosmetic rule cache path")?);
    match store.load_future(&key).await {
        Ok(filter) => Ok(filter),
        Err(error) if error.matches(UserContentFilterError::NotFound) => store
            .save_future(&key, &glib::Bytes::from_owned(source))
            .await
            .map_err(|error| format!("compile bundled EasyList rules: {error}")),
        Err(error) => Err(format!("load compiled EasyList rules: {error}")),
    }
}
