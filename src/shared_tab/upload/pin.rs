//! Manual trusted Pi pin: parse and persistence only.
//!
//! The file holds the host id and the Ed25519 public key of the trusted Pi
//! session, plus the SHA-256 fingerprint of that key for display matching.
//! A pin is only ever created from a manually supplied, trusted string;
//! unreadable or malformed data is never overwritten.

use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine as _,
};
use sha2::{Digest as _, Sha256};
use std::{
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
};

const INVALID: &str = "invalid pin";
const PIN_FILE: &str = "signed-picker-pin.txt";
const MAX_PIN_BYTES: u64 = 4096;
const KEY_LEN: usize = 32;
const FINGERPRINT_LEN: usize = 43;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Pin {
    pub host: String,
    pub fingerprint: String,
    pub key: [u8; KEY_LEN],
}

impl std::fmt::Debug for Pin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Pin")
            .field("host", &self.host)
            .field("fingerprint", &self.fingerprint)
            .field("key", &"<redacted>")
            .finish()
    }
}

impl Pin {
    pub fn parse(input: &str) -> Result<Pin, String> {
        let body = input.strip_suffix('\n').unwrap_or(input);
        let mut lines = body.split('\n');
        let fingerprint_line = lines.next().ok_or(INVALID)?;
        let key_line = lines.next().ok_or(INVALID)?;
        if lines.next().is_some() {
            return Err(INVALID.into());
        }
        let fingerprint = fingerprint_line
            .strip_prefix("SHA256:")
            .filter(|value| value.len() == FINGERPRINT_LEN)
            .ok_or(INVALID)?;
        let digest = STANDARD_NO_PAD.decode(fingerprint).map_err(|_| INVALID)?;
        if digest.len() != KEY_LEN || STANDARD_NO_PAD.encode(&digest) != fingerprint {
            return Err(INVALID.into());
        }
        let mut parts = key_line.split(' ');
        let tag = parts.next().ok_or(INVALID)?;
        let key_text = parts.next().ok_or(INVALID)?;
        let host = parts.next().ok_or(INVALID)?;
        if parts.next().is_some() || tag != "ed25519" || !valid_host(host) {
            return Err(INVALID.into());
        }
        let decoded = STANDARD.decode(key_text).map_err(|_| INVALID)?;
        if decoded.len() != KEY_LEN || STANDARD.encode(&decoded) != key_text {
            return Err(INVALID.into());
        }
        let mut key = [0u8; KEY_LEN];
        key.copy_from_slice(&decoded);
        if Sha256::digest(key) != digest.as_slice() {
            return Err(INVALID.into());
        }
        Ok(Pin {
            host: host.to_owned(),
            fingerprint: fingerprint.to_owned(),
            key,
        })
    }

    pub fn load() -> Result<Option<Pin>, String> {
        load_from(&pin_path())
    }

    pub fn save(&self) -> Result<(), String> {
        save_to(&pin_path(), self)
    }
}

fn pin_path() -> PathBuf {
    crate::prefs::Prefs::default_path().with_file_name(PIN_FILE)
}

fn load_from(path: &Path) -> Result<Option<Pin>, String> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(_) => return Err("unreadable pin".into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_PIN_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "unreadable pin")?;
    if bytes.len() as u64 > MAX_PIN_BYTES {
        return Err(INVALID.into());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| INVALID)?;
    Pin::parse(text).map(Some)
}

fn save_to(path: &Path, pin: &Pin) -> Result<(), String> {
    let canonical = Pin::parse(&pin.to_string()).map_err(|_| INVALID)?;
    if canonical.host != pin.host
        || canonical.fingerprint != pin.fingerprint
        || canonical.key != pin.key
    {
        return Err(INVALID.into());
    }
    match load_from(path) {
        Ok(_) => {}
        Err(_) => return Err("unreadable pin".into()),
    }
    let content = format!(
        "SHA256:{}\ned25519 {} {}\n",
        pin.fingerprint,
        STANDARD.encode(pin.key),
        pin.host
    );
    crate::session::write_atomic(path, |file| Ok(file.write_all(content.as_bytes())?))
        .map_err(|_| "unwritable pin".to_string())
}

impl std::fmt::Display for Pin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "SHA256:{}\ned25519 {} {}",
            self.fingerprint,
            STANDARD.encode(self.key),
            self.host
        )
    }
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.contains("..")
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        && host
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && host
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, 27, 28, 29, 30, 31,
    ];
    const KEY_TEXT: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    const FINGERPRINT: &str = "Yw3NKWbEM2aRElRIu7JbT/QSpJxzLbLIq8G4WBvXEN0";

    fn valid() -> String {
        format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso")
    }

    fn pin_with_key(key: [u8; 32]) -> Pin {
        Pin {
            host: "aso".into(),
            fingerprint: STANDARD_NO_PAD.encode(Sha256::digest(key)),
            key,
        }
    }

    #[test]
    fn parses_the_strict_two_line_form_with_or_without_final_newline() {
        let pin = Pin::parse(&valid()).unwrap();
        assert_eq!(pin.host, "aso");
        assert_eq!(pin.fingerprint, FINGERPRINT);
        assert_eq!(pin.key, KEY);
        assert_eq!(Pin::parse(&format!("{}\n", valid())).unwrap(), pin);
        assert_eq!(pin.to_string(), valid());
    }

    #[test]
    fn rejects_mismatched_and_noncanonical_fingerprints() {
        let mismatched = format!("SHA256:{}\ned25519 {KEY_TEXT} aso", "A".repeat(43));
        let padded = format!("SHA256:{FINGERPRINT}=\ned25519 {KEY_TEXT} aso");
        let noncanonical = format!(
            "SHA256:{}1\ned25519 {KEY_TEXT} aso",
            &FINGERPRINT[..FINGERPRINT.len() - 1]
        );
        let wrong_tag = format!("sha256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso");
        for input in [mismatched, padded, noncanonical, wrong_tag] {
            assert_eq!(Pin::parse(&input).unwrap_err(), INVALID, "{input:?}");
        }
    }

    #[test]
    fn rejects_malformed_keys_hosts_and_line_counts() {
        let unpadded_key = KEY_TEXT.trim_end_matches('=');
        let short_key = STANDARD.encode([0u8; 31]);
        let cases = [
            format!("SHA256:{FINGERPRINT}\ned25519 {unpadded_key} aso"),
            format!("SHA256:{FINGERPRINT}\ned25519 {short_key} aso"),
            format!("SHA256:{FINGERPRINT}\ned25519  {KEY_TEXT} aso"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT}  aso"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso "),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT}"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso extra"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso\n"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso\nextra"),
            format!("SHA256:{FINGERPRINT}\r\ned25519 {KEY_TEXT} aso"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso\r"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso/path"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} -aso"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso-"),
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} a..b"),
            format!(
                "SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} {}",
                "a".repeat(254)
            ),
            String::new(),
            format!("SHA256:{FINGERPRINT}"),
            format!("\n{}", valid()),
            format!("{}\n\n", valid()),
        ];
        for input in cases {
            assert_eq!(Pin::parse(&input).unwrap_err(), INVALID, "{input:?}");
        }
    }

    #[test]
    fn accepts_hosts_with_interior_separators() {
        for host in ["a", "a-b_c.d", "host-1.example.com"] {
            let input = format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} {host}");
            assert_eq!(Pin::parse(&input).unwrap().host, host);
        }
    }

    #[test]
    fn pin_path_is_a_non_exported_sibling_of_prefs() {
        let prefs = crate::prefs::Prefs::default_path();
        assert_eq!(pin_path().parent(), prefs.parent());
        assert_eq!(pin_path().file_name(), Some(std::ffi::OsStr::new(PIN_FILE)));
        assert_ne!(pin_path(), prefs);
    }

    #[test]
    fn load_returns_none_when_absent_and_errors_without_consuming_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PIN_FILE);
        assert_eq!(load_from(&path).unwrap(), None);

        fs::write(&path, "garbage").unwrap();
        assert_eq!(load_from(&path).unwrap_err(), INVALID);
        assert_eq!(fs::read(&path).unwrap(), b"garbage");

        fs::write(&path, [0xffu8; 16]).unwrap();
        assert_eq!(load_from(&path).unwrap_err(), INVALID);
        assert_eq!(fs::read(&path).unwrap(), [0xffu8; 16]);

        fs::write(&path, vec![b'a'; (MAX_PIN_BYTES + 1) as usize]).unwrap();
        assert_eq!(load_from(&path).unwrap_err(), INVALID);
    }

    #[test]
    fn save_never_overwrites_an_unreadable_existing_pin() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PIN_FILE);
        fs::write(&path, "garbage").unwrap();
        let pin = pin_with_key(KEY);
        assert_eq!(save_to(&path, &pin).unwrap_err(), "unreadable pin");
        assert_eq!(fs::read(&path).unwrap(), b"garbage");
    }

    #[test]
    fn save_rejects_pins_that_do_not_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PIN_FILE);
        let mut wrong_fingerprint = pin_with_key(KEY);
        wrong_fingerprint.fingerprint = "A".repeat(43);
        let mut bad_host = pin_with_key(KEY);
        bad_host.host = "bad/host".into();
        for pin in [wrong_fingerprint, bad_host] {
            assert_eq!(save_to(&path, &pin).unwrap_err(), INVALID);
        }
        assert!(!path.exists());
    }

    #[test]
    fn save_then_load_round_trips_and_replaces_a_valid_pin() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join(PIN_FILE);
        let first = pin_with_key(KEY);
        save_to(&path, &first).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("{}\n", first.to_string()));
        assert!(!text.contains("aso/path"));
        assert_eq!(load_from(&path).unwrap(), Some(first));

        let second = pin_with_key([9u8; 32]);
        save_to(&path, &second).unwrap();
        assert_eq!(load_from(&path).unwrap(), Some(second));
    }

    #[test]
    fn errors_and_debug_never_contain_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PIN_FILE);
        fs::write(
            &path,
            format!("SHA256:{FINGERPRINT}\ned25519 {KEY_TEXT} aso"),
        )
        .unwrap();
        let pin = load_from(&path).unwrap().unwrap();
        let rendered = format!("{pin:?}");
        assert!(!rendered.contains(KEY_TEXT));
        assert!(!rendered.contains(FINGERPRINT.trim_end_matches('=').get(0..4).unwrap()));
        assert!(rendered.contains("<redacted>"));

        let mut broken = pin.clone();
        broken.host = "bad/host".into();
        let error = save_to(&path, &broken).unwrap_err();
        assert!(!error.contains(KEY_TEXT));
    }
}
