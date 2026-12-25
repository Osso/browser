//! ES256 makeCredential. Verify the original CTAP response before removing attestation.
use super::{
    CStr, CString, Device, FIDO_ERR_PIN_REQUIRED, FIDO_OPT_FALSE, FIDO_OPT_TRUE, FidoDev, NonNull,
    PreparedRequest, URL_SAFE_NO_PAD, UsbResult, c_char, c_int, decode_field, decode_hash,
    ffi_bytes, ptr, set_result, validate_authenticator_data,
};
use anyhow::{Context, Result, ensure};
use base64::Engine as _;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const COSE_ES256: c_int = -7;
const FIDO_ERR_CREDENTIAL_EXCLUDED: c_int = 0x19;
const ATTESTED_CREDENTIAL_DATA: u8 = 0x40;
const AAGUID: std::ops::Range<usize> = 37..53;
const MAX_CREDENTIAL_ID: usize = 1023;

#[repr(C)]
struct FidoCred {
    _opaque: [u8; 0],
}

#[repr(C)]
struct FidoInfo {
    _opaque: [u8; 0],
}

#[link(name = "fido2")]
unsafe extern "C" {
    fn fido_dev_is_fido2(dev: *const FidoDev) -> bool;
    fn fido_cbor_info_new() -> *mut FidoInfo;
    fn fido_cbor_info_free(info: *mut *mut FidoInfo);
    fn fido_dev_get_cbor_info(dev: *mut FidoDev, info: *mut FidoInfo) -> c_int;
    fn fido_cbor_info_options_len(info: *const FidoInfo) -> usize;
    fn fido_cbor_info_options_name_ptr(info: *const FidoInfo) -> *mut *mut c_char;
    fn fido_cbor_info_options_value_ptr(info: *const FidoInfo) -> *const bool;

    fn fido_cred_new() -> *mut FidoCred;
    fn fido_cred_free(cred: *mut *mut FidoCred);
    fn fido_cred_set_type(cred: *mut FidoCred, alg: c_int) -> c_int;
    fn fido_cred_set_clientdata_hash(cred: *mut FidoCred, hash: *const u8, len: usize) -> c_int;
    fn fido_cred_set_rp(cred: *mut FidoCred, id: *const c_char, name: *const c_char) -> c_int;
    fn fido_cred_set_user(
        cred: *mut FidoCred,
        id: *const u8,
        len: usize,
        name: *const c_char,
        display_name: *const c_char,
        icon: *const c_char,
    ) -> c_int;
    fn fido_cred_exclude(cred: *mut FidoCred, id: *const u8, len: usize) -> c_int;
    fn fido_cred_set_rk(cred: *mut FidoCred, rk: c_int) -> c_int;
    fn fido_cred_set_uv(cred: *mut FidoCred, uv: c_int) -> c_int;
    fn fido_dev_make_cred(dev: *mut FidoDev, cred: *mut FidoCred, pin: *const c_char) -> c_int;
    fn fido_cred_x5c_len(cred: *const FidoCred) -> usize;
    fn fido_cred_verify(cred: *const FidoCred) -> c_int;
    fn fido_cred_verify_self(cred: *const FidoCred) -> c_int;
    fn fido_cred_authdata_raw_ptr(cred: *const FidoCred) -> *const u8;
    fn fido_cred_authdata_raw_len(cred: *const FidoCred) -> usize;
    fn fido_cred_id_ptr(cred: *const FidoCred) -> *const u8;
    fn fido_cred_id_len(cred: *const FidoCred) -> usize;
    fn fido_cred_pubkey_ptr(cred: *const FidoCred) -> *const u8;
    fn fido_cred_pubkey_len(cred: *const FidoCred) -> usize;
}

struct Info(NonNull<FidoInfo>);

impl Drop for Info {
    fn drop(&mut self) {
        unsafe { fido_cbor_info_free(&mut self.0.as_ptr()) };
    }
}

fn supports_resident_key(device: &Device) -> Result<bool> {
    let dev = device.ptr.as_ptr();
    if !unsafe { fido_dev_is_fido2(dev) } {
        return Ok(false);
    }
    let info = Info(NonNull::new(unsafe { fido_cbor_info_new() }).context("allocate CTAP info")?);
    let raw = info.0.as_ptr();
    set_result(
        unsafe { fido_dev_get_cbor_info(dev, raw) },
        "read CTAP options",
    )?;
    // SAFETY: getInfo owns parallel name and value arrays until info is dropped.
    unsafe {
        let names = fido_cbor_info_options_name_ptr(raw);
        let values = fido_cbor_info_options_value_ptr(raw);
        for index in 0..fido_cbor_info_options_len(raw) {
            ensure!(
                !names.is_null() && !values.is_null(),
                "missing CTAP options"
            );
            let name = *names.add(index);
            ensure!(!name.is_null(), "missing CTAP option name");
            if CStr::from_ptr(name) == c"rk" {
                return Ok(*values.add(index));
            }
        }
    }
    Ok(false)
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Preference {
    Required,
    Preferred,
    Discouraged,
}

impl Preference {
    fn enabled(self, supported: impl FnOnce() -> Result<bool>) -> Result<bool> {
        match self {
            Self::Required => Ok(true),
            Self::Preferred => supported(),
            Self::Discouraged => Ok(false),
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct CreateRequest {
    origin: String,
    rp_id: String,
    rp_name: String,
    user_id: String,
    user_name: String,
    user_display_name: String,
    client_data_hash: String,
    exclude_credentials: Vec<String>,
    user_verification: Preference,
    resident_key: Preference,
    #[serde(default)]
    app_id: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Registration {
    pub(super) origin: String,
    rp_id: CString,
    app_id: Option<CString>,
    rp_name: CString,
    user_id: Vec<u8>,
    user_name: CString,
    display_name: CString,
    hash: Vec<u8>,
    exclude: Vec<Vec<u8>>,
    verification: Preference,
    resident: Preference,
}

fn name(value: String) -> Result<CString> {
    ensure!(
        value.len() <= crate::MAX_FIELD_BYTES,
        "registration name too long"
    );
    CString::new(value).context("registration name contains a NUL byte")
}

fn excluded_id(encoded: &str) -> Result<Vec<u8>> {
    let id = decode_field("excluded credential ID", encoded)?;
    ensure!(
        (1..=MAX_CREDENTIAL_ID).contains(&id.len()),
        "invalid excluded credential ID length"
    );
    Ok(id)
}

impl Registration {
    pub(super) fn prepare(input: CreateRequest) -> Result<Self> {
        crate::validate_origin(&input.origin)?;
        crate::validate_rp_and_ids(&input.rp_id, &input.exclude_credentials)?;
        let user_id = decode_field("user ID", &input.user_id)?;
        ensure!((1..=64).contains(&user_id.len()), "invalid user ID length");
        let exclude = input
            .exclude_credentials
            .iter()
            .map(|id| excluded_id(id))
            .collect::<Result<_>>()?;
        Ok(Self {
            origin: input.origin,
            rp_id: CString::new(input.rp_id).context("RP ID contains a NUL byte")?,
            app_id: super::app_id(input.app_id.as_deref())?,
            rp_name: name(input.rp_name)?,
            user_id,
            user_name: name(input.user_name)?,
            display_name: name(input.user_display_name)?,
            hash: decode_hash(&input.client_data_hash)?,
            exclude,
            verification: input.user_verification,
            resident: input.resident_key,
        })
    }

    /// CTAP checks the excluded IDs only for the RP ID. Look for a U2F
    /// registration of the same IDs under the AppID; a match needs a touch.
    fn find_app_id_credential(&self, device: &Device, pin: Option<&CStr>) -> Result<UsbResult> {
        let Some(app_id) = self.app_id.as_ref().filter(|_| !self.exclude.is_empty()) else {
            return Ok(UsbResult::NoCredential);
        };
        let request = PreparedRequest {
            rp_id: app_id.clone(),
            app_id: None,
            client_data_hash: self.hash.clone(),
            credentials: self.exclude.clone(),
            uv: 0,
        };
        super::get_assertion(device, &request, app_id, pin)
    }

    pub(super) fn make_credential(&self, device: &Device, pin: Option<&CStr>) -> Result<UsbResult> {
        if pin.is_none()
            && self.verification != Preference::Discouraged
            && device.needs_pin_for_uv()
        {
            return Ok(UsbResult::PinRequired);
        }
        match self.find_app_id_credential(device, pin)? {
            UsbResult::NoCredential => (),
            UsbResult::Assertion { .. } => return Ok(UsbResult::Excluded),
            refused => return Ok(refused),
        }
        let resident = self.resident.enabled(|| supports_resident_key(device))?;
        let verify = self
            .verification
            .enabled(|| Ok(unsafe { super::fido_dev_has_uv(device.ptr.as_ptr()) }))?;
        let credential = Credential::configure(self, resident, verify, pin.is_some())?;
        let pin_ptr = pin.map_or(ptr::null(), CStr::as_ptr);
        let status =
            unsafe { fido_dev_make_cred(device.ptr.as_ptr(), credential.0.as_ptr(), pin_ptr) };
        match status {
            0 => credential.attestation(self, resident, verify || pin.is_some()),
            _ => Ok(registration_failure(status, pin.is_some())),
        }
    }
}

fn registration_failure(status: c_int, with_pin: bool) -> UsbResult {
    match status {
        FIDO_ERR_CREDENTIAL_EXCLUDED => UsbResult::Excluded,
        FIDO_ERR_PIN_REQUIRED if !with_pin => UsbResult::PinRequired,
        _ => {
            eprintln!("CTAP makeCredential failed: {}", super::error_text(status));
            UsbResult::Denied
        }
    }
}

struct Credential(NonNull<FidoCred>);

impl Drop for Credential {
    fn drop(&mut self) {
        unsafe { fido_cred_free(&mut self.0.as_ptr()) };
    }
}

fn option(enabled: bool) -> c_int {
    if enabled {
        FIDO_OPT_TRUE
    } else {
        FIDO_OPT_FALSE
    }
}

impl Credential {
    fn set_identity(&self, request: &Registration) -> Result<()> {
        let raw = self.0.as_ptr();
        // SAFETY: setters copy their inputs; all buffers remain live through each call.
        unsafe {
            set_result(
                fido_cred_set_rp(raw, request.rp_id.as_ptr(), request.rp_name.as_ptr()),
                "set RP",
            )?;
            set_result(
                fido_cred_set_user(
                    raw,
                    request.user_id.as_ptr(),
                    request.user_id.len(),
                    request.user_name.as_ptr(),
                    request.display_name.as_ptr(),
                    ptr::null(),
                ),
                "set user",
            )
        }
    }

    fn configure(
        request: &Registration,
        resident: bool,
        verify: bool,
        with_pin: bool,
    ) -> Result<Self> {
        let cred =
            Self(NonNull::new(unsafe { fido_cred_new() }).context("allocate CTAP credential")?);
        let raw = cred.0.as_ptr();
        cred.set_identity(request)?;
        unsafe {
            set_result(fido_cred_set_type(raw, COSE_ES256), "set ES256")?;
            set_result(
                fido_cred_set_clientdata_hash(raw, request.hash.as_ptr(), request.hash.len()),
                "set client data hash",
            )?;
            for id in &request.exclude {
                set_result(
                    fido_cred_exclude(raw, id.as_ptr(), id.len()),
                    "exclude credential",
                )?;
            }
            set_result(fido_cred_set_rk(raw, option(resident)), "set resident key")?;
            if !with_pin {
                set_result(
                    fido_cred_set_uv(raw, option(verify)),
                    "set user verification",
                )?;
            }
        }
        Ok(cred)
    }

    fn verify_signature(&self) -> Result<()> {
        // Check the signature, not certificate trust. The RP receives no attestation statement.
        let raw = self.0.as_ptr();
        let status = unsafe {
            if fido_cred_x5c_len(raw) == 0 {
                fido_cred_verify_self(raw)
            } else {
                fido_cred_verify(raw)
            }
        };
        set_result(status, "verify credential attestation")
    }

    fn signed_fields(&self) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        self.verify_signature()?;
        let raw = self.0.as_ptr();
        // libfido2 parses the ID and ES256 coordinates from the signed authenticator data.
        unsafe {
            Ok((
                ffi_bytes(
                    fido_cred_authdata_raw_ptr(raw),
                    fido_cred_authdata_raw_len(raw),
                    "authenticator data",
                )?,
                ffi_bytes(
                    fido_cred_id_ptr(raw),
                    fido_cred_id_len(raw),
                    "credential ID",
                )?,
                ffi_bytes(
                    fido_cred_pubkey_ptr(raw),
                    fido_cred_pubkey_len(raw),
                    "public key",
                )?,
            ))
        }
    }

    fn attestation(
        &self,
        request: &Registration,
        resident: bool,
        require_uv: bool,
    ) -> Result<UsbResult> {
        let (mut data, id, xy) = self.signed_fields()?;
        validate_registration(&data, &id, request, require_uv)?;
        data[AAGUID].fill(0);
        Ok(UsbResult::Attestation {
            credential_id: URL_SAFE_NO_PAD.encode(id),
            authenticator_data: URL_SAFE_NO_PAD.encode(&data),
            attestation_object: URL_SAFE_NO_PAD.encode(none_attestation(&data)?),
            public_key: URL_SAFE_NO_PAD.encode(public_key_der(&xy)?),
            resident_key: resident,
        })
    }
}

fn validate_registration(
    data: &[u8],
    id: &[u8],
    request: &Registration,
    require_uv: bool,
) -> Result<()> {
    validate_authenticator_data(data, require_uv)?;
    ensure!(
        data[32] & ATTESTED_CREDENTIAL_DATA != 0,
        "missing attested credential data"
    );
    ensure!(
        data[..32] == Sha256::digest(request.rp_id.as_bytes())[..],
        "RP ID hash mismatch"
    );
    ensure!(
        (1..=MAX_CREDENTIAL_ID).contains(&id.len()),
        "invalid credential ID length"
    );
    ensure!(
        !request.exclude.iter().any(|excluded| excluded == id),
        "returned excluded credential"
    );
    let offset = AAGUID.end + 2;
    ensure!(
        data.len() > offset + id.len(),
        "truncated attested credential"
    );
    let length = u16::from_be_bytes([data[AAGUID.end], data[AAGUID.end + 1]]);
    ensure!(
        usize::from(length) == id.len() && &data[offset..offset + id.len()] == id,
        "credential ID mismatch"
    );
    Ok(())
}

fn public_key_der(xy: &[u8]) -> Result<Vec<u8>> {
    // SubjectPublicKeyInfo: id-ecPublicKey, prime256v1, uncompressed point.
    const PREFIX: &[u8] = b"\x30\x59\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07\x03\x42\x00\x04";
    ensure!(xy.len() == 64, "invalid ES256 key length");
    Ok([PREFIX, xy].concat())
}

fn none_attestation(data: &[u8]) -> Result<Vec<u8>> {
    // Canonical CBOR: {fmt: "none", attStmt: {}, authData: bstr}.
    let mut object = b"\xa3cfmtdnonegattStmt\xa0hauthData".to_vec();
    let length = u16::try_from(data.len()).context("authenticator data too long")?;
    match length {
        0..=23 => object.push(0x40 + length as u8),
        24..=255 => object.extend([0x58, length as u8]),
        _ => {
            object.push(0x59);
            object.extend(length.to_be_bytes());
        }
    }
    object.extend_from_slice(data);
    Ok(object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    unsafe extern "C" {
        fn fido_cred_set_authdata_raw(cred: *mut FidoCred, data: *const u8, len: usize) -> c_int;
        fn fido_cred_set_fmt(cred: *mut FidoCred, fmt: *const c_char) -> c_int;
        fn fido_cred_set_sig(cred: *mut FidoCred, sig: *const u8, len: usize) -> c_int;
        fn fido_cred_set_attobj(cred: *mut FidoCred, object: *const u8, len: usize) -> c_int;
        fn fido_cred_fmt(cred: *const FidoCred) -> *const c_char;
    }

    // Synthetic ES256 self-attestation: generator point, test scalar and nonce 1.
    // UP, UV, AT, counter 3, nonzero AAGUID, credential ID 01 02 03.
    const DATA: &str = "myY_vLWJhTE3sz3cr6W8xUA0ZOrU2nZtD4GTSL-NRyxFAAAAA5mZmZmZmZmZmZmZmZmZmZkAAwECA6UBAgMmIAEhWCBrF9Hy4SxCR_i85uVjpEDydwN9gS3rM6D0oTlF2JjCliJYIE_jQuL-Gn-bjufrSnwPnhYrzjNXazFezsu2QGg3v1H1";
    const SIGNATURE: &str = "MEUCIGsX0fLhLEJH-Lzm5WOkQPJ3A32BLeszoPShOUXYmMKWAiEAth2j7UYkCgInty9CfI4F3SmTNnbW2G3RXsTJ6cnnuo4";
    const DER: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEaxfR8uEsQkf4vOblY6RA8ncDfYEt6zOg9KE5RdiYwpZP40Li_hp_m47n60p8D54WK84zV2sxXs7LtkBoN79R9Q";

    fn input() -> CreateRequest {
        serde_json::from_value(json!({
            "origin":"https://example.test", "rp_id":"example.test", "rp_name":"Example",
            "user_id":"_w", "user_name":"test", "user_display_name":"Test User",
            "client_data_hash":URL_SAFE_NO_PAD.encode([5; 32]), "exclude_credentials":["BAU"],
            "user_verification":"required", "resident_key":"required"
        }))
        .unwrap()
    }

    fn synthetic_credential(request: &Registration) -> Credential {
        unsafe { super::super::fido_init(0) };
        let cred = Credential::configure(request, true, true, false).unwrap();
        let raw = cred.0.as_ptr();
        let data = URL_SAFE_NO_PAD.decode(DATA).unwrap();
        let sig = URL_SAFE_NO_PAD.decode(SIGNATURE).unwrap();
        unsafe {
            assert_eq!(fido_cred_set_fmt(raw, c"packed".as_ptr()), 0);
            assert_eq!(
                fido_cred_set_authdata_raw(raw, data.as_ptr(), data.len()),
                0
            );
            assert_eq!(fido_cred_set_sig(raw, sig.as_ptr(), sig.len()), 0);
        }
        cred
    }

    #[test]
    fn verifies_packed_before_emitting_none_and_der() {
        let request = Registration::prepare(input()).unwrap();
        let credential = synthetic_credential(&request);
        let reply = credential.attestation(&request, true, true).unwrap();
        let wire = serde_json::to_value(reply).unwrap();
        let mut expected = URL_SAFE_NO_PAD.decode(DATA).unwrap();
        expected[37..53].fill(0);
        let object = URL_SAFE_NO_PAD
            .decode(wire["attestation_object"].as_str().unwrap())
            .unwrap();
        assert_eq!(wire["type"], "attestation");
        assert_eq!(wire["credential_id"], "AQID");
        assert_eq!(wire["resident_key"], true);
        assert_eq!(wire["public_key"], DER);
        assert_eq!(
            wire["authenticator_data"],
            URL_SAFE_NO_PAD.encode(&expected)
        );
        let decoded = Credential::configure(&request, true, true, false).unwrap();
        let raw = decoded.0.as_ptr();
        unsafe {
            assert_eq!(fido_cred_set_attobj(raw, object.as_ptr(), object.len()), 0);
            let format = fido_cred_fmt(raw);
            assert!(!format.is_null());
            assert_eq!(CStr::from_ptr(format), c"none");
            assert_eq!(
                ffi_bytes(
                    fido_cred_authdata_raw_ptr(raw),
                    fido_cred_authdata_raw_len(raw),
                    "data"
                )
                .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn rejects_wrong_client_hash_and_excluded_signed_id() {
        let mut request = Registration::prepare(input()).unwrap();
        request.hash[0] ^= 1;
        assert!(
            synthetic_credential(&request)
                .attestation(&request, true, true)
                .is_err()
        );
        request.hash[0] ^= 1;
        request.exclude.push(vec![1, 2, 3]);
        assert!(
            synthetic_credential(&request)
                .attestation(&request, true, true)
                .is_err()
        );
    }

    #[test]
    fn rejects_wrong_rp_missing_flags_and_inconsistent_ids() {
        let request = Registration::prepare(input()).unwrap();
        let data = URL_SAFE_NO_PAD.decode(DATA).unwrap();
        let id = [1, 2, 3];
        for (index, mask) in [(0, 1), (32, 1), (32, 4), (32, 0x40), (54, 1), (55, 1)] {
            let mut invalid = data.clone();
            invalid[index] ^= mask;
            assert!(validate_registration(&invalid, &id, &request, true).is_err());
        }
        assert!(validate_registration(&data[..54], &id, &request, true).is_err());
        let mut no_uv = data;
        no_uv[32] &= !super::super::USER_VERIFIED;
        validate_registration(&no_uv, &id, &request, false).unwrap();
    }

    #[test]
    fn rejects_invalid_fields_before_discovery() {
        let edits: &[fn(&mut CreateRequest)] = &[
            |r| r.user_id.clear(),
            |r| r.user_id = URL_SAFE_NO_PAD.encode([0; 65]),
            |r| r.user_id = "_w==".into(),
            |r| r.user_name.push('\0'),
            |r| r.client_data_hash = "AQID".into(),
            |r| r.exclude_credentials.push("/w==".into()),
            |r| r.exclude_credentials.push(String::new()),
            |r| r.exclude_credentials = vec!["AQ".into(); crate::MAX_CREDENTIALS + 1],
        ];
        for edit in edits {
            let mut request = input();
            edit(&mut request);
            assert!(Registration::prepare(request).is_err());
        }
    }

    #[test]
    fn only_preferred_depends_on_device_capabilities() {
        for supported in [false, true] {
            assert!(Preference::Required.enabled(|| Ok(supported)).unwrap());
            assert_eq!(
                Preference::Preferred.enabled(|| Ok(supported)).unwrap(),
                supported
            );
            assert!(!Preference::Discouraged.enabled(|| Ok(supported)).unwrap());
        }
    }

    #[test]
    fn distinguishes_exclusion_from_denial_and_never_retries_a_pin() {
        unsafe { super::super::fido_init(0) };
        let excluded = registration_failure(0x19, false);
        assert_eq!(
            serde_json::to_value(excluded).unwrap(),
            json!({"type":"excluded"})
        );
        assert_eq!(registration_failure(0x27, false), UsbResult::Denied);
        assert_eq!(registration_failure(0x36, false), UsbResult::PinRequired);
        assert_eq!(registration_failure(0x36, true), UsbResult::Denied);
        assert_eq!(registration_failure(0x31, true), UsbResult::Denied);
    }
}
