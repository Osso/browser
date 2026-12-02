//! Trusted provider selection for the document-bound WebAuthn get ceremony.
use crate::enpass::{self, Reply, Request};
use anyhow::{Context, Result, ensure};
use gio::{SubprocessFlags, SubprocessLauncher};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::ffi::OsStr;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Provider {
    Enpass,
    Usb,
    Denied,
}

/// Cancelling the owning WebKit task must also close the helper's dialogs and device.
struct HelperGroup(libc::pid_t);

impl Drop for HelperGroup {
    fn drop(&mut self) {
        // Only the child and its dialogs belong to the group created before exec.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }
}

async fn run_helper<T: DeserializeOwned>(mode: &str, message: &impl serde::Serialize) -> Result<T> {
    let input = glib::Bytes::from_owned(serde_json::to_vec(message)?);
    let path = std::env::current_exe()?.with_file_name("browser-security-key");
    let launcher =
        SubprocessLauncher::new(SubprocessFlags::STDIN_PIPE | SubprocessFlags::STDOUT_PIPE);
    launcher.set_child_setup(|| unsafe {
        if libc::setpgid(0, 0) != 0 {
            libc::_exit(126);
        }
    });
    let child = launcher.spawn(&[path.as_os_str(), OsStr::new(mode)])?;
    let pid = child
        .identifier()
        .context("security-key helper did not start")?
        .parse()?;
    let _group = HelperGroup(pid);
    let (out, _) = child.communicate_future(Some(&input)).await?;
    ensure!(child.is_successful(), "security-key helper failed");
    Ok(serde_json::from_slice(
        &out.context("empty security-key reply")?,
    )?)
}

pub async fn choose_and_request_assertion(
    tab: crate::engine::TabId,
    request: &Request,
) -> Result<Reply> {
    let prompt = serde_json::json!({"origin": request.origin});
    match run_helper("choose", &prompt).await? {
        Provider::Enpass => {
            let reply = enpass::request_assertion(request).await?;
            if matches!(reply, Reply::Assertion { .. }) {
                log::debug!(target: "browser::passkey_receipt", "tab {tab}: Enpass assertion for {}", request.origin);
            }
            Ok(reply)
        }
        Provider::Usb => {
            run_helper(
                "usb",
                &serde_json::json!({
                    "origin": request.origin,
                    "rp_id": request.rp_id,
                    "client_data_hash": request.client_data_hash,
                    "allow_credentials": request.allow_credentials,
                    "user_verification": request.user_verification,
                }),
            )
            .await
        }
        Provider::Denied => Ok(Reply::Denied),
    }
}
