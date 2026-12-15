use super::*;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use openssl::{pkey::Private, sign::Signer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn fingerprint(key: &PKey<Private>) -> String {
    format!(
        "SHA256:{}",
        STANDARD_NO_PAD.encode(Sha256::digest(key.raw_public_key().unwrap()))
    )
}
pub(in crate::shared_tab) fn signer() -> (PKey<Private>, Pin) {
    let key = PKey::generate_ed25519().unwrap();
    let pin = Pin {
        host: "test".into(),
        fingerprint: fingerprint(&key),
        key: key.raw_public_key().unwrap().try_into().unwrap(),
    };
    (key, pin)
}
fn claims(key: &PKey<Private>, op: &Value) -> Value {
    let issued = now();
    let mut nonce = [0; 16];
    openssl::rand::rand_bytes(&mut nonce).unwrap();
    json!({"v":1,"host":"test","fingerprint":fingerprint(key),"verifier":"browser","capability":"browser","sessionId":"s1","sessionName":"Fixture","rootRef":"test/s1","op":op,"nonce":B64.encode(nonce),"issuedAtMs":issued,"expiresAtMs":issued+60000})
}
fn signed(key: &PKey<Private>, body: &Value) -> String {
    let bytes = serde_json::to_vec_pretty(body).unwrap();
    let signature = Signer::new_without_digest(key)
        .unwrap()
        .sign_oneshot_to_vec(&[DOMAIN, &bytes].concat())
        .unwrap();
    format!("pcap1.{}.{}", B64.encode(bytes), B64.encode(signature))
}
pub(in crate::shared_tab) fn issue(key: &PKey<Private>, op: &Value) -> String {
    signed(key, &claims(key, op))
}
fn operation() -> Value {
    json!(Op::of(
        &json!({"tab":12,"instance":"browser1","command":"attach","argument":"{}"})
    ))
}
#[test]
fn authenticates_original_bytes_once_and_rejects_rotation() {
    initialize();
    let (key, pin) = signer();
    let op = operation();
    let token = issue(&key, &op);
    let pending = serde_json::from_value(op).unwrap();
    assert!(approve(&token, &pending, &signer().1).is_err());
    approve(&token, &pending, &pin).unwrap();
    assert_eq!(
        approve(&token, &pending, &pin).unwrap_err(),
        "capability nonce already used"
    );
}
#[test]
fn signed_fields_cannot_change_pending_destination_or_authority() {
    initialize();
    let (key, pin) = signer();
    let op = operation();
    let pending = serde_json::from_value(op.clone()).unwrap();
    let original = claims(&key, &op);
    for field in ["command", "tab", "instance", "argument", "extra"] {
        let mut body = original.clone();
        body["op"][field] = json!("changed");
        assert!(
            approve(&signed(&key, &body), &pending, &pin).is_err(),
            "{field}"
        );
    }
    for (field, value) in [
        ("v", json!(2)),
        ("host", json!("other")),
        ("verifier", json!("niri")),
        ("fingerprint", json!("other")),
        ("capability", json!("other")),
        ("nonce", json!("AA")),
        ("sessionId", json!("")),
        ("rootRef", json!("")),
        ("issuedAtMs", json!(0)),
        ("expiresAtMs", json!(0)),
        ("expiresAtMs", json!(now() + 120000)),
        ("extra", json!(true)),
    ] {
        let mut body = original.clone();
        body[field] = value;
        assert!(
            approve(&signed(&key, &body), &pending, &pin).is_err(),
            "{field}"
        );
    }
    assert!(approve(&signed(&key, &original), &pending, &pin).is_ok());
}
#[test]
fn checks_clock_skew_expiry_and_browser_restart() {
    let (key, pin) = signer();
    let op = operation();
    let pending = serde_json::from_value(op.clone()).unwrap();
    let mut body = claims(&key, &op);
    body["issuedAtMs"] = json!(10000);
    body["expiresAtMs"] = json!(70000);
    let parsed = authenticate(&signed(&key, &body), &pin).unwrap();
    for (start, time, valid) in [
        (1, 4999, false),
        (1, 5000, true),
        (10000, 70000, true),
        (10001, 20000, false),
        (1, 70001, false),
    ] {
        assert_eq!(parsed.validate(&pin, &pending, start, time).is_ok(), valid);
    }
}
#[test]
fn signs_absent_fields_as_none_and_hashes_the_exact_argument() {
    let op = Op::of(&json!({"command":"list","tab":0}));
    assert_eq!((op.tab.as_str(), op.instance.as_str()), ("0", "none"));
    // SHA-256 of the empty string.
    assert_eq!(
        op.argument,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let spaced = Op::of(&json!({"command":"open","tab":1,"argument":"a "}));
    assert_ne!(
        spaced.argument,
        Op::of(&json!({"command":"open","tab":1,"argument":"a"})).argument
    );
    assert_eq!(Op::of(&json!({"argument":"x"})).command, "none");
}
