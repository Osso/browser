#[path = "../security_key/device.rs"]
mod device;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::ffi::CStr;
use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const MAX_INPUT_BYTES: usize = 64 * 1024;
const MAX_CREDENTIALS: usize = 64;
const MAX_FIELD_BYTES: usize = 4096;
const ZENITY: &str = "/usr/bin/zenity";

#[derive(Deserialize)]
struct OriginInput {
    origin: String,
    #[serde(default)]
    create: bool,
    code: Option<String>,
}

#[derive(Clone, Deserialize)]
struct UsbRequest {
    origin: String,
    rp_id: String,
    client_data_hash: String,
    allow_credentials: Vec<String>,
    user_verification: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum UsbResult {
    Assertion {
        credential_id: String,
        authenticator_data: String,
        signature: String,
        user_handle: Option<String>,
    },
    Attestation {
        credential_id: String,
        authenticator_data: String,
        attestation_object: String,
        public_key: String,
        resident_key: bool,
    },
    Excluded,
    Denied,
    #[serde(skip)]
    PinRequired,
}

fn parse_json<T: for<'de> Deserialize<'de>>(input: &[u8]) -> Result<T> {
    ensure!(input.len() <= MAX_INPUT_BYTES, "helper input is too large");
    serde_json::from_slice(input).context("parse helper input")
}

fn read_json<T: for<'de> Deserialize<'de>>(reader: impl Read) -> Result<T> {
    let mut input = Vec::new();
    reader
        .take((MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .context("read helper input")?;
    parse_json(&input)
}

fn write_json(value: &impl Serialize) -> Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, value).context("encode helper reply")?;
    output.write_all(b"\n").context("write helper reply")
}

fn validate_origin(origin: &str) -> Result<()> {
    ensure!(!origin.is_empty(), "origin is empty");
    ensure!(origin.len() <= MAX_FIELD_BYTES, "origin is too long");
    Ok(())
}

fn validate_request(request: &UsbRequest) -> Result<()> {
    validate_origin(&request.origin)?;
    validate_rp_and_ids(&request.rp_id, &request.allow_credentials)?;
    ensure!(
        request.client_data_hash.len() <= MAX_FIELD_BYTES,
        "client data hash is too long"
    );
    ensure!(
        request.user_verification.len() <= MAX_FIELD_BYTES,
        "user verification value is too long"
    );
    Ok(())
}

fn validate_rp_and_ids(rp_id: &str, ids: &[String]) -> Result<()> {
    ensure!(!rp_id.is_empty(), "RP ID is empty");
    ensure!(rp_id.len() <= 253, "RP ID is too long");
    ensure!(ids.len() <= MAX_CREDENTIALS, "too many credential IDs");
    ensure!(
        ids.iter().all(|id| id.len() <= MAX_FIELD_BYTES),
        "credential ID is too long"
    );
    Ok(())
}

fn zenity(args: &[&str]) -> Result<Child> {
    Command::new(ZENITY)
        .args(args)
        .stdin(if args.first() == Some(&"--progress") {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("start native security-key dialog")
}

fn dialog(args: &[&str]) -> Result<Option<String>> {
    let output = zenity(args)?
        .wait_with_output()
        .context("wait for native dialog")?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(Some(dialog_value(output.stdout)?))
}

fn dialog_value(bytes: Vec<u8>) -> Result<String> {
    let mut text = String::from_utf8(bytes).context("invalid native dialog output")?;
    if text.ends_with('\n') {
        text.pop();
    }
    Ok(text)
}

fn chooser_text(input: &OriginInput) -> Result<(&'static str, String)> {
    let origin = &input.origin;
    if input.create {
        return Ok((
            "--title=Save a passkey",
            format!("Where do you want to save a passkey for {origin}?"),
        ));
    }
    let code = input.code.as_deref().context("missing browser code")?;
    ensure!(
        code.len() == 8 && code.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "invalid browser code"
    );
    Ok((
        "--title=Choose a sign-in method",
        format!("{origin}  Browser code: {code}"),
    ))
}

fn choose_provider(input: &OriginInput) -> Result<&'static str> {
    validate_origin(&input.origin)?;
    let (title, text) = chooser_text(input)?;
    let choice = zenity(&[
        "--question",
        "--no-markup",
        title,
        "--text",
        &text,
        "--ok-label=Enpass",
        "--extra-button=USB security key",
        "--cancel-label=Cancel",
    ])?
    .wait_with_output()
    .context("wait for provider choice")?;
    Ok(provider_selection(choice.status.code(), &choice.stdout))
}

fn provider_selection(status: Option<i32>, output: &[u8]) -> &'static str {
    // Zenity writes the extra button's label and exits with its cancel status.
    match (status, output) {
        (Some(1), b"USB security key\n") => "usb",
        (Some(0), b"") => "enpass",
        _ => "denied",
    }
}

fn list_devices(origin: &str) -> Result<Option<String>> {
    loop {
        let devices = device::devices()?;
        if devices.is_empty() {
            let text = format!(
                "No security key is present for {origin}. Insert a key, then choose Retry."
            );
            let Some(_) = dialog(&[
                "--question",
                "--no-markup",
                "--title=Security key",
                "--text",
                &text,
                "--ok-label=Retry",
                "--cancel-label=Cancel",
            ])?
            else {
                return Ok(None);
            };
            continue;
        }
        if devices.len() == 1 {
            return Ok(devices.into_iter().next());
        }
        let mut args = vec![
            "--list".to_owned(),
            "--no-markup".to_owned(),
            "--title=Choose security key".to_owned(),
            "--text".to_owned(),
            format!("Choose a key for {origin}. Then insert or touch it when asked."),
            "--column=Device".to_owned(),
        ];
        args.extend(devices);
        let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
        return Ok(dialog(&refs)?.filter(|path| !path.is_empty()));
    }
}

fn show_presence(origin: &str) -> Result<Child> {
    let text =
        format!("Using a security key for {origin}. Insert it and touch it when it flashes.");
    zenity(&[
        "--progress",
        "--pulsate",
        "--no-markup",
        "--title=Security key",
        "--text",
        &text,
        "--percentage=0",
        "--auto-close",
        "--cancel-label=Cancel",
    ])
}

struct Pin(Vec<u8>);

impl Pin {
    fn parse(bytes: Vec<u8>) -> Result<Self> {
        let mut pin = Self(bytes);
        if pin.0.last() == Some(&b'\n') {
            pin.0.pop();
        }
        ensure!((1..=63).contains(&pin.0.len()), "invalid PIN length");
        ensure!(
            std::str::from_utf8(&pin.0).is_ok() && !pin.0.contains(&0),
            "invalid PIN"
        );
        pin.0.push(0);
        Ok(pin)
    }

    fn as_c_str(&self) -> &CStr {
        CStr::from_bytes_with_nul(&self.0).expect("PIN validated at input")
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        // SAFETY: the PIN owns the writable buffer. Do not elide this wipe.
        unsafe { libc::explicit_bzero(self.0.as_mut_ptr().cast(), self.0.len()) };
    }
}

fn prompt_pin(origin: &str) -> Result<Option<Pin>> {
    let text = format!("Enter the security key PIN for {origin}.");
    let output = zenity(&[
        "--entry",
        "--hide-text",
        "--title=Security key PIN",
        "--text",
        &text,
    ])?
    .wait_with_output()
    .context("wait for security key PIN")?;
    if !output.status.success() || output.stdout == b"\n" {
        return Ok(None);
    }
    Pin::parse(output.stdout).map(Some)
}

enum WorkerEvent {
    Opened(device::CancelHandle),
    Done(Result<UsbResult>),
}

fn wait_for_key(
    path: String,
    operation: &device::Operation,
    pin: Option<Pin>,
) -> Result<UsbResult> {
    let mut progress = show_presence(operation.origin())?;
    let owned = operation.clone();
    let (sender, receiver) = mpsc::sync_channel(0);
    thread::spawn(move || {
        let result = owned.execute(&path, pin.as_ref().map(Pin::as_c_str), |cancel| {
            sender.send(WorkerEvent::Opened(cancel)).is_ok()
        });
        drop(pin);
        let _ = sender.send(WorkerEvent::Done(result));
    });
    monitor_key(&mut progress, receiver)
}

fn monitor_key(progress: &mut Child, receiver: mpsc::Receiver<WorkerEvent>) -> Result<UsbResult> {
    let mut pending: Option<device::CancelHandle> = None;
    loop {
        if progress
            .try_wait()
            .context("check security-key prompt")?
            .is_some()
        {
            if let Some(key) = pending {
                key.cancel();
            }
            return Ok(UsbResult::Denied);
        }
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(WorkerEvent::Opened(key)) => pending = Some(key),
            Ok(WorkerEvent::Done(result)) => {
                if progress.try_wait()?.is_some() {
                    return Ok(UsbResult::Denied);
                }
                progress.kill().context("close security-key prompt")?;
                progress.wait().context("wait for security-key prompt")?;
                return result;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                anyhow::bail!("security-key worker stopped")
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
    }
}

fn request_key(operation: device::Operation) -> Result<UsbResult> {
    let Some(path) = list_devices(operation.origin())? else {
        return Ok(UsbResult::Denied);
    };
    let reply = wait_for_key(path.clone(), &operation, None)?;
    if reply != UsbResult::PinRequired {
        return Ok(reply);
    }
    let Some(pin) = prompt_pin(operation.origin())? else {
        return Ok(UsbResult::Denied);
    };
    match wait_for_key(path, &operation, Some(pin))? {
        UsbResult::PinRequired => Ok(UsbResult::Denied),
        result => Ok(result),
    }
}

fn run() -> Result<()> {
    let mode = std::env::args()
        .nth(1)
        .context("expected choose, usb or create mode")?;
    match mode.as_str() {
        "choose" => {
            let input: OriginInput = read_json(io::stdin())?;
            write_json(&choose_provider(&input)?)
        }
        "usb" => {
            let request: UsbRequest = read_json(io::stdin())?;
            validate_request(&request)?;
            write_json(&request_key(device::Operation::Get(request))?)
        }
        "create" => {
            let request = read_json(io::stdin())?;
            let result = device::Operation::create(request).and_then(request_key);
            let reply = result.unwrap_or_else(|error| {
                eprintln!("security-key registration failed: {error:#}");
                UsbResult::Denied
            });
            write_json(&reply)
        }
        _ => anyhow::bail!("unknown helper mode"),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("security-key helper failed: {error:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_INPUT_BYTES, OriginInput, UsbResult, dialog_value, parse_json};

    #[test]
    fn matches_the_three_native_button_results() {
        assert_eq!(
            super::provider_selection(Some(1), b"USB security key\n"),
            "usb"
        );
        assert_eq!(super::provider_selection(Some(0), b""), "enpass");
        assert_eq!(super::provider_selection(Some(1), b""), "denied");
    }

    fn usb_request() -> super::UsbRequest {
        super::UsbRequest {
            origin: "https://example.test".into(),
            rp_id: "example.test".into(),
            client_data_hash: "AA".into(),
            allow_credentials: vec!["AQ".into()],
            user_verification: "preferred".into(),
        }
    }

    #[test]
    fn requests_are_bounded_before_any_device_is_touched() {
        use super::{MAX_CREDENTIALS, MAX_FIELD_BYTES, validate_request};
        assert!(validate_request(&usb_request()).is_ok());
        let long = "a".repeat(MAX_FIELD_BYTES + 1);
        let edits: [&dyn Fn(&mut super::UsbRequest); 8] = [
            &|request| request.origin.clear(),
            &|request| request.origin = long.clone(),
            &|request| request.rp_id.clear(),
            &|request| request.rp_id = "a".repeat(254),
            &|request| request.client_data_hash = long.clone(),
            &|request| request.allow_credentials = vec!["AQ".into(); MAX_CREDENTIALS + 1],
            &|request| request.allow_credentials.push(long.clone()),
            &|request| request.user_verification = long.clone(),
        ];
        for (index, edit) in edits.iter().enumerate() {
            let mut request = usb_request();
            edit(&mut request);
            assert!(validate_request(&request).is_err(), "edit {index}");
        }
        let mut at_limits = usb_request();
        at_limits.rp_id = "a".repeat(253);
        at_limits.allow_credentials = vec!["a".repeat(MAX_FIELD_BYTES); MAX_CREDENTIALS];
        at_limits.origin = "a".repeat(MAX_FIELD_BYTES);
        at_limits.client_data_hash = "a".repeat(MAX_FIELD_BYTES);
        at_limits.user_verification = "a".repeat(MAX_FIELD_BYTES);
        assert!(validate_request(&at_limits).is_ok());
    }

    #[test]
    fn preserves_pin_spaces() {
        assert_eq!(dialog_value(b"/dev/test\n".to_vec()).unwrap(), "/dev/test");
        assert!(super::Pin::parse(vec![0xff]).is_err());
        let pin = super::Pin::parse(b" 1234 \n".to_vec()).unwrap();
        assert_eq!(pin.as_c_str().to_bytes(), b" 1234 ");
        assert!(super::Pin::parse(b"123\x004".to_vec()).is_err());
        assert!(super::Pin::parse(vec![b'1'; 64]).is_err());
        assert!(serde_json::to_value(UsbResult::PinRequired).is_err());
    }

    #[test]
    fn reads_the_committed_origin_shape() {
        let input: OriginInput =
            parse_json(br#"{"origin":"https://example.test","create":false,"code":"01ab23cd"}"#)
                .unwrap();
        assert_eq!(
            super::chooser_text(&input).unwrap(),
            (
                "--title=Choose a sign-in method",
                "https://example.test  Browser code: 01ab23cd".into()
            )
        );
        let save = parse_json(br#"{"origin":"https://example.test","create":true}"#).unwrap();
        assert_eq!(
            super::chooser_text(&save).unwrap().1,
            "Where do you want to save a passkey for https://example.test?"
        );
    }

    #[test]
    fn sign_in_requires_an_eight_digit_hex_code() {
        for code in [None, Some("0123456"), Some("0123456g"), Some("01234567\n")] {
            let input = OriginInput {
                origin: "https://example.test".into(),
                create: false,
                code: code.map(str::to_owned),
            };
            assert!(super::chooser_text(&input).is_err());
        }
    }

    #[test]
    fn rejects_input_over_the_protocol_limit() {
        let input = vec![b' '; MAX_INPUT_BYTES + 1];
        assert!(parse_json::<OriginInput>(&input).is_err());
        let mut padded = br#"{"origin":"o"}"#.to_vec();
        padded.resize(MAX_INPUT_BYTES, b' ');
        assert_eq!(parse_json::<OriginInput>(&padded).unwrap().origin, "o");
        // Reading stops one byte past the limit, so oversized input is
        // rejected rather than silently truncated into valid JSON.
        let mut oversized = br#"{"origin":"o"}"#.to_vec();
        oversized.resize(MAX_INPUT_BYTES + 1, b' ');
        assert!(super::read_json::<OriginInput>(&oversized[..]).is_err());
        let mut trailing = vec![b' '; MAX_INPUT_BYTES - 14];
        trailing.extend_from_slice(br#"{"origin":"o"}"#);
        assert_eq!(trailing.len(), MAX_INPUT_BYTES);
        let read = super::read_json::<OriginInput>(&trailing[..]).unwrap();
        assert_eq!(read.origin, "o");
    }

    #[test]
    fn serializes_assertions_and_denials_with_the_wire_tag() {
        let assertion = UsbResult::Assertion {
            credential_id: "AQ".to_owned(),
            authenticator_data: "Ag".to_owned(),
            signature: "Aw".to_owned(),
            user_handle: None,
        };
        assert_eq!(
            serde_json::to_value(assertion).unwrap(),
            serde_json::json!({
                "type": "assertion",
                "credential_id": "AQ",
                "authenticator_data": "Ag",
                "signature": "Aw",
                "user_handle": null,
            })
        );
        assert_eq!(
            serde_json::to_value(UsbResult::Denied).unwrap(),
            serde_json::json!({"type": "denied"})
        );
    }
}
