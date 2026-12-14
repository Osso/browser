//! A grant belongs to one connected client. No global token or pathname lookup.
use super::{caller_connected, cli_peer, read_request, write_response};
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
    // Neither SO_PEERCRED nor the CLI's tab binding authenticates a Pi session.
    // Do not expose a picker until a trusted session authority is connected.
    cfg!(test) && std::env::var_os("UPLOAD_TEST_BUS").is_some() && picker::available()
}

pub(super) fn start(
    mut stream: UnixStream,
    request: Value,
    dispatch: impl Fn(u64, String, Operation) -> Reply + Send + 'static,
) {
    if !available() || !cli_peer::is_installed_cli(&stream) || PICKING.swap(true, Ordering::AcqRel)
    {
        if let Err(error) = write_response(&mut stream, Err("unavailable".into())) {
            log::debug!("picker refusal reply failed: {error}");
        }
        return;
    }
    let worker = std::thread::Builder::new()
        .name("file-approval".into())
        .spawn(move || {
            let result = exchange(&mut stream, request, dispatch, picker::pick);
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
    pick: impl FnOnce(&str, bool, &UnixStream) -> Result<Vec<Value>, String>,
) -> Reply {
    let (tab, instance, target) = parse_selection(&request)?;
    let nonce = glib::uuid_string_random().to_string();
    let prepare = Operation::Prepare {
        target: target.clone(),
        nonce: nonce.clone(),
    };
    let field = dispatch(tab, instance.into(), prepare)?;
    let Field { origin, multiple } = serde_json::from_str(&field).map_err(|_| "unavailable")?;
    let files = pick(&origin, multiple, stream)?;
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
    fn grant_is_single_connection_bound_and_never_returns_file_metadata() {
        for mismatch in ["none", "tab", "instance", "target", "files", "path"] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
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
                exchange(&mut server, request, dispatch, |_, _, _| {
                    Ok(vec![json!({"name":"dummy.txt","data":"YWJj"})])
                })
            });
            let mut line = String::new();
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
