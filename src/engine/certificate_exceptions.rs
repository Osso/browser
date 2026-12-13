//! Shared explicit site exceptions, separate from browser-wide certificate authorities.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    net::Ipv6Addr,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, ensure};
use gio::{TlsCertificate, prelude::TlsCertificateExt as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use wpe_webkit::NetworkSession;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Approval {
    pub(crate) id: String,
    pub(crate) host: String,
    pub(crate) fingerprint: String,
    pub(crate) issuer: Option<String>,
    pub(crate) is_root: bool,
    valid_until: Option<glib::DateTime>,
}

impl Approval {
    pub(crate) fn expiry_text(&self, now_unix: i64) -> String {
        let Some(date) = &self.valid_until else {
            return "Unavailable".into();
        };
        let utc = super::site_connection::format_date(date.clone())
            .unwrap_or_else(|| "Unavailable".into());
        if now_unix > date.to_unix() {
            format!("{utc} (expired)")
        } else {
            utc
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Exception {
    host: String,
    #[serde(flatten)]
    grant: Grant,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Grant {
    LeafPem(String),
    RootPem(String),
}

struct SavedApproval {
    approval: Approval,
    exception: Exception,
    certificate: TlsCertificate,
}

impl SavedApproval {
    fn parse(exception: Exception) -> Result<Self> {
        validate_host(&exception.host)?;
        let (pem, is_root) = match &exception.grant {
            Grant::LeafPem(pem) => (pem, false),
            Grant::RootPem(pem) => (pem, true),
        };
        let certificate = TlsCertificate::from_pem(pem).context("Parse saved site certificate")?;
        let der = certificate
            .certificate()
            .context("Read saved certificate DER")?;
        let mut digest = Sha256::new();
        if is_root {
            digest.update(b"host-root\0");
        }
        digest.update(exception.host.as_bytes());
        digest.update([0]);
        digest.update(&der);
        let approval = Approval {
            id: format!("{:x}", digest.finalize()),
            host: exception.host.clone(),
            fingerprint: fingerprint(&der),
            issuer: certificate.issuer_name().map(String::from),
            is_root,
            valid_until: certificate.not_valid_after(),
        };
        Ok(Self {
            approval,
            exception,
            certificate,
        })
    }
}

pub(super) fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn validate_host(host: &str) -> Result<()> {
    if host.parse::<Ipv6Addr>().is_ok() {
        return Ok(());
    }
    let canonical = url::Host::parse(host)
        .context("Parse site exception hostname")?
        .to_string();
    ensure!(
        canonical == host && !host.contains('*'),
        "Invalid site exception hostname: {host}"
    );
    Ok(())
}

fn profile_root() -> Result<PathBuf> {
    let profile = crate::session::default_path()?;
    Ok(profile
        .parent()
        .context("Missing browser profile directory")?
        .to_owned())
}

/// The shared snapshot is authoritative once it exists, even when empty. Old
/// stores are migration inputs only; the atomic snapshot also marks completion.
struct Store {
    path: PathBuf,
    approvals: BTreeMap<String, SavedApproval>,
    _lock: File,
}

impl Store {
    fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root).context("Create browser profile directory")?;
        let path = root.join("certificate-approvals.json");
        let lock = lock_store(root)?;
        let (exceptions, migrated) = read_snapshot(root, &path)?;
        let approvals = parse_approvals(exceptions)?;
        let store = Self {
            path,
            approvals,
            _lock: lock,
        };
        if migrated {
            store.save()?;
        }
        Ok(store)
    }

    fn into_listing(self) -> Vec<Approval> {
        let mut approvals: Vec<_> = self
            .approvals
            .into_values()
            .map(|saved| saved.approval)
            .collect();
        approvals.sort_by(|a, b| {
            a.host
                .cmp(&b.host)
                .then_with(|| b.valid_until.cmp(&a.valid_until))
        });
        approvals
    }

    fn save(&self) -> Result<()> {
        let exceptions: Vec<_> = self
            .approvals
            .values()
            .map(|saved| &saved.exception)
            .collect();
        crate::session::write_atomic(&self.path, |file| {
            Ok(serde_json::to_writer(file, &exceptions)?)
        })
    }

    fn persist(&mut self, host: &str, leaf: &TlsCertificate) -> Result<()> {
        let pem = leaf
            .certificate_pem()
            .context("Read rejected leaf certificate")?;
        self.save_grant(host, Grant::LeafPem(pem.into()))
    }

    fn save_grant(&mut self, host: &str, grant: Grant) -> Result<()> {
        let saved = SavedApproval::parse(Exception {
            host: host.to_owned(),
            grant,
        })?;
        self.approvals.insert(saved.approval.id.clone(), saved);
        self.save()
    }

    fn remove(&mut self, id: &str) -> Result<()> {
        ensure!(
            self.approvals.remove(id).is_some(),
            "Unknown certificate approval: {id}"
        );
        self.save()
    }
}

fn lock_store(root: &Path) -> Result<File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("certificate-approvals.lock"))
        .context("Open certificate approvals lock")?;
    lock.lock().context("Lock certificate approvals")?;
    Ok(lock)
}

fn read_snapshot(root: &Path, path: &Path) -> Result<(Vec<Exception>, bool)> {
    match fs::read(path) {
        Ok(bytes) => Ok((
            serde_json::from_slice(&bytes).context("Decode certificate approvals")?,
            false,
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok((read_legacy(root)?, true)),
        Err(error) => Err(error).context("Read certificate approvals"),
    }
}

fn parse_approvals(exceptions: Vec<Exception>) -> Result<BTreeMap<String, SavedApproval>> {
    exceptions
        .into_iter()
        .map(|exception| {
            let host = exception.host.clone();
            let saved = SavedApproval::parse(exception)
                .with_context(|| format!("Read approval for {host}"))?;
            Ok((saved.approval.id.clone(), saved))
        })
        .collect()
}

fn directory_entries(path: &Path) -> Result<Vec<fs::DirEntry>> {
    match fs::read_dir(path) {
        Ok(entries) => entries
            .collect::<std::io::Result<_>>()
            .with_context(|| format!("Read {}", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).with_context(|| format!("Read {}", path.display())),
    }
}

fn read_legacy(root: &Path) -> Result<Vec<Exception>> {
    let mut exceptions = read_legacy_directory(&root.join("certificate-exceptions"))?;
    for container in directory_entries(&root.join("containers"))? {
        if container.file_type()?.is_dir() {
            exceptions.extend(read_legacy_directory(
                &container.path().join("certificate-exceptions"),
            )?);
        }
    }
    Ok(exceptions)
}

fn read_legacy_directory(path: &Path) -> Result<Vec<Exception>> {
    let entries = directory_entries(path)?;
    entries
        .into_iter()
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension().is_some_and(|ext| ext == "json")).then_some(path)
        })
        .map(|path| {
            let bytes = fs::read(&path).with_context(|| format!("Read {}", path.display()))?;
            let exception: Exception = serde_json::from_slice(&bytes)
                .with_context(|| format!("Decode {}", path.display()))?;
            ensure!(
                matches!(exception.grant, Grant::LeafPem(_)),
                "Legacy approvals must be site certificates"
            );
            Ok(exception)
        })
        .collect()
}

pub(crate) fn list() -> Result<Vec<Approval>> {
    if crate::automation::Profile::is_enabled() {
        return Ok(Vec::new());
    }
    Ok(Store::open(&profile_root()?)?.into_listing())
}

pub(crate) fn remove(id: &str) -> Result<()> {
    ensure!(
        !crate::automation::Profile::is_enabled(),
        "Certificate approvals are unavailable in automation"
    );
    Store::open(&profile_root()?)?.remove(id)
}

pub(super) fn persist(host: &str, leaf: &TlsCertificate, root_pem: Option<&str>) -> Result<()> {
    ensure!(
        !crate::automation::Profile::is_enabled(),
        "Certificate approvals are unavailable in automation"
    );
    let profile = profile_root()?;
    if let Some(root) = root_pem {
        super::host_root::verify(host, leaf, root)
            .context("This root cannot verify the site certificate")?;
        return Store::open(&profile)?.save_grant(host, Grant::RootPem(root.to_owned()));
    }
    Store::open(&profile)?.persist(host, leaf)
}

pub(super) fn verifies_renewal(host: &str, leaf: &TlsCertificate) -> Result<bool> {
    if crate::automation::Profile::is_enabled() {
        return Ok(false);
    }
    let store = Store::open(&profile_root()?)?;
    for saved in store.approvals.values() {
        let Grant::RootPem(root) = &saved.exception.grant else {
            continue;
        };
        if saved.approval.host != host {
            continue;
        }
        match super::host_root::verify(host, leaf, root) {
            Ok(()) => return Ok(true),
            Err(error) => log::debug!("Host root rejected certificate: {error:#}"),
        }
    }
    Ok(false)
}

pub(super) fn restore(network: &NetworkSession) -> Result<()> {
    if crate::automation::Profile::is_enabled() {
        return Ok(());
    }
    let store = Store::open(&profile_root()?)?;
    for saved in store.approvals.values() {
        if !saved.approval.is_root {
            network.allow_tls_certificate_for_host(&saved.certificate, &saved.approval.host);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAF: &str = "-----BEGIN CERTIFICATE-----
MIIBfTCCASSgAwIBAgIUU7zRWIhLa9FHKc5Pr8Bit+PKDb4wCgYIKoZIzj0EAwIw
JTEjMCEGA1UEAwwaY2VydGlmaWNhdGUtZXhjZXB0aW9uLnRlc3QwHhcNMjYxMjAy
MTgxMzEwWhcNMzYxMTI5MTgxMzEwWjAlMSMwIQYDVQQDDBpjZXJ0aWZpY2F0ZS1l
eGNlcHRpb24udGVzdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABFr9xzaxqAEz
bOPzCQ0XVLmIoMkwa7GmzRLG7ArVNIFfb9A4TeFws3CHcZSYo7p7tsGNRgNHosLM
v1tKEHXLnKqjMjAwMB0GA1UdDgQWBBSRGquueK7YBZWIFsyviuvTWf6C1jAPBgNV
HRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0cAMEQCIFJsxIgBJoBO5hSge5FSQ7n/
vKSp9PgZnrQM+PpU1Ca9AiArvwCbCllS4KQpjdxjC0y17ul1tlLOZG+d5X8FQUZe
4A==
-----END CERTIFICATE-----\n";

    fn write_legacy(root: &Path, path: &str, host: &str, pem: &str) -> Result<()> {
        let exception = Exception {
            host: host.into(),
            grant: Grant::LeafPem(pem.into()),
        };
        crate::session::write_atomic(&root.join(path), |file| {
            Ok(serde_json::to_writer(file, &exception)?)
        })
    }

    #[test]
    fn unreadable_snapshot_or_legacy_directory_fails_without_rewriting_approvals() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let snapshot = root.join("certificate-approvals.json");
        fs::write(&snapshot, "[]")?;
        fs::set_permissions(&snapshot, fs::Permissions::from_mode(0o000))?;
        let snapshot_error = Store::open(root).err();
        fs::set_permissions(&snapshot, fs::Permissions::from_mode(0o600))?;
        assert!(snapshot_error.is_some());
        assert_eq!(fs::read(&snapshot)?, b"[]");

        fs::remove_file(&snapshot)?;
        write_legacy(
            root,
            "containers/work/certificate-exceptions/old.json",
            "example.test",
            LEAF,
        )?;
        let containers = root.join("containers");
        fs::set_permissions(&containers, fs::Permissions::from_mode(0o000))?;
        let legacy_error = Store::open(root).err();
        fs::set_permissions(&containers, fs::Permissions::from_mode(0o700))?;
        assert!(legacy_error.is_some());
        assert!(!snapshot.exists());
        Ok(())
    }

    #[test]
    fn migration_deduplicates_leaf_der_per_exact_host_and_removal_survives_reopen() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        write_legacy(
            root,
            "certificate-exceptions/shared.json",
            "example.test",
            LEAF,
        )?;
        write_legacy(
            root,
            "containers/active/certificate-exceptions/old.json",
            "example.test",
            &LEAF.replace('\n', "\r\n"),
        )?;
        write_legacy(
            root,
            "containers/retired/certificate-exceptions/other.json",
            "sub.example.test",
            LEAF,
        )?;
        let mut store = Store::open(root)?;
        assert_eq!(store.approvals.len(), 2);
        let approval = store
            .approvals
            .values()
            .find(|saved| saved.approval.host == "example.test")
            .unwrap();
        let id = approval.approval.id.clone();
        let leaf = TlsCertificate::from_pem(LEAF)?;
        assert_eq!(
            approval.approval.fingerprint,
            fingerprint(&leaf.certificate().unwrap())
        );
        assert!(store.remove("../certificate-approvals").is_err());
        store.persist("example.test", &leaf)?;
        assert_eq!(store.approvals.len(), 2);
        store.remove(&id)?;
        drop(store);
        let mut reopened = Store::open(root)?;
        assert_eq!(reopened.approvals.len(), 1);
        let remaining_id = reopened.approvals.keys().next().unwrap().clone();
        assert_eq!(
            reopened.approvals[&remaining_id].approval.host,
            "sub.example.test"
        );
        reopened.remove(&remaining_id)?;
        drop(reopened);
        assert!(Store::open(root)?.approvals.is_empty());
        Ok(())
    }

    #[test]
    fn invalid_legacy_certificate_fails_migration_without_marking_it_complete() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let path = "containers/retired/certificate-exceptions/invalid.json";
        write_legacy(root, path, "broken.test", "invalid certificate")?;
        assert!(Store::open(root).is_err());
        assert!(!root.join("certificate-approvals.json").exists());
        write_legacy(root, path, "broken.test", LEAF)?;
        assert_eq!(Store::open(root)?.approvals.len(), 1);
        Ok(())
    }

    const OTHER_LEAF: &str = "-----BEGIN CERTIFICATE-----
MIIBfjCCASSgAwIBAgIUSuebuDfkTDslWK1BL7N1k6kz4N0wCgYIKoZIzj0EAwIw
JTEjMCEGA1UEAwwaY2VydGlmaWNhdGUtZXhjZXB0aW9uLnRlc3QwHhcNMjYxMjAy
MTgxNjM5WhcNMzYxMTI5MTgxNjM5WjAlMSMwIQYDVQQDDBpjZXJ0aWZpY2F0ZS1l
eGNlcHRpb24udGVzdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABIPOo1WsudA1
mW/8bagFOLPyA1yE+c5EbnEQ9MH+PNNB1Ez8Eln+s2CnJ5XWTPNWhyl2z2JBBBrS
ys7QlJ2WV5GjMjAwMB0GA1UdDgQWBBSd/hINp4SGvnw8NGFgZO3WAAB5FTAPBgNV
HRMBAf8EBTADAQH/MAoGCCqGSM49BAMCA0gAMEUCIQCrykgVsCpowf2+/9lZnfcd
GRRfeH46GVqAcwRJ8/rBYgIgFooRspVKGP6bggckYuv0Mi2ZG4DZ3c+I6Trfv2mm
9D8=
-----END CERTIFICATE-----\n";

    #[test]
    fn listing_groups_hosts_with_latest_expiry_first() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut store = Store::open(temp.path())?;
        let earlier = TlsCertificate::from_pem(LEAF)?;
        let later = TlsCertificate::from_pem(OTHER_LEAF)?;
        store.persist("z.test", &later)?;
        store.persist("a.test", &earlier)?;
        store.persist("a.test", &later)?;
        drop(store);

        let approvals = Store::open(temp.path())?.into_listing();
        let rows: Vec<_> = approvals
            .iter()
            .map(|a| (a.host.as_str(), a.expiry_text(0)))
            .collect();
        assert_eq!(
            rows,
            [
                ("a.test", "2036-11-29 18:16:39 UTC".to_owned()),
                ("a.test", "2036-11-29 18:13:10 UTC".to_owned()),
                ("z.test", "2036-11-29 18:16:39 UTC".to_owned()),
            ]
        );
        Ok(())
    }

    #[test]
    fn listing_shows_issuer_and_marks_expiry_after_the_last_valid_second() -> Result<()> {
        let saved = SavedApproval::parse(Exception {
            host: "example.test".into(),
            grant: Grant::LeafPem(LEAF.into()),
        })?;
        let approval = saved.approval;
        assert_eq!(
            approval.issuer.as_deref(),
            Some("CN=certificate-exception.test")
        );
        let last_second = glib::DateTime::from_iso8601("2036-11-29T18:13:10Z", None)?.to_unix();
        assert_eq!(approval.expiry_text(last_second), "2036-11-29 18:13:10 UTC");
        assert_eq!(
            approval.expiry_text(last_second + 1),
            "2036-11-29 18:13:10 UTC (expired)"
        );
        Ok(())
    }

    #[test]
    fn separate_leaves_for_one_host_have_independent_approvals() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut store = Store::open(temp.path())?;
        let host = "::ffff:c000:280";
        store.persist(host, &TlsCertificate::from_pem(LEAF)?)?;
        let first_id = store.approvals.keys().next().unwrap().clone();
        store.persist(host, &TlsCertificate::from_pem(OTHER_LEAF)?)?;
        assert_eq!(store.approvals.len(), 2);
        let second = store
            .approvals
            .values()
            .find(|saved| saved.approval.id != first_id)
            .unwrap();
        let second_fingerprint = second.approval.fingerprint.clone();
        assert_ne!(
            store.approvals[&first_id].approval.fingerprint,
            second_fingerprint
        );
        store.remove(&first_id)?;
        drop(store);
        let reopened = Store::open(temp.path())?;
        assert_eq!(reopened.approvals.len(), 1);
        assert_eq!(
            reopened
                .approvals
                .values()
                .next()
                .unwrap()
                .approval
                .fingerprint,
            second_fingerprint
        );
        Ok(())
    }

    #[test]
    fn host_root_and_leaf_grants_survive_reopen_and_are_removed_independently() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let host = "example.test";
        let mut store = Store::open(temp.path())?;
        store.persist(host, &TlsCertificate::from_pem(LEAF)?)?;
        store.save_grant(host, Grant::RootPem(LEAF.into()))?;
        drop(store);
        let mut store = Store::open(temp.path())?;
        assert_eq!(store.approvals.len(), 2);
        let root = store
            .approvals
            .values()
            .find(|saved| saved.approval.is_root)
            .unwrap();
        assert_eq!(root.approval.host, host);
        let id = root.approval.id.clone();
        store.remove(&id)?;
        drop(store);
        let remaining = Store::open(temp.path())?.into_listing();
        assert_eq!(remaining.len(), 1);
        assert!(!remaining[0].is_root);
        Ok(())
    }

    #[test]
    fn completed_migration_ignores_later_legacy_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        write_legacy(root, "certificate-exceptions/a.json", "a.test", LEAF)?;
        assert_eq!(Store::open(root)?.approvals.len(), 1);
        write_legacy(root, "certificate-exceptions/b.json", "b.test", LEAF)?;
        let hosts: Vec<_> = Store::open(root)?
            .approvals
            .into_values()
            .map(|saved| saved.approval.host)
            .collect();
        assert_eq!(hosts, ["a.test"]);
        Ok(())
    }

    #[test]
    fn wildcard_hosts_cannot_be_approved() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut store = Store::open(temp.path())?;
        let leaf = TlsCertificate::from_pem(LEAF)?;
        assert!(store.persist("*.example.test", &leaf).is_err());
        // Approvals match the exact host, so only its canonical spelling is saved.
        assert!(store.persist("Example.test", &leaf).is_err());
        assert!(store.approvals.is_empty());
        Ok(())
    }

    #[test]
    fn migration_reads_only_json_files_and_container_directories() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        write_legacy(root, "certificate-exceptions/a.json", "a.test", LEAF)?;
        fs::write(root.join("certificate-exceptions/notes.txt"), "not json")?;
        fs::create_dir_all(root.join("containers"))?;
        fs::write(root.join("containers/index.toml"), "")?;
        let hosts: Vec<_> = Store::open(root)?
            .approvals
            .into_values()
            .map(|saved| saved.approval.host)
            .collect();
        assert_eq!(hosts, ["a.test"]);
        Ok(())
    }

    #[test]
    fn leaf_fingerprint_hashes_der_bytes() {
        assert_eq!(
            fingerprint(&[1, 2, 3]),
            "03:90:58:C6:F2:C0:CB:49:2C:53:3B:0A:4D:14:EF:77:CC:0F:78:AB:CC:CE:D5:28:7D:84:A1:A2:01:1C:FB:81"
        );
    }
}
