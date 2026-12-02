#[path = "../security_key/device.rs"]
mod device;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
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
}

#[derive(Deserialize)]
struct UsbRequest {
    origin: String,
    rp_id: String,
    client_data_hash: String,
    allow_credentials: Vec<String>,
    user_verification: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum UsbResult {
    Assertion {
        credential_id: String,
        authenticator_data: String,
        signature: String,
        user_handle: Option<String>,
    },
    Denied,
}

fn parse_json<T: for<'de> Deserialize<'de>>(input: &[u8]) -> Result<T> {
    ensure!(input.len() <= MAX_INPUT_BYTES, "helper input is too large");
    serde_json::from_slice(input).context("parse helper input")
}

fn read_json<T: for<'de> Deserialize<'de>>() -> Result<T> {
    let mut input = Vec::new();
    io::stdin()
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
    ensure!(!request.rp_id.is_empty(), "RP ID is empty");
    ensure!(request.rp_id.len() <= 253, "RP ID is too long");
    ensure!(
        request.client_data_hash.len() <= MAX_FIELD_BYTES,
        "client data hash is too long"
    );
    ensure!(
        request.allow_credentials.len() <= MAX_CREDENTIALS,
        "too many credential IDs"
    );
    ensure!(
        request
            .allow_credentials
            .iter()
            .all(|credential| credential.len() <= MAX_FIELD_BYTES),
        "credential ID is too long"
    );
    ensure!(
        request.user_verification.len() <= MAX_FIELD_BYTES,
        "user verification value is too long"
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
    Ok(Some(
        String::from_utf8_lossy(&output.stdout).trim().to_owned(),
    ))
}

fn choose_provider(origin: &str) -> Result<&'static str> {
    validate_origin(origin)?;
    let text = format!("Sign in to {origin} with a passkey.");
    let Some(choice) = dialog(&[
        "--question",
        "--no-markup",
        "--title=Choose a sign-in method",
        "--text",
        &text,
        "--ok-label=Enpass",
        "--extra-button=USB security key",
        "--cancel-label=Cancel",
    ])?
    else {
        return Ok("denied");
    };
    Ok(match choice.as_str() {
        "USB security key" => "usb",
        _ => "enpass",
    })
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

fn show_presence(origin: &str) -> Result<Option<Child>> {
    let text =
        format!("Using a security key for {origin}. Insert it and touch it when it flashes.");
    let child = zenity(&[
        "--progress",
        "--pulsate",
        "--no-markup",
        "--title=Security key",
        "--text",
        &text,
        "--percentage=0",
        "--auto-close",
        "--cancel-label=Cancel",
    ])?;
    Ok(Some(child))
}

fn wait_for_assertion(
    path: String,
    request: &UsbRequest,
    pin: Option<String>,
) -> Result<Option<device::UsbResult>> {
    let Some(mut progress) = show_presence(&request.origin)? else {
        return Ok(None);
    };
    let owned = UsbRequest {
        origin: request.origin.clone(),
        rp_id: request.rp_id.clone(),
        client_data_hash: request.client_data_hash.clone(),
        allow_credentials: request.allow_credentials.clone(),
        user_verification: request.user_verification.clone(),
    };
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let result = device::assert(&path, &owned, pin.as_deref());
        let _ = sender.send(result);
    });
    loop {
        if progress
            .try_wait()
            .context("check security-key prompt")?
            .is_some()
        {
            return Ok(None);
        }
        if let Some(result) = receiver.try_recv().ok() {
            let _ = progress.kill();
            let _ = progress.wait();
            return result.map(Some);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn request_assertion(request: &UsbRequest) -> Result<UsbResult> {
    validate_request(request)?;
    loop {
        let Some(path) = list_devices(&request.origin)? else {
            return Ok(UsbResult::Denied);
        };
        match wait_for_assertion(path.clone(), request, None)? {
            None => return Ok(UsbResult::Denied),
            Some(device::UsbResult::Assertion {
                credential_id,
                authenticator_data,
                signature,
                user_handle,
            }) => {
                return Ok(UsbResult::Assertion {
                    credential_id,
                    authenticator_data,
                    signature,
                    user_handle,
                });
            }
            Some(device::UsbResult::Denied) => return Ok(UsbResult::Denied),
            Some(device::UsbResult::PinRequired) => {
                let Some(pin) = dialog(&[
                    "--password",
                    "--no-markup",
                    "--title=Security key PIN",
                    "--text",
                    "Enter the security key PIN.",
                ])?
                else {
                    return Ok(UsbResult::Denied);
                };
                match wait_for_assertion(path, request, Some(pin))? {
                    Some(device::UsbResult::Assertion {
                        credential_id,
                        authenticator_data,
                        signature,
                        user_handle,
                    }) => {
                        return Ok(UsbResult::Assertion {
                            credential_id,
                            authenticator_data,
                            signature,
                            user_handle,
                        });
                    }
                    Some(device::UsbResult::Denied | device::UsbResult::PinRequired) | None => {
                        return Ok(UsbResult::Denied);
                    }
                }
            }
        }
    }
}

fn run() -> Result<()> {
    let mode = std::env::args()
        .nth(1)
        .context("expected choose or usb mode")?;
    match mode.as_str() {
        "choose" => {
            let input: OriginInput = read_json()?;
            write_json(&choose_provider(&input.origin)?)
        }
        "usb" => {
            let request: UsbRequest = read_json()?;
            write_json(&request_assertion(&request)?)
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
    use super::{MAX_INPUT_BYTES, OriginInput, UsbResult, parse_json};

    #[test]
    fn reads_the_committed_origin_shape() {
        let input: OriginInput = parse_json(br#"{"origin":"https://example.test"}"#).unwrap();
        assert_eq!(input.origin, "https://example.test");
    }

    #[test]
    fn rejects_input_over_the_protocol_limit() {
        let input = vec![b' '; MAX_INPUT_BYTES + 1];
        assert!(parse_json::<OriginInput>(&input).is_err());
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
