//! Browser CA anchors. System trust files are never written. WebKit's network
//! process inherits the browser's private mount namespace and verifies TLS normally.
use anyhow::{Context, Result, ensure};
use sha2::{Digest as _, Sha256};
use std::{
    env, fs,
    io::{ErrorKind, Read as _, Write as _},
    os::unix::{fs::MetadataExt as _, process::CommandExt as _},
    path::{Path, PathBuf},
    process::Command,
};
use x509_cert::{
    Certificate,
    der::{DecodePem as _, Encode as _, EncodePem as _, pem::LineEnding},
    ext::pkix::BasicConstraints,
};

const SYSTEM_ANCHORS: &str = "/etc/ca-certificates/trust-source/anchors";
const SYSTEM_TLS_MODULE: &str = "/usr/lib/gio/modules/libgiognutls.so";
const ENTERED: &str = "--browser-trust-namespace";
const MAX_PEM_SIZE: usize = 128 * 1024;

#[derive(Clone)]
pub(crate) struct Authority {
    pub subject: String,
    pub fingerprint: String,
    pem: String,
}

fn directory() -> PathBuf {
    crate::prefs::Prefs::default_path().with_file_name("authorities")
}

pub(crate) fn inspect(path: &Path) -> Result<Authority> {
    let mut pem = String::new();
    let file = fs::File::open(path).with_context(|| format!("Open {}", path.display()))?;
    ensure!(
        file.metadata()?.is_file(),
        "Select a regular PEM certificate file"
    );
    file.take((MAX_PEM_SIZE + 1) as u64)
        .read_to_string(&mut pem)?;
    ensure!(
        pem.len() <= MAX_PEM_SIZE,
        "Certificate file exceeds 128 KiB"
    );
    parse_authority(&pem)
}

fn parse_authority(pem: &str) -> Result<Authority> {
    let pem = pem.trim();
    ensure!(
        pem.starts_with("-----BEGIN CERTIFICATE-----")
            && pem.ends_with("-----END CERTIFICATE-----")
            && pem.matches("-----BEGIN ").count() == 1,
        "Select one public CA certificate, without private keys or other PEM blocks"
    );
    let cert = Certificate::from_pem(pem).context("Read X.509 certificate")?;
    ensure!(
        cert.tbs_certificate
            .get::<BasicConstraints>()?
            .is_some_and(|(_, constraints)| constraints.ca),
        "The selected certificate is not a CA"
    );
    Ok(Authority {
        subject: cert.tbs_certificate.subject.to_string(),
        fingerprint: format!("{:x}", Sha256::digest(cert.to_der()?)),
        pem: cert.to_pem(LineEnding::LF)?,
    })
}

fn path_for(fingerprint: &str) -> Result<PathBuf> {
    ensure!(
        fingerprint.len() == 64 && fingerprint.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid certificate fingerprint"
    );
    Ok(directory().join(format!("{fingerprint}.pem")))
}

pub(crate) fn import(authority: &Authority) -> Result<()> {
    crate::session::write_atomic(&path_for(&authority.fingerprint)?, |f| {
        Ok(f.write_all(authority.pem.as_bytes())?)
    })
}

pub(crate) fn remove(fingerprint: &str) -> Result<()> {
    fs::remove_file(path_for(fingerprint)?).context("Remove browser CA")
}

pub(crate) fn list() -> Result<Vec<Authority>> {
    let entries = match fs::read_dir(directory()) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e).context("List browser CAs"),
    };
    let mut authorities = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "pem") {
            continue;
        }
        ensure!(
            entry.file_type()?.is_file(),
            "Expected a regular certificate in {}",
            path.display()
        );
        let authority = inspect(&path)?;
        ensure!(
            path_for(&authority.fingerprint)? == path,
            "Stored browser CA fingerprint mismatch: {}",
            path.display()
        );
        authorities.push(authority);
    }
    authorities.sort_by(|a, b| {
        a.subject
            .cmp(&b.subject)
            .then(a.fingerprint.cmp(&b.fingerprint))
    });
    Ok(authorities)
}

pub(crate) fn enter_browser_trust_namespace(automation: bool) -> Result<()> {
    let exe = env::current_exe()?;
    let target = exe
        .parent()
        .and_then(Path::parent)
        .context("Missing browser target directory")?;
    let module = target.join("browser-tls/libgiognutls.so");
    let expected = module.metadata().with_context(|| format!("Missing browser TLS module {}. Run scripts/build_browser_tls.py for this target directory.", module.display()))?;
    if env::args_os().any(|arg| arg == ENTERED) {
        let mounted =
            fs::metadata(SYSTEM_TLS_MODULE).context("Inspect mounted browser TLS module")?;
        ensure!(
            (mounted.dev(), mounted.ino()) == (expected.dev(), expected.ino()),
            "Browser TLS module was not mounted"
        );
        return Ok(());
    }
    let mut command = Command::new("/usr/bin/bwrap");
    command
        .args(["--dev-bind", "/", "/", "--ro-bind"])
        .arg(module)
        .arg(SYSTEM_TLS_MODULE);
    if !automation {
        bind_browser_authorities(&mut command)?;
    }
    command
        .arg("--")
        .arg(exe)
        .arg(ENTERED)
        .args(env::args_os().skip(1));
    Err(command.exec()).context("Launch browser with its scoped TLS module and CA anchors")
}

fn bind_browser_authorities(command: &mut Command) -> Result<()> {
    let authorities = list()?;
    if !authorities.is_empty() {
        command.args([
            "--overlay-src",
            SYSTEM_ANCHORS,
            "--tmp-overlay",
            SYSTEM_ANCHORS,
        ]);
    }
    for authority in authorities {
        let destination =
            Path::new(SYSTEM_ANCHORS).join(format!("browser-{}.pem", authority.fingerprint));
        ensure!(
            !destination.exists(),
            "System anchor name collision: {}",
            destination.display()
        );
        command
            .arg("--ro-bind")
            .arg(path_for(&authority.fingerprint)?)
            .arg(destination);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CA_PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBfTCCASKgAwIBAgIUSq/XI8vxnTV1TNH7KmKjDqPec5gwCgYIKoZIzj0EAwIw
JDEiMCAGA1UEAwwZU3ludGhldGljIEJyb3dzZXIgQ0EgVGVzdDAeFw0yNjEyMDUx
NTUwNTZaFw0zNjEyMDIxNTUwNTZaMCQxIjAgBgNVBAMMGVN5bnRoZXRpYyBCcm93
c2VyIENBIFRlc3QwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAARH/1zcqD+6obst
SjloLEuDbw7nh95Ur7acio53jx273yyz5dXCOCFd7Xmv+ZB3+4dmD/nZhvx0B6Fq
6nh0y5N9ozIwMDAdBgNVHQ4EFgQUQ8g17mTLLgcXm4fuppTYNHS9/0kwDwYDVR0T
AQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEAz5SEr/Gr3ewxUJ6xoPDjDZQG
EIv7OpxURrjrSc85w2QCIQD26rZgk5anU6efjaULR4S8q99shsu73erm0SOo12gO
3A==
-----END CERTIFICATE-----\n";

    #[test]
    fn inspect_rejects_multiple_ca_certificates_in_one_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("ca.pem");
        fs::write(&path, CA_PEM)?;
        inspect(&path)?;

        fs::write(&path, format!("{CA_PEM}{CA_PEM}"))?;
        assert!(inspect(&path).is_err());
        Ok(())
    }
}
