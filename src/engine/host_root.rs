//! Verify one TLS peer against the root approved for this host, not the system store.

use anyhow::{Context as _, Result, ensure};
use gio::{TlsCertificate, prelude::TlsCertificateExt as _};
use openssl::{
    stack::Stack,
    x509::{
        X509, X509PurposeId, X509StoreContext, X509VerifyResult,
        store::X509StoreBuilder,
        verify::{X509CheckFlags, X509VerifyParam},
    },
};
use std::{iter, net::IpAddr};

fn parse_root(pem: &str) -> Result<(X509, String)> {
    let authority = crate::ca_store::parse_authority(pem)?;
    let root = X509::from_pem(authority.pem.as_bytes())?;
    ensure!(
        root.issued(&root) == X509VerifyResult::OK,
        "CA is not self-issued"
    );
    let key = root.public_key()?;
    ensure!(root.verify(&key)?, "Invalid CA self-signature");
    Ok((root, authority.pem))
}

fn issuers(leaf: &TlsCertificate) -> impl Iterator<Item = TlsCertificate> {
    iter::successors(leaf.issuer(), |cert| cert.issuer())
}

pub(crate) fn presented_root(leaf: &TlsCertificate) -> Option<String> {
    let last = issuers(leaf).last()?;
    if last.is_same(leaf) {
        return None;
    }
    let pem = last.certificate_pem()?;
    let (_, canonical) = parse_root(&pem).ok()?;
    Some(canonical)
}

fn valid_dns_label(label: &str) -> bool {
    const MAX_LABEL_LEN: usize = 63;
    if label.is_empty() || label.len() > MAX_LABEL_LEN {
        return false;
    }
    let alphanumeric_ends = !label.starts_with('-') && !label.ends_with('-');
    alphanumeric_ends
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn server_params(host: &str) -> Result<X509VerifyParam> {
    let mut params = X509VerifyParam::new()?;
    params.set_purpose(X509PurposeId::SSL_SERVER)?;
    if let Ok(ip) = host.parse::<IpAddr>() {
        params.set_ip(ip)?;
        return Ok(params);
    }

    // A leading dot requests suffix matching in OpenSSL, and an empty name disables checks.
    const MAX_HOST_LEN: usize = 253;
    ensure!(
        host.len() <= MAX_HOST_LEN && host.split('.').all(valid_dns_label),
        "Invalid TLS hostname"
    );
    ensure!(
        matches!(url::Host::parse(host)?, url::Host::Domain(_)),
        "Invalid IP address"
    );
    params
        .set_hostflags(X509CheckFlags::NO_PARTIAL_WILDCARDS | X509CheckFlags::NEVER_CHECK_SUBJECT);
    params.set_host(host)?;
    Ok(params)
}

fn read_certificate(cert: &TlsCertificate) -> Result<X509> {
    let der = cert.certificate().context("Missing TLS certificate DER")?;
    X509::from_der(&der).context("Parse TLS certificate")
}

pub(crate) fn verify(host: &str, leaf: &TlsCertificate, root_pem: &str) -> Result<()> {
    let (root, _) = parse_root(root_pem)?;
    let peer = read_certificate(leaf)?;
    ensure!(peer != root, "The site certificate is the approved root");
    let mut store = X509StoreBuilder::new()?;
    store.add_cert(root)?;
    let params = server_params(host)?;
    store.set_param(&params)?;

    let mut untrusted = Stack::new()?;
    for issuer in issuers(leaf) {
        untrusted.push(read_certificate(&issuer)?)?;
    }
    let mut context = X509StoreContext::new()?;
    let (valid, error) = context.init(&store.build(), &peer, &untrusted, |ctx| {
        Ok((ctx.verify_cert()?, ctx.error()))
    })?;
    ensure!(
        valid,
        "TLS certificate verification failed for {host}: {error}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openssl::{
        asn1::Asn1Time,
        bn::{BigNum, MsbOption},
        hash::MessageDigest,
        pkey::{PKey, Private},
        x509::{
            X509Builder, X509Name,
            extension::{BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectAlternativeName},
        },
    };

    const HOST: &str = "service.example.test";

    #[derive(Clone, Copy, Debug)]
    enum Profile {
        Ca,
        Server,
        Client,
        Expired,
        Future,
    }

    struct Cert {
        key: PKey<Private>,
        cert: X509,
        pem: String,
    }

    fn issue(name: &str, profile: Profile, issuer: Option<&Cert>) -> Result<Cert> {
        let key = PKey::ec_gen("prime256v1")?;
        let mut subject = X509Name::builder()?;
        subject.append_entry_by_text("CN", name)?;
        let subject = subject.build();
        let mut serial = BigNum::new()?;
        serial.rand(128, MsbOption::ONE, false)?;
        let serial = serial.to_asn1_integer()?;
        let mut builder = X509::builder()?;
        builder.set_version(2)?;
        builder.set_serial_number(&serial)?;
        builder.set_subject_name(&subject)?;
        let signer = issuer.map_or(subject.as_ref(), |ca| ca.cert.subject_name());
        builder.set_issuer_name(signer)?;
        builder.set_pubkey(&key)?;
        set_validity(&mut builder, profile)?;
        add_extensions(&mut builder, profile)?;
        let signing_key = issuer.map_or(&key, |ca| &ca.key);
        builder.sign(signing_key, MessageDigest::sha256())?;
        let cert = builder.build();
        let pem = String::from_utf8(cert.to_pem()?)?;
        Ok(Cert { key, cert, pem })
    }

    fn set_validity(builder: &mut X509Builder, profile: Profile) -> Result<()> {
        let (start, end) = match profile {
            Profile::Expired => (Asn1Time::from_unix(0)?, Asn1Time::from_unix(1)?),
            Profile::Future => (Asn1Time::days_from_now(1)?, Asn1Time::days_from_now(2)?),
            _ => (Asn1Time::days_from_now(0)?, Asn1Time::days_from_now(2)?),
        };
        builder.set_not_before(&start)?;
        builder.set_not_after(&end)?;
        Ok(())
    }

    fn add_extensions(builder: &mut X509Builder, profile: Profile) -> Result<()> {
        if matches!(profile, Profile::Ca) {
            builder.append_extension(BasicConstraints::new().critical().ca().build()?)?;
            builder.append_extension(KeyUsage::new().critical().key_cert_sign().build()?)?;
            return Ok(());
        }
        builder.append_extension(BasicConstraints::new().critical().build()?)?;
        let mut purpose = ExtendedKeyUsage::new();
        match profile {
            Profile::Client => purpose.client_auth(),
            _ => purpose.server_auth(),
        };
        builder.append_extension(purpose.build()?)?;
        let names = SubjectAlternativeName::new()
            .dns(HOST)
            .dns("192.0.2.2")
            .ip("192.0.2.1")
            .ip("2001:db8::1")
            .build(&builder.x509v3_context(None, None))?;
        builder.append_extension(names)?;
        Ok(())
    }

    #[test]
    fn accepts_rotated_intermediates_and_leaves_with_or_without_the_root() -> Result<()> {
        let root = issue("Root", Profile::Ca, None)?;
        for name in ["First issuer", "Second issuer"] {
            let issuer = issue(name, Profile::Ca, Some(&root))?;
            for _ in 0..2 {
                let leaf = issue(HOST, Profile::Server, Some(&issuer))?;
                let chain = format!("{}{}", leaf.pem, issuer.pem);
                let partial = TlsCertificate::from_pem(&chain)?;
                verify(HOST, &partial, &root.pem)?;
                assert_eq!(presented_root(&partial), None);
                let full = TlsCertificate::from_pem(&(chain + &root.pem))?;
                verify(HOST, &full, &root.pem)?;
                assert_eq!(presented_root(&full).as_ref(), Some(&root.pem));
                assert!(verify(HOST, &full, &issuer.pem).is_err());
                let missing = TlsCertificate::from_pem(&leaf.pem)?;
                assert!(verify(HOST, &missing, &root.pem).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn rejects_unapproved_roots_and_invalid_signatures() -> Result<()> {
        let approved = issue("Root", Profile::Ca, None)?;
        let other = issue("Root", Profile::Ca, None)?;
        let leaf = issue(HOST, Profile::Server, Some(&other))?;
        let full = TlsCertificate::from_pem(&format!("{}{}", leaf.pem, other.pem))?;
        verify(HOST, &full, &other.pem)?;
        assert!(verify(HOST, &full, &approved.pem).is_err());
        assert!(verify(HOST, &full, &leaf.pem).is_err());
        assert!(verify(HOST, &full, "invalid").is_err());
        assert!(verify(HOST, &full, &format!("{}{}", other.pem, approved.pem)).is_err());

        // Same issuer and subject name, but the CA was signed with another key.
        let invalid = issue("Root", Profile::Ca, Some(&approved))?;
        let leaf = issue(HOST, Profile::Server, Some(&invalid))?;
        let chain = TlsCertificate::from_pem(&format!("{}{}", leaf.pem, invalid.pem))?;
        assert_eq!(presented_root(&chain), None);
        assert!(verify(HOST, &chain, &invalid.pem).is_err());
        assert_eq!(
            presented_root(&TlsCertificate::from_pem(&approved.pem)?),
            None
        );
        Ok(())
    }

    #[test]
    fn matches_dns_and_ip_subject_alternative_names_by_type() -> Result<()> {
        let root = issue("Root", Profile::Ca, None)?;
        let leaf = issue("wrong.example.test", Profile::Server, Some(&root))?;
        let peer = TlsCertificate::from_pem(&leaf.pem)?;
        for host in [HOST, "192.0.2.1", "2001:db8::1"] {
            verify(host, &peer, &root.pem)?;
        }
        for host in [
            "wrong.example.test",
            "192.0.2.2",
            "2001:db8::2",
            "",
            ".example.test",
            "*.example.test",
            "service.example.test\0",
        ] {
            assert!(verify(host, &peer, &root.pem).is_err(), "accepted {host:?}");
        }
        Ok(())
    }

    #[test]
    fn rejects_invalid_dates_and_client_only_certificates() -> Result<()> {
        let root = issue("Root", Profile::Ca, None)?;
        for profile in [Profile::Expired, Profile::Future, Profile::Client] {
            let leaf = issue(HOST, profile, Some(&root))?;
            let peer = TlsCertificate::from_pem(&leaf.pem)?;
            assert!(
                verify(HOST, &peer, &root.pem).is_err(),
                "accepted {profile:?}"
            );
        }
        Ok(())
    }
}
