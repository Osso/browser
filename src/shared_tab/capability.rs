//! Pi signs the original payload bytes. Every socket request carries one
//! single-use capability for its exact command, tab, instance and argument.
use super::pin::Pin;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use openssl::{
    pkey::{Id, PKey},
    sign::Verifier,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Op {
    pub command: String,
    pub tab: String,
    pub instance: String,
    /// Lowercase hex SHA-256 of the exact `argument` string.
    pub argument: String,
}

impl Op {
    /// Absent fields sign as `none`; a non-string field signs as its JSON text.
    pub(super) fn of(request: &Value) -> Self {
        let text = |name: &str| match request.get(name) {
            None => "none".to_owned(),
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
        };
        let argument = request
            .get("argument")
            .and_then(Value::as_str)
            .unwrap_or("");
        Self {
            command: text("command"),
            tab: text("tab"),
            instance: text("instance"),
            argument: format!("{:x}", Sha256::digest(argument.as_bytes())),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Claims {
    v: u8,
    host: String,
    fingerprint: String,
    verifier: String,
    capability: String,
    session_id: String,
    session_name: String,
    root_ref: String,
    op: Op,
    nonce: String,
    issued_at_ms: u64,
    expires_at_ms: u64,
}

const DOMAIN: &[u8] = b"pi-capability-v1\n";
static START: LazyLock<u64> = LazyLock::new(now);
static USED: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock predates Unix epoch")
        .as_millis() as u64
}
pub(crate) fn initialize() {
    LazyLock::force(&START);
}

fn authenticate(token: &str, pin: &Pin) -> Result<Claims, String> {
    let mut parts = token.split('.');
    let (Some("pcap1"), Some(body), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("invalid capability format".into());
    };
    let bytes = B64.decode(body).map_err(|_| "invalid payload encoding")?;
    let sig = B64
        .decode(signature)
        .map_err(|_| "invalid signature encoding")?;
    let key =
        PKey::public_key_from_raw_bytes(&pin.key, Id::ED25519).map_err(|_| "invalid pinned key")?;
    let valid = Verifier::new_without_digest(&key)
        .and_then(|mut v| v.verify_oneshot(&sig, &[DOMAIN, &bytes].concat()))
        .map_err(|_| "signature verification failed")?;
    if !valid {
        return Err("invalid signature for pinned Pi server".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "invalid capability fields".into())
}

impl Claims {
    fn validate(&self, pin: &Pin, op: &Op, start: u64, now: u64) -> Result<(), String> {
        if self.v != 1 {
            return Err("invalid capability version".into());
        }
        if self.host != pin.host || self.fingerprint != pin.fingerprint {
            return Err("Pi server pin mismatch".into());
        }
        if self.verifier != "browser" || self.capability != "browser" {
            return Err("wrong verifier or capability".into());
        }
        if self.session_id.is_empty() || self.session_name.is_empty() || self.root_ref.is_empty() {
            return Err("missing session identity".into());
        }
        if self.op != *op {
            return Err("operation mismatch".into());
        }
        if self.issued_at_ms < start {
            return Err("capability predates Browser".into());
        }
        if self.issued_at_ms > now.saturating_add(5000)
            || now > self.expires_at_ms
            || !matches!(
                self.expires_at_ms.checked_sub(self.issued_at_ms),
                Some(0..=60000)
            )
        {
            return Err("invalid capability time window".into());
        }
        if !matches!(B64.decode(&self.nonce),Ok(bytes) if bytes.len()==16) {
            return Err("invalid capability nonce".into());
        }
        Ok(())
    }
}

pub(super) fn approve(token: &str, op: &Op, pin: &Pin) -> Result<String, String> {
    let claims = authenticate(token, pin)?;
    let mut used = USED.lock().map_err(|_| "nonce store unavailable")?;
    let time = now();
    claims.validate(pin, op, *START, time)?;
    used.retain(|_, expiry| *expiry >= time);
    if used.contains_key(&claims.nonce) {
        return Err("capability nonce already used".into());
    }
    used.insert(claims.nonce, claims.expires_at_ms);
    Ok(claims.session_id)
}

#[cfg(test)]
pub(super) mod tests;
