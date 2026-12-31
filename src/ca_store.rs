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
pub(crate) const ENTERED: &str = "--browser-trust-namespace";
const MAX_PEM_SIZE: usize = 128 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct Authority {
    pub subject: String,
    pub fingerprint: String,
    pub(crate) pem: String,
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

pub(crate) fn parse_authority(pem: &str) -> Result<Authority> {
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
        set_termination_action(libc::SIG_DFL)?;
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
    // systemd signals the whole unit. Bwrap must outlive Browser to report its exit status.
    set_termination_action(libc::SIG_IGN)?;
    Err(command.exec()).context("Launch browser with its scoped TLS module and CA anchors")
}

/// Ignored signals stay ignored across `exec`.
fn set_termination_action(action: libc::sighandler_t) -> Result<()> {
    // SAFETY: Both callers pass a predefined action, not a handler function.
    let previous = unsafe { libc::signal(libc::SIGTERM, action) };
    ensure!(
        previous != libc::SIG_ERR,
        "Set SIGTERM action: {}",
        std::io::Error::last_os_error()
    );
    Ok(())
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

    const ALPHA_CA_PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBdDCCARqgAwIBAgIUFIelfJOHXSUWVts/4RdTD80lRdEwCgYIKoZIzj0EAwIw
IDEeMBwGA1UEAwwVQWxwaGEgQnJvd3NlciBDQSBUZXN0MB4XDTI2MTIwNjA0MTAz
OFoXDTM2MTIwMzA0MTAzOFowIDEeMBwGA1UEAwwVQWxwaGEgQnJvd3NlciBDQSBU
ZXN0MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEZVnGoCu0ysvhG4bAcchKmsPX
q7Qzq8onop+OzWFnRgXwnj6eygeytdjdYgsBRxfOzXA6c4QWXPsjFqbpopRdWaMy
MDAwHQYDVR0OBBYEFHzbHj0+/RtKqp3Ys29vBGVuZuAVMA8GA1UdEwEB/wQFMAMB
Af8wCgYIKoZIzj0EAwIDSAAwRQIgS/u00VwUFyaLYB8i74fvEpQn7YZGikc4I6hQ
9Y8DnV0CIQDuaEo0QocHZsKbQKdaLR09FoMvCZFkOK6yfehTLKprrQ==
-----END CERTIFICATE-----\n";

    // Same subject as CA_PEM, different key.
    const TWIN_CA_PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBezCCASGgAwIBAgITN5rvjpraOBNakPqDlA1Ez811SDAKBggqhkjOPQQDAjAk
MSIwIAYDVQQDDBlTeW50aGV0aWMgQnJvd3NlciBDQSBUZXN0MB4XDTI2MTIwNzEy
MTkxOFoXDTM2MTIwNDEyMTkxOFowJDEiMCAGA1UEAwwZU3ludGhldGljIEJyb3dz
ZXIgQ0EgVGVzdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABNg4UfKwkRbZfKoL
tbEjA32JpfuBBwXgHbc0kC4TLNUYDsf2WtFqGfoztPSC1adqGPiRe0fbs9/I4x8N
xU8tDTWjMjAwMB0GA1UdDgQWBBRjJu/CQrxVpwmK4r2FwGn2rY/AizAPBgNVHRMB
Af8EBTADAQH/MAoGCCqGSM49BAMCA0gAMEUCIBmbPBTCr3L4a2VyQ9Yjpo9a73bS
oHcgI1pjguyr/zaKAiEAndS5qF6irYJeoR3BUuryazcBhLxBOsMpmptMuFfdJ30=
-----END CERTIFICATE-----\n";

    // basicConstraints CA:FALSE.
    const LEAF_PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBbDCCAROgAwIBAgIUSMuvgp2I3igvojeiZzR0cEnMeyMwCgYIKoZIzj0EAwIw
HjEcMBoGA1UEAwwTU3ludGhldGljIExlYWYgVGVzdDAeFw0yNjEyMDYwNDEwMzha
Fw0zNjEyMDMwNDEwMzhaMB4xHDAaBgNVBAMME1N5bnRoZXRpYyBMZWFmIFRlc3Qw
WTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAARlWcagK7TKy+EbhsBxyEqaw9ertDOr
yiein47NYWdGBfCePp7KB7K12N1iCwFHF87NcDpzhBZc+yMWpumilF1Zoy8wLTAd
BgNVHQ4EFgQUfNsePT79G0qqndizb28EZW5m4BUwDAYDVR0TAQH/BAIwADAKBggq
hkjOPQQDAgNHADBEAiBWawFGmezFE4nkKyUVY2GoiD+w5Iiyy6FkYvlnv4pFdgIg
T799twHQ25JgxaES9vaxBfabXyoZ66zBbfpnb8BsZHc=
-----END CERTIFICATE-----\n";

    // Values from `openssl x509 -noout -subject -fingerprint -sha256`.
    const CA_SUBJECT: &str = "CN=Synthetic Browser CA Test";
    const CA_FINGERPRINT: &str = "d3d18dc2bf7dfffc4b990b01c4febb5cbca185b93dba25de7fa8180fef71924c";
    const ALPHA_FINGERPRINT: &str =
        "c24455044c0e1717f27056453c4d6ba2709e8fd8cd8bc44f32d956f0f556b502";
    const TWIN_FINGERPRINT: &str =
        "fb7ffc0e8ef3d4571e48876e9be2712ec36e2d831952ed4bcd6983c92bff8f47";

    fn inspect_text(temp: &tempfile::TempDir, text: &str) -> Result<Authority> {
        let path = temp.path().join("input.pem");
        fs::write(&path, text)?;
        inspect(&path)
    }

    #[test]
    fn inspect_reports_subject_and_der_fingerprint_for_any_line_ending() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let authority = inspect_text(&temp, CA_PEM)?;
        assert_eq!(authority.subject, CA_SUBJECT);
        assert_eq!(authority.fingerprint, CA_FINGERPRINT);

        let crlf = inspect_text(
            &temp,
            &format!("\n  {}\r\n\r\n", CA_PEM.replace('\n', "\r\n")),
        )?;
        assert_eq!(crlf.fingerprint, CA_FINGERPRINT);
        assert_eq!(crlf.pem, authority.pem);
        assert!(!crlf.pem.contains('\r'));
        Ok(())
    }

    #[test]
    fn inspect_rejects_leaf_certificates_and_extra_pem_blocks() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let leaf = inspect_text(&temp, LEAF_PEM)
            .err()
            .context("leaf accepted")?;
        assert_eq!(leaf.to_string(), "The selected certificate is not a CA");

        let key = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
        for text in [format!("{key}{CA_PEM}"), format!("{CA_PEM}{key}")] {
            let error = inspect_text(&temp, &text)
                .err()
                .context("key block accepted")?;
            assert!(
                error.to_string().contains("without private keys"),
                "{error}"
            );
        }
        assert!(
            inspect(temp.path()).is_err(),
            "a directory is not a certificate file"
        );
        Ok(())
    }

    #[test]
    fn inspect_accepts_exactly_128_kib_and_rejects_one_byte_more() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let padded = format!("{CA_PEM}{}", " ".repeat(MAX_PEM_SIZE - CA_PEM.len()));
        assert_eq!(inspect_text(&temp, &padded)?.fingerprint, CA_FINGERPRINT);

        let error = inspect_text(&temp, &format!("{padded} "))
            .err()
            .context("oversized file accepted")?;
        assert_eq!(error.to_string(), "Certificate file exceeds 128 KiB");
        Ok(())
    }

    #[test]
    fn store_round_trips_under_the_profile_config_directory() -> Result<()> {
        // The store path comes from XDG_CONFIG_HOME, so the scenario runs in a child process.
        const CHILD: &str = "BROWSER_CA_STORE_TEST_CHILD";
        if env::var_os(CHILD).is_some() {
            return store_round_trip_scenario();
        }
        let config = tempfile::tempdir()?;
        let output = Command::new(env::current_exe()?)
            .args([
                "--exact",
                "ca_store::tests::store_round_trips_under_the_profile_config_directory",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("XDG_CONFIG_HOME", config.path())
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains("1 passed"), "{stdout}");
        Ok(())
    }

    fn store_round_trip_scenario() -> Result<()> {
        assert!(list()?.is_empty(), "a missing store lists nothing");
        let temp = tempfile::tempdir()?;
        import(&inspect_text(&temp, CA_PEM)?)?;
        import(&inspect_text(&temp, TWIN_CA_PEM)?)?;
        import(&inspect_text(&temp, ALPHA_CA_PEM)?)?;
        let store = directory();
        fs::write(store.join("notes.txt"), "not a certificate")?;

        let listed: Vec<_> = list()?
            .into_iter()
            .map(|a| (a.subject, a.fingerprint))
            .collect();
        assert_eq!(
            listed,
            [
                (
                    "CN=Alpha Browser CA Test".to_owned(),
                    ALPHA_FINGERPRINT.to_owned()
                ),
                // Equal subjects are ordered by fingerprint.
                (CA_SUBJECT.to_owned(), CA_FINGERPRINT.to_owned()),
                (CA_SUBJECT.to_owned(), TWIN_FINGERPRINT.to_owned()),
            ]
        );

        assert!(
            remove("../prefs").is_err(),
            "remove accepts only fingerprints"
        );
        remove(ALPHA_FINGERPRINT)?;
        let remaining: Vec<_> = list()?.into_iter().map(|a| a.fingerprint).collect();
        assert_eq!(remaining, [CA_FINGERPRINT, TWIN_FINGERPRINT]);

        // A symlinked anchor could point outside the store; refuse it.
        let outside = temp.path().join("alpha.pem");
        fs::write(&outside, ALPHA_CA_PEM)?;
        let link = store.join(format!("{ALPHA_FINGERPRINT}.pem"));
        std::os::unix::fs::symlink(&outside, &link)?;
        let error = list().err().context("symlinked certificate listed")?;
        assert!(error.to_string().contains("regular certificate"), "{error}");
        fs::remove_file(&link)?;

        let stored = store.join(format!("{CA_FINGERPRINT}.pem"));
        fs::rename(&stored, store.join(format!("{ALPHA_FINGERPRINT}.pem")))?;
        let error = list().err().context("renamed certificate listed")?;
        assert!(
            error.to_string().contains("fingerprint mismatch"),
            "{error}"
        );
        Ok(())
    }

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

    #[test]
    fn inspect_names_the_pem_shape_problem_before_parsing() -> Result<()> {
        let temp = tempfile::tempdir()?;
        for text in [
            format!("{CA_PEM}{CA_PEM}"),
            format!("note\n{CA_PEM}"),
            format!("{CA_PEM}note\n"),
        ] {
            let error = inspect_text(&temp, &text)
                .err()
                .context("malformed PEM accepted")?;
            assert!(
                error.to_string().contains("without private keys"),
                "{error}"
            );
        }
        let error = inspect(temp.path()).err().context("directory accepted")?;
        assert_eq!(error.to_string(), "Select a regular PEM certificate file");
        Ok(())
    }

    #[test]
    fn store_paths_accept_only_64_hex_digit_fingerprints() {
        assert!(path_for(CA_FINGERPRINT).is_ok());
        let traversal = format!("../{}", &CA_FINGERPRINT[3..]);
        assert_eq!(traversal.len(), 64);
        assert!(path_for(&traversal).is_err());
        assert!(path_for(&CA_FINGERPRINT[1..]).is_err());
    }
}
