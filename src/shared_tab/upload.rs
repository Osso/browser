//! A grant belongs to one connected client. No global token or pathname lookup.
use super::{caller_connected, read_request, write_response};
mod capability;
pub(crate) mod pin;
use capability::Op;
pub(crate) use capability::initialize;
use pin::Pin;
use serde::Deserialize;
use serde_json::{Value, json};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod picker;

const LIFETIME: Duration = Duration::from_secs(30);
static PICKING: AtomicBool = AtomicBool::new(false);

type Reply = Result<String, String>;

pub enum Operation {
    Prepare {
        target: String,
        nonce: String,
    },
    Attach {
        target: String,
        nonce: String,
        origin: String,
        files: Vec<Value>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    target: String,
}

#[derive(Deserialize)]
struct Field {
    origin: String,
    multiple: bool,
}

pub(super) fn available() -> bool {
    cfg!(test)
        && std::env::var_os("UPLOAD_TEST_BUS").is_some()
        && matches!(Pin::load(), Ok(Some(_)))
        && picker::available()
}

pub(super) fn start(
    mut stream: UnixStream,
    request: Value,
    dispatch: impl Fn(u64, String, Operation) -> Reply + Send + 'static,
) {
    if !available() || PICKING.swap(true, Ordering::AcqRel) {
        if let Err(error) = write_response(&mut stream, Err("unavailable".into())) {
            log::debug!("picker refusal reply failed: {error}");
        }
        return;
    }
    let worker = std::thread::Builder::new()
        .name("file-approval".into())
        .spawn(move || {
            let result = exchange(&mut stream, request, dispatch, Pin::load, picker::pick);
            PICKING.store(false, Ordering::Release);
            if let Err(error) = write_response(&mut stream, result) {
                log::debug!("picker result reply failed: {error}");
            }
        });
    if let Err(error) = worker {
        PICKING.store(false, Ordering::Release);
        log::error!("start file approval: {error}");
    }
}

fn exchange(
    stream: &mut UnixStream,
    request: Value,
    dispatch: impl Fn(u64, String, Operation) -> Reply,
    load: impl FnOnce() -> Result<Option<Pin>, String>,
    pick: impl FnOnce(&str, &str, bool, &UnixStream) -> Result<Vec<Value>, String>,
) -> Reply {
    let (tab, instance, target) = parse_selection(&request)?;
    let nonce = glib::uuid_string_random().to_string();
    let prepare = Operation::Prepare {
        target: target.clone(),
        nonce: nonce.clone(),
    };
    let field = dispatch(tab, instance.into(), prepare)?;
    let Field { origin, multiple } = serde_json::from_str(&field).map_err(|_| "unavailable")?;
    let op = Op {
        instance: instance.into(),
        tab: tab.to_string(),
        target: target.clone(),
        origin: origin.clone(),
        field: if multiple { "file (multiple)" } else { "file" }.into(),
        challenge: nonce.clone(),
    };
    let token = request_signature(stream, &op, tab)?;
    let pin = load()?.ok_or("Pi server not pinned")?;
    let title = capability::approve(&token, &op, &pin)?;
    let files = pick(&origin, &title, multiple, stream)?;
    if files.is_empty() || (!multiple && files.len() > 1) {
        return Err("denied".into());
    }
    confirm_grants(stream, tab, instance, &target, files.len())?;
    dispatch(
        tab,
        instance.into(),
        Operation::Attach {
            target,
            nonce,
            origin,
            files,
        },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    token: String,
}

fn request_signature(stream: &mut UnixStream, op: &Op, tab: u64) -> Reply {
    const WAIT: Duration = Duration::from_secs(5);
    let deadline = Instant::now() + WAIT;
    write_response(stream, Ok(json!({"op":op}).to_string()))
        .map_err(|_| "challenge delivery failed")?;
    stream
        .set_read_timeout(Some(WAIT))
        .map_err(|_| "unavailable")?;
    let approved = read_request(stream).map_err(|_| "missing picker approval")?;
    if Instant::now() >= deadline || !caller_connected(stream) {
        return Err("picker challenge expired".into());
    }
    if approved["command"] != "approve_pick"
        || approved["tab"] != tab
        || approved["instance"] != op.instance
    {
        return Err("picker challenge mismatch".into());
    }
    let argument = approved["argument"]
        .as_str()
        .ok_or("invalid picker approval")?;
    let approval: Approval =
        serde_json::from_str(argument).map_err(|_| "invalid picker approval")?;
    Ok(approval.token)
}

fn parse_selection(request: &Value) -> Result<(u64, &str, String), String> {
    let tab = request["tab"]
        .as_u64()
        .filter(|id| *id != 0)
        .ok_or("invalid argument")?;
    let instance = request["instance"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("invalid argument")?;
    let argument = request["argument"].as_str().ok_or("invalid argument")?;
    let Selection { target } = serde_json::from_str(argument).map_err(|_| "invalid argument")?;
    if target.trim().is_empty() {
        return Err("invalid argument".into());
    }
    Ok((tab, instance, target))
}

fn confirm_grants(
    stream: &mut UnixStream,
    tab: u64,
    instance: &str,
    target: &str,
    count: usize,
) -> Result<(), String> {
    let ids: Vec<_> = (0..count)
        .map(|_| glib::uuid_string_random().to_string())
        .collect();
    let receipt = json!({"files":ids, "expiresInMs":LIFETIME.as_millis()});
    let expiry = Instant::now() + LIFETIME;
    write_response(stream, Ok(receipt.to_string())).map_err(|_| "unavailable")?;
    stream
        .set_read_timeout(Some(LIFETIME))
        .map_err(|_| "unavailable")?;
    let next = read_request(stream).map_err(|_| "denied")?;
    let supplied: Value =
        serde_json::from_str(next["argument"].as_str().ok_or("denied")?).map_err(|_| "denied")?;
    if next["command"] != "attach"
        || next["tab"] != tab
        || next["instance"] != instance
        || supplied != json!({"target":target, "files":ids})
        || Instant::now() >= expiry
        || !caller_connected(stream)
    {
        return Err("denied".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    #[ignore = "scripts/upload_portal_check.py provides a private bus and config directory"]
    fn private_portal_selection() {
        assert_eq!(
            std::env::var("UPLOAD_TEST_BUS").unwrap(),
            std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap()
        );
        assert!(!std::path::Path::new(&std::env::var("XDG_CONFIG_HOME").unwrap()).exists());
        initialize();
        assert!(!available());
        let (signer, pin) = capability::tests::signer();
        pin.save().unwrap();
        assert!(available());
        let mut previous = None;
        for case in ["accept", "other connection", "cancel"] {
            let multiple = case == "cancel";
            let (mut client, server) = UnixStream::pair().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let request = json!({"tab":1,"instance":"current","command":"pick_files","argument":r##"{"target":"#doc"}"##});
            start(server, request, move |_, _, op| match op {
                Operation::Prepare { .. } => {
                    Ok(json!({"origin":"https://fixture.test","multiple":multiple}).to_string())
                }
                Operation::Attach { files, .. } => {
                    assert_eq!(files[0]["name"], "synthetic.txt");
                    assert_eq!(files[0]["data"], "YWJj");
                    Ok("ok".into())
                }
            });
            let reply = read_request(&mut client).unwrap();
            let mut body: Value = serde_json::from_str(reply["result"].as_str().unwrap()).unwrap();
            if case == "other connection" {
                body["op"] = previous.take().unwrap();
            }
            let token = capability::tests::issue(&signer, &body["op"]);
            previous = Some(body["op"].take());
            let approval = json!({"command":"approve_pick","tab":1,"instance":"current","argument":json!({"token":token}).to_string()});
            writeln!(client, "{approval}").unwrap();
            let reply = read_request(&mut client).unwrap();
            match case {
                "other connection" => assert_eq!(reply["error"], "picker operation mismatch"),
                "cancel" => assert_eq!(reply["error"], "denied"),
                _ => {
                    let receipt: Value =
                        serde_json::from_str(reply["result"].as_str().unwrap()).unwrap();
                    let argument = json!({"target":"#doc","files":receipt["files"]});
                    let attach = json!({"command":"attach","instance":"current","tab":1,"argument":argument.to_string()});
                    writeln!(client, "{attach}").unwrap();
                    client.shutdown(std::net::Shutdown::Write).unwrap();
                    assert_eq!(read_request(&mut client).unwrap()["result"], "ok");
                }
            }
        }
    }

    #[test]
    fn grant_is_single_connection_bound_and_never_returns_file_metadata() {
        for mismatch in ["none", "tab", "instance", "target", "files", "path"] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            let (signer, pin) = capability::tests::signer();
            initialize();
            let worker = std::thread::spawn(move || {
                let request =
                    json!({"tab":1,"instance":"current","argument":r##"{"target":"#doc"}"##});
                let dispatch = |_, _, op| match op {
                    Operation::Prepare { .. } => {
                        Ok(json!({"origin":"https://example.org","multiple":false}).to_string())
                    }
                    Operation::Attach { files, .. } => {
                        assert_eq!(files[0]["name"], "dummy.txt");
                        Ok("ok".into())
                    }
                };
                exchange(
                    &mut server,
                    request,
                    dispatch,
                    || Ok(Some(pin)),
                    |_, title, _, _| {
                        assert_eq!(
                            title,
                            "Share files with https://example.org — Pi \"Fixture\" (\"s1\") — field \"file\", target \"#doc\""
                        );
                        Ok(vec![json!({"name":"dummy.txt","data":"YWJj"})])
                    },
                )
            });
            let mut line = String::new();
            BufReader::new(&client).read_line(&mut line).unwrap();
            let challenge: Value = serde_json::from_str(&line).unwrap();
            let body: Value = serde_json::from_str(challenge["result"].as_str().unwrap()).unwrap();
            let token = capability::tests::issue(&signer, &body["op"]);
            let approval = json!({"command":"approve_pick","tab":1,"instance":"current","argument":json!({"token":token}).to_string()});
            writeln!(client, "{approval}").unwrap();
            line.clear();
            BufReader::new(&client).read_line(&mut line).unwrap();
            assert!(!line.contains("dummy") && !line.contains("YWJj"));
            let response: Value = serde_json::from_str(&line).unwrap();
            let receipt: Value =
                serde_json::from_str(response["result"].as_str().unwrap()).unwrap();
            let mut argument = json!({"target":"#doc","files":receipt["files"]});
            let mut attach = json!({"command":"attach","tab":1,"instance":"current"});
            match mismatch {
                "none" => (),
                "tab" | "instance" => attach[mismatch] = json!(2),
                "files" => argument["files"] = json!(["/tmp/dummy"]),
                _ => argument[mismatch] = json!("other"),
            }
            attach["argument"] = json!(argument.to_string());
            writeln!(client, "{attach}").unwrap();
            assert_eq!(worker.join().unwrap().is_ok(), mismatch == "none");
        }
    }
}
