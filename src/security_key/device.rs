#[path = "registration.rs"]
mod registration;

use super::UsbResult;
use anyhow::{Context, Result, bail, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use std::ffi::{CStr, CString, c_char, c_int, c_uchar};
use std::ptr::{self, NonNull};
use std::sync::Arc;

const AUTHENTICATOR_DATA_MIN_LEN: usize = 37;
const USER_PRESENT: u8 = 0x01;
const USER_VERIFIED: u8 = 0x04;
const FIDO_OPT_FALSE: c_int = 1;
const FIDO_OPT_TRUE: c_int = 2;
const FIDO_ERR_OPERATION_DENIED: c_int = 0x27;
const FIDO_ERR_NO_CREDENTIALS: c_int = 0x2e;
const FIDO_ERR_PIN_REQUIRED: c_int = 0x36;
const FIDO_ERR_NOT_ALLOWED: c_int = 0x30;

#[link(name = "fido2")]
unsafe extern "C" {
    fn fido_init(flags: c_int);
    fn fido_dev_info_new(n: usize) -> *mut FidoDevInfo;
    fn fido_dev_info_free(ptr: *mut *mut FidoDevInfo, n: usize);
    fn fido_dev_info_manifest(devlist: *mut FidoDevInfo, n: usize, found: *mut usize) -> c_int;
    fn fido_dev_info_ptr(devlist: *const FidoDevInfo, idx: usize) -> *const FidoDevInfo;
    fn fido_dev_info_path(info: *const FidoDevInfo) -> *const c_char;

    fn fido_dev_new() -> *mut FidoDev;
    fn fido_dev_free(dev: *mut *mut FidoDev);
    fn fido_dev_open(dev: *mut FidoDev, path: *const c_char) -> c_int;
    fn fido_dev_close(dev: *mut FidoDev) -> c_int;
    fn fido_dev_cancel(dev: *mut FidoDev) -> c_int;
    fn fido_dev_has_pin(dev: *const FidoDev) -> bool;
    fn fido_dev_has_uv(dev: *const FidoDev) -> bool;
    fn fido_dev_get_assert(
        dev: *mut FidoDev,
        assertion: *mut FidoAssertion,
        pin: *const c_char,
    ) -> c_int;

    fn fido_assert_new() -> *mut FidoAssertion;
    fn fido_assert_free(assertion: *mut *mut FidoAssertion);
    fn fido_assert_set_rp(assertion: *mut FidoAssertion, rp_id: *const c_char) -> c_int;
    fn fido_assert_set_clientdata_hash(
        assertion: *mut FidoAssertion,
        hash: *const c_uchar,
        hash_len: usize,
    ) -> c_int;
    fn fido_assert_allow_cred(
        assertion: *mut FidoAssertion,
        id: *const c_uchar,
        id_len: usize,
    ) -> c_int;
    fn fido_assert_set_up(assertion: *mut FidoAssertion, up: c_int) -> c_int;
    fn fido_assert_set_uv(assertion: *mut FidoAssertion, uv: c_int) -> c_int;
    fn fido_assert_count(assertion: *const FidoAssertion) -> usize;
    fn fido_assert_authdata_raw_ptr(assertion: *const FidoAssertion, idx: usize) -> *const c_uchar;
    fn fido_assert_authdata_raw_len(assertion: *const FidoAssertion, idx: usize) -> usize;
    fn fido_assert_id_ptr(assertion: *const FidoAssertion, idx: usize) -> *const c_uchar;
    fn fido_assert_id_len(assertion: *const FidoAssertion, idx: usize) -> usize;
    fn fido_assert_sig_ptr(assertion: *const FidoAssertion, idx: usize) -> *const c_uchar;
    fn fido_assert_sig_len(assertion: *const FidoAssertion, idx: usize) -> usize;
    fn fido_assert_user_id_ptr(assertion: *const FidoAssertion, idx: usize) -> *const c_uchar;
    fn fido_assert_user_id_len(assertion: *const FidoAssertion, idx: usize) -> usize;
    fn fido_strerr(code: c_int) -> *const c_char;
}

#[repr(C)]
struct FidoDevInfo {
    _opaque: [u8; 0],
}

#[repr(C)]
struct FidoDev {
    _opaque: [u8; 0],
}

#[repr(C)]
struct FidoAssertion {
    _opaque: [u8; 0],
}

#[derive(Clone)]
pub(super) enum Operation {
    Get(super::UsbRequest),
    Create(registration::Registration),
}

impl Operation {
    pub(super) fn create(input: registration::CreateRequest) -> Result<Self> {
        Ok(Self::Create(registration::Registration::prepare(input)?))
    }

    pub(super) fn origin(&self) -> &str {
        match self {
            Self::Get(request) => &request.origin,
            Self::Create(registration) => &registration.origin,
        }
    }

    pub(super) fn execute(
        &self,
        path: &str,
        pin: Option<&CStr>,
        on_open: impl FnOnce(CancelHandle) -> bool,
    ) -> Result<UsbResult> {
        let key = open(path)?;
        if !on_open(CancelHandle(Arc::clone(&key))) {
            return Ok(UsbResult::Denied);
        }
        match self {
            Self::Get(request) => assert(&key, request, pin),
            Self::Create(registration) => registration.make_credential(&key, pin),
        }
    }
}

struct DevInfoList(NonNull<FidoDevInfo>, usize);

impl Drop for DevInfoList {
    fn drop(&mut self) {
        let mut ptr = self.0.as_ptr();
        unsafe { fido_dev_info_free(&mut ptr, self.1) };
    }
}

struct Device {
    ptr: NonNull<FidoDev>,
    opened: bool,
}

pub(super) struct CancelHandle(Arc<Device>);

// SAFETY: the device is private to one operation. Only a single-use cancel
// handle crosses to the prompt thread. It can cancel the pending libfido2
// request but cannot start one. The last owner closes and frees the handle.
unsafe impl Send for Device {}
unsafe impl Sync for Device {}

impl CancelHandle {
    pub(super) fn cancel(self) {
        let status = unsafe { fido_dev_cancel(self.0.ptr.as_ptr()) };
        if status != 0 {
            eprintln!("cancel security-key request: {}", error_text(status));
        }
    }
}

impl Device {
    fn needs_pin_for_uv(&self) -> bool {
        // SAFETY: the open device owns this handle for both capability queries.
        unsafe { fido_dev_has_pin(self.ptr.as_ptr()) && !fido_dev_has_uv(self.ptr.as_ptr()) }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            if self.opened {
                fido_dev_close(self.ptr.as_ptr());
            }
            let mut ptr = self.ptr.as_ptr();
            fido_dev_free(&mut ptr);
        }
    }
}

struct Assertion(NonNull<FidoAssertion>);

struct PreparedRequest {
    rp_id: CString,
    app_id: Option<CString>,
    client_data_hash: Vec<u8>,
    credentials: Vec<Vec<u8>>,
    uv: c_int,
}

impl Drop for Assertion {
    fn drop(&mut self) {
        let mut ptr = self.0.as_ptr();
        unsafe { fido_assert_free(&mut ptr) };
    }
}

/// Return paths listed by libfido2's platform discovery.
pub fn devices() -> Result<Vec<String>> {
    unsafe { fido_init(0) };
    let capacity = 64;
    let list = NonNull::new(unsafe { fido_dev_info_new(capacity) })
        .context("allocate libfido2 device list")?;
    let list = DevInfoList(list, capacity);
    let mut found = 0;
    let status = unsafe { fido_dev_info_manifest(list.0.as_ptr(), capacity, &mut found) };
    ensure!(
        status == 0,
        "libfido2 device discovery failed: {}",
        error_text(status)
    );
    ensure!(found <= capacity, "libfido2 returned too many device paths");

    (0..found)
        .map(|idx| {
            let info = unsafe { fido_dev_info_ptr(list.0.as_ptr(), idx) };
            ensure!(!info.is_null(), "libfido2 returned a null device entry");
            let path = unsafe { fido_dev_info_path(info) };
            ensure!(!path.is_null(), "libfido2 returned a null device path");
            let path = unsafe { CStr::from_ptr(path) }
                .to_str()
                .context("libfido2 device path is not UTF-8")?;
            Ok(path.to_owned())
        })
        .collect()
}

/// Request one assertion from a selected libfido2 device. A key registered
/// through the older U2F API knows the site by its AppID, not by its RP ID.
fn assert(device: &Device, req: &super::UsbRequest, pin: Option<&CStr>) -> Result<UsbResult> {
    let request = prepare_request(req)?;
    // A protected passkey can be invisible without verification, not just PIN_REQUIRED.
    if request.uv == FIDO_OPT_TRUE && pin.is_none() && device.needs_pin_for_uv() {
        return Ok(UsbResult::PinRequired);
    }
    let reply = get_assertion(device, &request, &request.rp_id, pin)?;
    let (UsbResult::NoCredential, Some(app_id)) = (&reply, &request.app_id) else {
        return Ok(reply);
    };
    let mut reply = get_assertion(device, &request, app_id, pin)?;
    if let UsbResult::Assertion { app_id: used, .. } = &mut reply {
        *used = true;
    }
    Ok(reply)
}

fn get_assertion(
    device: &Device,
    request: &PreparedRequest,
    rp_id: &CStr,
    pin: Option<&CStr>,
) -> Result<UsbResult> {
    let assertion = Assertion(
        NonNull::new(unsafe { fido_assert_new() }).context("allocate libfido2 assertion")?,
    );
    configure_assertion(assertion.0.as_ptr(), request, rp_id, pin.is_some())?;

    let pin_ptr = pin.map_or(ptr::null(), CStr::as_ptr);
    let status = unsafe { fido_dev_get_assert(device.ptr.as_ptr(), assertion.0.as_ptr(), pin_ptr) };
    if status == FIDO_ERR_PIN_REQUIRED && pin.is_none() {
        return Ok(UsbResult::PinRequired);
    }
    if status == FIDO_ERR_NO_CREDENTIALS {
        return Ok(UsbResult::NoCredential);
    }
    if is_denied(status) {
        return Ok(UsbResult::Denied);
    }
    ensure!(status == 0, "CTAP assertion failed: {}", error_text(status));

    assertion_result(
        assertion.0.as_ptr(),
        &request.credentials,
        request.uv == FIDO_OPT_TRUE || pin.is_some(),
    )
}

fn app_id(value: Option<&str>) -> Result<Option<CString>> {
    value
        .map(CString::new)
        .transpose()
        .context("AppID contains a NUL byte")
}

fn prepare_request(req: &super::UsbRequest) -> Result<PreparedRequest> {
    let rp_id = CString::new(req.rp_id.as_str()).context("RP ID contains a NUL byte")?;
    let client_data_hash = decode_hash(&req.client_data_hash)?;
    let credentials = req
        .allow_credentials
        .iter()
        .map(|id| decode_field("credential ID", id))
        .collect::<Result<Vec<_>>>()?;
    Ok(PreparedRequest {
        rp_id,
        app_id: app_id(req.app_id.as_deref())?,
        client_data_hash,
        credentials,
        uv: uv_option(&req.user_verification)?,
    })
}

fn decode_hash(encoded: &str) -> Result<Vec<u8>> {
    let hash = decode_field("client data hash", encoded)?;
    ensure!(hash.len() == 32, "client data hash must be 32 bytes");
    Ok(hash)
}

fn open(path: &str) -> Result<Arc<Device>> {
    let path = CString::new(path).context("device path contains a NUL byte")?;
    unsafe { fido_init(0) };
    let mut device = Device {
        ptr: NonNull::new(unsafe { fido_dev_new() }).context("allocate libfido2 device")?,
        opened: false,
    };
    let status = unsafe { fido_dev_open(device.ptr.as_ptr(), path.as_ptr()) };
    ensure!(status == 0, "open security key: {}", error_text(status));
    device.opened = true;
    Ok(Arc::new(device))
}

fn configure_assertion(
    assertion: *mut FidoAssertion,
    request: &PreparedRequest,
    rp_id: &CStr,
    with_pin: bool,
) -> Result<()> {
    set_result(
        unsafe { fido_assert_set_rp(assertion, rp_id.as_ptr()) },
        "set RP ID",
    )?;
    set_result(
        unsafe {
            fido_assert_set_clientdata_hash(
                assertion,
                request.client_data_hash.as_ptr(),
                request.client_data_hash.len(),
            )
        },
        "set client data hash",
    )?;
    set_result(
        unsafe { fido_assert_set_up(assertion, FIDO_OPT_TRUE) },
        "require user presence",
    )?;
    // A PIN supplies verification instead of the built-in UV option. The signed
    // UV flag is still mandatory for a required request.
    if !with_pin {
        set_result(
            unsafe { fido_assert_set_uv(assertion, request.uv) },
            "set user verification",
        )?;
    }
    add_allowed_credentials(assertion, &request.credentials)
}

fn add_allowed_credentials(assertion: *mut FidoAssertion, credentials: &[Vec<u8>]) -> Result<()> {
    for credential in credentials {
        set_result(
            unsafe { fido_assert_allow_cred(assertion, credential.as_ptr(), credential.len()) },
            "add allowed credential",
        )?;
    }
    Ok(())
}

fn assertion_result(
    assertion: *const FidoAssertion,
    allowed_credentials: &[Vec<u8>],
    require_uv: bool,
) -> Result<UsbResult> {
    let count = unsafe { fido_assert_count(assertion) };
    if count == 0 {
        return Ok(UsbResult::NoCredential);
    }
    validate_assertion_count(count)?;

    let auth_data = read_authenticator_data(assertion, require_uv)?;
    let credential_id = read_credential_id(assertion, allowed_credentials)?;
    let signature = read_signature(assertion)?;
    let user_handle = read_user_handle(assertion)?;

    Ok(UsbResult::Assertion {
        credential_id: URL_SAFE_NO_PAD.encode(credential_id),
        authenticator_data: URL_SAFE_NO_PAD.encode(auth_data),
        signature: URL_SAFE_NO_PAD.encode(signature),
        user_handle: user_handle.map(|value| URL_SAFE_NO_PAD.encode(value)),
        app_id: false,
    })
}

fn read_signature(assertion: *const FidoAssertion) -> Result<Vec<u8>> {
    let signature = ffi_bytes(
        unsafe { fido_assert_sig_ptr(assertion, 0) },
        unsafe { fido_assert_sig_len(assertion, 0) },
        "assertion signature",
    )?;
    ensure!(
        !signature.is_empty(),
        "authenticator returned an empty assertion signature"
    );
    Ok(signature)
}

fn read_user_handle(assertion: *const FidoAssertion) -> Result<Option<Vec<u8>>> {
    optional_ffi_bytes(
        unsafe { fido_assert_user_id_ptr(assertion, 0) },
        unsafe { fido_assert_user_id_len(assertion, 0) },
        "user handle",
    )
}

fn read_authenticator_data(assertion: *const FidoAssertion, require_uv: bool) -> Result<Vec<u8>> {
    let auth_data = ffi_bytes(
        unsafe { fido_assert_authdata_raw_ptr(assertion, 0) },
        unsafe { fido_assert_authdata_raw_len(assertion, 0) },
        "raw authenticator data",
    )?;
    validate_authenticator_data(&auth_data, require_uv)?;
    Ok(auth_data)
}

fn read_credential_id(
    assertion: *const FidoAssertion,
    allowed_credentials: &[Vec<u8>],
) -> Result<Vec<u8>> {
    let credential_id = ffi_bytes(
        unsafe { fido_assert_id_ptr(assertion, 0) },
        unsafe { fido_assert_id_len(assertion, 0) },
        "credential ID",
    )?;
    ensure_allowed_credential(&credential_id, allowed_credentials)?;
    Ok(credential_id)
}

/// An empty allow list lets the authenticator choose a discoverable credential.
fn ensure_allowed_credential(credential_id: &[u8], allowed: &[Vec<u8>]) -> Result<()> {
    ensure!(
        allowed.is_empty() || allowed.iter().any(|id| id == credential_id),
        "authenticator returned a credential outside the allow list"
    );
    Ok(())
}

fn optional_ffi_bytes(ptr: *const c_uchar, len: usize, name: &str) -> Result<Option<Vec<u8>>> {
    if len == 0 {
        return Ok(None);
    }
    ffi_bytes(ptr, len, name).map(Some)
}

fn ffi_bytes(ptr: *const c_uchar, len: usize, name: &str) -> Result<Vec<u8>> {
    ensure!(!ptr.is_null(), "libfido2 returned a null {name}");
    ensure!(len > 0, "libfido2 returned empty {name}");
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec())
}

fn decode_field(name: &str, value: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(value)
        .with_context(|| format!("decode URL-safe {name}"))
}

fn uv_option(value: &str) -> Result<c_int> {
    match value {
        "required" => Ok(FIDO_OPT_TRUE),
        "preferred" => Ok(0),
        "discouraged" => Ok(FIDO_OPT_FALSE),
        _ => bail!("unsupported user verification requirement: {value}"),
    }
}

fn is_denied(status: c_int) -> bool {
    matches!(status, FIDO_ERR_OPERATION_DENIED | FIDO_ERR_NOT_ALLOWED)
}

fn set_result(status: c_int, action: &str) -> Result<()> {
    ensure!(
        status == 0,
        "libfido2 could not {action}: {}",
        error_text(status)
    );
    Ok(())
}

fn error_text(status: c_int) -> String {
    let message = unsafe { fido_strerr(status) };
    if message.is_null() {
        return format!("libfido2 error {status}");
    }
    unsafe { CStr::from_ptr(message) }
        .to_string_lossy()
        .into_owned()
}

fn validate_assertion_count(count: usize) -> Result<()> {
    ensure!(
        count == 1,
        "authenticator returned multiple assertions; refusing to choose"
    );
    Ok(())
}

fn validate_authenticator_data(auth_data: &[u8], require_uv: bool) -> Result<()> {
    ensure!(
        auth_data.len() >= AUTHENTICATOR_DATA_MIN_LEN,
        "authenticator data is shorter than the WebAuthn minimum"
    );
    let flags = auth_data[32];
    ensure!(
        flags & USER_PRESENT != 0,
        "authenticator data lacks user presence"
    );
    if require_uv {
        ensure!(
            flags & USER_VERIFIED != 0,
            "authenticator data lacks required user verification"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_unpadded_url_safe_values() {
        assert_eq!(decode_field("credential ID", "_w").unwrap(), [255]);
    }

    #[test]
    fn rejects_padded_or_standard_base64_fields() {
        assert!(decode_field("credential ID", "/w==").is_err());
        assert!(decode_field("credential ID", "_w==").is_err());
    }

    #[test]
    fn maps_uv_modes_to_libfido2_options() {
        assert_eq!(uv_option("required").unwrap(), FIDO_OPT_TRUE);
        assert_eq!(uv_option("preferred").unwrap(), 0);
        assert_eq!(uv_option("discouraged").unwrap(), FIDO_OPT_FALSE);
        assert!(uv_option("unknown").is_err());
    }

    #[test]
    fn identifies_only_explicit_user_denial_statuses() {
        assert!(is_denied(FIDO_ERR_OPERATION_DENIED));
        assert!(!is_denied(FIDO_ERR_NO_CREDENTIALS));
        assert!(!is_denied(FIDO_ERR_PIN_REQUIRED));
        assert!(!is_denied(0));
    }

    #[test]
    fn permits_only_single_assertion_and_presence_flags() {
        let mut data = vec![0u8; AUTHENTICATOR_DATA_MIN_LEN];
        data[32] = USER_PRESENT;
        assert!(validate_authenticator_data(&data, false).is_ok());
        assert!(validate_authenticator_data(&data, true).is_err());
        data[32] |= USER_VERIFIED;
        assert!(validate_authenticator_data(&data, true).is_ok());
        data[32] &= !USER_PRESENT;
        assert!(validate_authenticator_data(&data, false).is_err());
        assert!(validate_assertion_count(2).is_err());
        assert!(validate_assertion_count(1).is_ok());
        let mut short = vec![0u8; AUTHENTICATOR_DATA_MIN_LEN - 1];
        short[32] = USER_PRESENT;
        assert!(validate_authenticator_data(&short, false).is_err());
        assert!(is_denied(FIDO_ERR_NOT_ALLOWED));
    }

    #[test]
    fn returned_credentials_must_come_from_a_non_empty_allow_list() {
        let allowed = [vec![1, 2], vec![3]];
        assert!(ensure_allowed_credential(&[3], &allowed).is_ok());
        assert!(ensure_allowed_credential(&[1], &allowed).is_err());
        assert!(ensure_allowed_credential(&[9], &[]).is_ok());
    }

    #[test]
    fn ffi_bytes_reject_null_or_empty_data_and_optional_empty_is_absent() {
        let bytes = [7u8, 8];
        assert_eq!(ffi_bytes(bytes.as_ptr(), 2, "x").unwrap(), [7, 8]);
        assert!(ffi_bytes(ptr::null(), 2, "x").is_err());
        assert!(ffi_bytes(bytes.as_ptr(), 0, "x").is_err());
        assert_eq!(optional_ffi_bytes(ptr::null(), 0, "x").unwrap(), None);
        assert!(optional_ffi_bytes(ptr::null(), 1, "x").is_err());
    }

    fn request(hash: &str, credentials: &[&str]) -> super::super::UsbRequest {
        super::super::UsbRequest {
            origin: "https://example.test".into(),
            rp_id: "example.test".into(),
            client_data_hash: hash.into(),
            allow_credentials: credentials.iter().map(|id| (*id).into()).collect(),
            user_verification: "required".into(),
            app_id: None,
        }
    }

    #[test]
    fn prepared_requests_need_a_32_byte_hash_and_decodable_nul_free_fields() {
        let hash = URL_SAFE_NO_PAD.encode([5u8; 32]);
        let prepared = prepare_request(&request(&hash, &["_w"])).unwrap();
        assert_eq!(prepared.client_data_hash, [5u8; 32]);
        assert_eq!(prepared.credentials, [vec![255]]);
        assert_eq!(prepared.uv, FIDO_OPT_TRUE);

        let short = URL_SAFE_NO_PAD.encode([5u8; 31]);
        assert!(prepare_request(&request(&short, &[])).is_err());
        assert!(prepare_request(&request(&hash, &["/w=="])).is_err());
        let mut nul_rp = request(&hash, &[]);
        nul_rp.rp_id = "example\0.test".into();
        assert!(prepare_request(&nul_rp).is_err());
        let mut unknown_uv = request(&hash, &[]);
        unknown_uv.user_verification = "always".into();
        assert!(prepare_request(&unknown_uv).is_err());
    }
}
