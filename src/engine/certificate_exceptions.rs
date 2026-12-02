//! Explicit site exceptions, separate from browser-wide certificate authorities.

use std::{fs, io::ErrorKind, path::PathBuf};

use anyhow::{Context as _, Result};
use gio::{TlsCertificate, prelude::TlsCertificateExt as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use wpe_webkit::NetworkSession;

#[derive(Deserialize, Serialize)]
struct Exception {
    host: String,
    leaf_pem: String,
}

fn directory(container: Option<&str>) -> Result<PathBuf> {
    let profile = crate::session::default_path()?;
    let root = profile
        .parent()
        .context("Missing browser profile directory")?;
    let context = match container {
        Some(id) => root.join("containers").join(id),
        None => root.to_owned(),
    };
    Ok(context.join("certificate-exceptions"))
}

pub(super) fn persist(container: Option<&str>, host: &str, leaf: &TlsCertificate) -> Result<()> {
    let exception = Exception {
        host: host.to_owned(),
        leaf_pem: leaf
            .certificate_pem()
            .context("Read rejected leaf certificate")?
            .into(),
    };
    // Independent atomic files keep concurrent approvals without using hostnames as paths.
    let bytes = serde_json::to_vec(&exception)?;
    let filename = format!("{:x}.json", Sha256::digest(&bytes));
    let path = directory(container)?.join(filename);
    crate::session::write_atomic(&path, |file| {
        use std::io::Write as _;
        Ok(file.write_all(&bytes)?)
    })
}

pub(super) fn restore(network: &NetworkSession, container: Option<&str>) -> Result<()> {
    if crate::automation::Profile::is_enabled() {
        return Ok(());
    }
    let dir = directory(container)?;
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("Read certificate exceptions directory"),
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let bytes = fs::read(&path).context("Read site certificate exception")?;
            let exception: Exception =
                serde_json::from_slice(&bytes).context("Decode site certificate exception")?;
            let cert = TlsCertificate::from_pem(&exception.leaf_pem)
                .context("Parse saved site certificate")?;
            network.allow_tls_certificate_for_host(&cert, &exception.host);
        }
    }
    Ok(())
}
