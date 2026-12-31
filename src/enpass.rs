//! Enpass's one-request-per-connection browser sign-in protocol.
use std::ffi::OsString;
use std::fmt;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use gio::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

const MAX_FRAME_SIZE: usize = 1024 * 1024;
const MAX_PAGE_MESSAGE_SIZE: usize = 64 * 1024;
const MIN_CHALLENGE_BYTES: usize = 16;
const MAX_CHALLENGE_BYTES: usize = 4096;
const MAX_BUFFER_BYTES: usize = 1024;
const MAX_ALLOW_CREDENTIALS: usize = 64;
const MAX_RP_ID_LENGTH: usize = 253;
/// enpass-gui listens on `$XDG_STATE_HOME/enpass-gui/socket`.
const SOCKET_PATH: &str = "enpass-gui/socket";

pub fn page_message_within_bounds(json: &str) -> bool {
    json.len() <= MAX_PAGE_MESSAGE_SIZE
}

/// Use only the WebView's committed URI, not an origin supplied by the page.
pub fn origin_of(uri: &str) -> Option<String> {
    let url = Url::parse(uri).ok()?;
    let host = url.host_str()?;
    match (url.scheme(), host) {
        ("https", _) | ("http", "localhost") => Some(url.origin().ascii_serialization()),
        _ => None,
    }
}

#[derive(Serialize)]
struct ClientData<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    challenge: &'a str,
    origin: &'a str,
    #[serde(rename = "crossOrigin")]
    cross_origin: bool,
}

fn client_data_json(kind: &'static str, challenge_b64url: &str, origin: &str) -> String {
    serde_json::to_string(&ClientData {
        kind,
        challenge: challenge_b64url,
        origin,
        cross_origin: false,
    })
    .expect("serializing fixed fields and strings cannot fail")
}

pub fn client_data_hash(client_data_json: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(client_data_json.as_bytes()))
}

fn valid_dns_label(label: &str) -> bool {
    let valid_chars = label
        .bytes()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
    !label.is_empty() && !label.starts_with('-') && !label.ends_with('-') && valid_chars
}

/// Validate RP scope in the browser before either authenticator sees the request.
pub fn valid_rp_id(rp_id: &str, origin_host: &str) -> bool {
    if !rp_id
        .split('.')
        .all(|label| label.len() <= 63 && valid_dns_label(label))
    {
        return false;
    }
    if rp_id == "localhost" {
        return origin_host == "localhost";
    }
    if soup::tld_domain_is_public_suffix(rp_id) || rp_id.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    rp_id == origin_host
        || origin_host
            .strip_suffix(rp_id)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn same_site(host: &str, other: &str) -> bool {
    host.match_indices('.')
        .map(|(dot, _)| &host[dot + 1..])
        .chain([host])
        .any(|site| valid_rp_id(site, host) && valid_rp_id(site, other))
}

/// The AppID of an older U2F registration, if the calling site may use it.
/// An empty AppID means the caller's origin.
fn usable_app_id(app_id: String, origin: &Url) -> Option<String> {
    if app_id.is_empty() {
        return Some(origin.origin().ascii_serialization());
    }
    origin_of(&app_id)?;
    let url = Url::parse(&app_id).ok()?;
    same_site(url.host_str()?, origin.host_str()?).then_some(app_id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserVerification {
    Required,
    #[default]
    Preferred,
    Discouraged,
}

/// Fields from the isolated relay. The document origin is checked
/// against the committed URI before constructing the socket request.
#[derive(Debug, Deserialize)]
pub struct PageRequest {
    pub document_origin: String,
    pub challenge: String,
    #[serde(default)]
    pub rp_id: Option<String>,
    #[serde(flatten)]
    pub ceremony: Ceremony,
    #[serde(default)]
    pub user_verification: UserVerification,
    /// The `appid` extension at sign-in, `appidExclude` at registration.
    #[serde(default)]
    pub app_id: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Ceremony {
    Get {
        #[serde(default)]
        allow_credentials: Vec<String>,
    },
    Create(Registration),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    pub rp_name: String,
    pub user_id: String,
    pub user_name: String,
    pub user_display_name: String,
    pub exclude_credentials: Vec<String>,
    pub resident_key: ResidentKey,
    pub attachment: Option<Attachment>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResidentKey {
    Required,
    Preferred,
    Discouraged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Attachment {
    Platform,
    CrossPlatform,
}

impl Attachment {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Platform => "Enpass",
            Self::CrossPlatform => "USB security key",
        }
    }
}

impl Ceremony {
    fn validate(&self, rp_id: &str, challenge: &str) -> Result<&'static str> {
        let (kind, ids) = match self {
            Self::Get { allow_credentials } => ("webauthn.get", allow_credentials),
            Self::Create(registration) => {
                let id = URL_SAFE_NO_PAD
                    .decode(&registration.user_id)
                    .context("invalid user ID")?;
                ensure!((1..=64).contains(&id.len()), "invalid user ID length");
                for name in [
                    &registration.rp_name,
                    &registration.user_name,
                    &registration.user_display_name,
                ] {
                    ensure!(name.chars().count() <= 256, "passkey name too long");
                }
                ("webauthn.create", &registration.exclude_credentials)
            }
        };
        validate_page_bounds(rp_id, challenge, ids)?;
        ensure!(is_base64url(challenge), "invalid passkey challenge");
        ensure!(
            ids.iter().all(|id| is_base64url(id)),
            "invalid passkey credential ID"
        );
        Ok(kind)
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub request_id: String,
    pub origin: String,
    pub rp_id: String,
    pub client_data_hash: String,
    #[serde(flatten)]
    pub ceremony: Ceremony,
    pub user_verification: UserVerification,
    /// Only for a USB key; not part of the Enpass protocol.
    #[serde(skip)]
    pub app_id: Option<String>,
}

impl Request {
    /// Build the wire request and return the exact clientDataJSON that was
    /// hashed, so the caller can include those bytes in the assertion reply.
    pub fn from_page(
        request_id: String,
        committed_uri: &str,
        page: PageRequest,
    ) -> Result<(Self, String)> {
        let origin = origin_of(committed_uri).context("unsupported passkey origin")?;
        ensure!(page.document_origin == origin, "document origin mismatch");
        let url = Url::parse(&origin)?;
        let host = url.host_str().context("passkey origin has no host")?;
        let rp_id = page.rp_id.unwrap_or_else(|| host.to_owned());
        let kind = page.ceremony.validate(&rp_id, &page.challenge)?;
        ensure!(valid_rp_id(&rp_id, host), "invalid passkey RP ID");
        let client_data = client_data_json(kind, &page.challenge, &origin);
        let request = Self {
            request_id,
            origin,
            rp_id,
            client_data_hash: client_data_hash(&client_data),
            ceremony: page.ceremony,
            user_verification: page.user_verification,
            app_id: page.app_id.and_then(|app_id| usable_app_id(app_id, &url)),
        };
        Ok((request, client_data))
    }
}

fn encoded_length(bytes: usize) -> usize {
    (bytes * 4).div_ceil(3)
}

fn validate_page_bounds(rp_id: &str, challenge: &str, credentials: &[String]) -> Result<()> {
    ensure!(rp_id.len() <= MAX_RP_ID_LENGTH, "RP ID too long");
    let challenge_range = encoded_length(MIN_CHALLENGE_BYTES)..=encoded_length(MAX_CHALLENGE_BYTES);
    ensure!(
        challenge_range.contains(&challenge.len()),
        "challenge size out of bounds"
    );
    ensure!(
        credentials.len() <= MAX_ALLOW_CREDENTIALS,
        "too many credential IDs"
    );
    let max_encoded = encoded_length(MAX_BUFFER_BYTES);
    ensure!(
        credentials.iter().all(|id| id.len() <= max_encoded),
        "credential ID too long"
    );
    Ok(())
}

fn is_base64url(text: &str) -> bool {
    !text.is_empty() && URL_SAFE_NO_PAD.decode(text).is_ok()
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    Assertion {
        credential_id: String,
        authenticator_data: String,
        signature: String,
        user_handle: Option<String>,
        /// The key signed for the AppID instead of the RP ID.
        #[serde(default)]
        app_id: bool,
    },
    Attestation {
        credential_id: String,
        authenticator_data: String,
        attestation_object: String,
        public_key: String,
        #[serde(default)]
        resident_key: Option<bool>,
    },
    Excluded,
    NoCredential,
    Denied,
    Error {
        message: String,
    },
}

impl Reply {
    pub fn outcome(&self) -> &'static str {
        match self {
            Self::Assertion { app_id: true, .. } => "signed in with the AppID",
            Self::Assertion { .. } => "signed in",
            Self::Attestation { .. } => "registered",
            Self::Excluded => "already registered",
            Self::NoCredential => "no credential",
            Self::Denied => "denied or cancelled",
            Self::Error { .. } => "provider error",
        }
    }
}

#[derive(Clone, Deserialize)]
pub struct LoginAccount {
    pub id: String,
    pub title: String,
    pub username: String,
    /// Only `picker_logins` accounts carry this, and only from newer Enpass releases.
    #[serde(default = "listed_with_password")]
    pub has_password: bool,
    #[serde(default)]
    pub has_code: bool,
}

fn listed_with_password() -> bool {
    true
}

impl fmt::Debug for LoginAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LoginAccount(<redacted>)")
    }
}

impl LoginAccount {
    pub fn username_argument(&self) -> SecretString {
        username_argument(&self.username)
    }
}

/// A login without a password, for the fill script.
pub fn username_argument(username: &str) -> SecretString {
    let login = serde_json::to_string(&(username, Option::<&str>::None))
        .expect("serializing a username cannot fail");
    SecretString(login)
}

pub enum LoginList {
    Accounts(Vec<LoginAccount>),
    Locked,
    CannotConnect,
    LoadFailed,
}

impl fmt::Debug for LoginList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Accounts(accounts) => f.debug_tuple("Accounts").field(&accounts.len()).finish(),
            Self::Locked => f.write_str("Locked"),
            Self::CannotConnect => f.write_str("CannotConnect"),
            Self::LoadFailed => f.write_str("LoadFailed"),
        }
    }
}

/// One comparison code for this browser process, never obtained from a page.
pub fn picker_code() -> &'static str {
    static CODE: OnceLock<String> = OnceLock::new();
    CODE.get_or_init(|| {
        let mut bytes = [0; 4];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut bytes))
            .expect("read random Enpass pairing code");
        format!("{:08x}", u32::from_be_bytes(bytes))
    })
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum LoginRequest<'a> {
    Logins {
        origin: &'a str,
    },
    PickerAddress {
        origin: &'a str,
        document: &'a str,
        code: &'a str,
    },
    PickerLogins {
        origin: &'a str,
        document: &'a str,
        code: &'a str,
    },
    PickerFill(PickerFillRequest<'a>),
    PickerCode(PickerFillRequest<'a>),
    AutoFill {
        origin: &'a str,
        document: &'a str,
    },
    VerifyCli {
        caller: CliIdentity,
    },
    AgentFillV2(AgentFillRequest<'a>),
    AgentCode(AgentFillRequest<'a>),
}

#[derive(Serialize)]
struct PickerFillRequest<'a> {
    origin: &'a str,
    document: &'a str,
    ticket: &'a str,
    id: &'a str,
}

impl<'a> PickerFillRequest<'a> {
    fn into_request(self, second_step: bool) -> LoginRequest<'a> {
        if second_step {
            LoginRequest::PickerCode(self)
        } else {
            LoginRequest::PickerFill(self)
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAccount {
    pub origin: String,
    pub username: String,
    #[serde(
        default,
        deserialize_with = "read_item",
        skip_serializing_if = "Option::is_none"
    )]
    pub item: Option<String>,
}

fn read_item<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    let item = String::deserialize(input)?;
    if item.contains('\0') || !glib::uuid_string_is_valid(&item) {
        return Err(serde::de::Error::custom("invalid Enpass item UUID"));
    }
    Ok(Some(item))
}

#[derive(Serialize)]
struct AgentFillRequest<'a> {
    caller: CliIdentity,
    #[serde(flatten)]
    account: &'a AgentAccount,
    document: &'a str,
    tab: u64,
    request_id: &'a str,
}

impl<'a> AgentFillRequest<'a> {
    fn into_request(self, second_step: bool) -> LoginRequest<'a> {
        if second_step {
            LoginRequest::AgentCode(self)
        } else {
            LoginRequest::AgentFillV2(self)
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum LoginsReply {
    Logins { accounts: Vec<LoginAccount> },
    Locked,
    Error,
}

// Deliberately not Debug; the engine must keep the ticket out of UI events.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PickerLoginsReply {
    PickerLogins {
        accounts: Vec<LoginAccount>,
        ticket: SecretString,
    },
    Locked,
    Error,
}

// Deliberately not Debug; only the WebKit engine sees this reply.
#[derive(Deserialize)]
pub struct LoginPassword {
    username: String,
    password: SecretString,
}

impl LoginPassword {
    pub fn matches_username(&self, username: &str) -> bool {
        self.username == username
    }

    pub fn into_json_argument(self) -> SecretString {
        // GVariant strings cannot contain NUL. JSON escapes it without losing it.
        let login = serde_json::to_string(&(&self.username, self.password.as_str()))
            .expect("serializing strings cannot fail");
        SecretString(login)
    }
}

#[derive(Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_code_argument(self) -> Option<SecretString> {
        let code = self.as_str();
        if code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let argument = serde_json::to_string(&(Option::<&str>::None, code))
            .expect("serializing a code cannot fail");
        Some(SecretString(argument))
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        // Zero bytes still form valid UTF-8, and the string will not be used again.
        wipe_bytes(unsafe { self.0.as_bytes_mut() });
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PasswordReply {
    Password(LoginPassword),
    Code { code: SecretString },
    Denied(Denial),
    Error,
}

/// Displays as the answer for `browser-cli`: `denied` or `denied: REASON`.
#[derive(Debug, Deserialize)]
pub struct Denial {
    reason: Option<String>,
    matches: Option<usize>,
}

impl std::fmt::Display for Denial {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.reason.as_deref(), self.matches) {
            (Some("multiple_matches"), Some(count)) => {
                write!(formatter, "denied: {count} items match")
            }
            (Some(reason), _) => write!(formatter, "denied: {reason}"),
            (None, _) => formatter.write_str("denied"),
        }
    }
}

impl std::error::Error for Denial {}

/// No Enpass listens. Displays as the answer for `browser-cli`.
#[derive(Debug)]
pub struct NoConnection;

impl std::fmt::Display for NoConnection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("unavailable: no_connection")
    }
}

impl std::error::Error for NoConnection {}

#[derive(Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct Address {
    street: String,
    city: String,
    postal_code: String,
    country: String,
    state: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AddressReply {
    Address(Address),
    Denied,
    NoCredential,
    Error,
}

pub async fn request_address(origin: &str, document: &str) -> Result<Option<AddressReply>> {
    request(&LoginRequest::PickerAddress {
        origin,
        document,
        code: picker_code(),
    })
    .await
}

pub async fn query_logins(origin: &str) -> LoginList {
    match request(&LoginRequest::Logins { origin }).await {
        Ok(Some(LoginsReply::Logins { accounts })) => LoginList::Accounts(accounts),
        Ok(Some(LoginsReply::Locked)) => LoginList::Locked,
        Ok(Some(LoginsReply::Error)) => LoginList::LoadFailed,
        Ok(None) => LoginList::CannotConnect,
        Err(error) => {
            log::warn!("Enpass account query: {error:#}");
            LoginList::LoadFailed
        }
    }
}

pub async fn query_picker_logins(
    origin: &str,
    document: &str,
) -> Result<Option<PickerLoginsReply>> {
    request(&LoginRequest::PickerLogins {
        origin,
        document,
        code: picker_code(),
    })
    .await
}

pub async fn request_picker_fill(
    origin: &str,
    document: &str,
    ticket: SecretString,
    id: &str,
    second_step: bool,
) -> Result<Option<PasswordReply>> {
    let fill = PickerFillRequest {
        origin,
        document,
        ticket: ticket.as_str(),
        id,
    };
    request(&fill.into_request(second_step)).await
}

pub async fn request_automatic_fill(origin: &str, document: &str) -> Result<Option<PasswordReply>> {
    request(&LoginRequest::AutoFill { origin, document }).await
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct CliIdentity {
    pub pid: i32,
    pub dev: u64,
    pub ino: u64,
}

/// The shared-tab listener is synchronous. Bound this check so a stalled
/// provider cannot block unrelated CLI requests indefinitely.
/// A refusal by Enpass itself is a [`Denial`] error, and a stopped Enpass a [`NoConnection`].
pub(crate) fn verify_cli(caller: CliIdentity) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Verification {
        Verified,
        Denied(Denial),
        Error,
    }

    let context = glib::MainContext::new();
    let reply = context
        .block_on(async {
            glib::future_with_timeout(
                std::time::Duration::from_secs(2),
                request::<Verification>(&LoginRequest::VerifyCli { caller }),
            )
            .await
        })
        .context("Enpass caller verification timed out")??;
    match reply {
        Some(Verification::Verified) => Ok(()),
        Some(Verification::Denied(denial)) => Err(denial.into()),
        None => Err(NoConnection.into()),
        Some(Verification::Error) => anyhow::bail!("Enpass did not verify CLI"),
    }
}

pub async fn request_agent_fill(
    account: &AgentAccount,
    document: &str,
    tab: u64,
    request_id: &str,
    caller: CliIdentity,
    second_step: bool,
) -> Result<Option<PasswordReply>> {
    let fill = AgentFillRequest {
        caller,
        account,
        document,
        tab,
        request_id,
    };
    request(&fill.into_request(second_step)).await
}

fn encode_frame(value: &impl Serialize) -> Result<Vec<u8>> {
    let body = serde_json::to_vec(value).context("encode Enpass JSON")?;
    ensure!(body.len() <= MAX_FRAME_SIZE, "Enpass frame exceeds 1 MiB");
    let mut frame = (body.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(&body);
    Ok(frame)
}

fn frame_length(header: [u8; 4]) -> Result<usize> {
    let length = u32::from_le_bytes(header) as usize;
    ensure!(length <= MAX_FRAME_SIZE, "Enpass frame exceeds 1 MiB");
    Ok(length)
}

async fn read_exact<B>(input: &gio::InputStream, buffer: B) -> Result<B>
where
    B: AsMut<[u8]> + Send + 'static,
{
    let mut buffer = buffer;
    let expected = buffer.as_mut().len();
    let (buffer, received, error) = input
        .read_all_future(buffer, glib::Priority::DEFAULT)
        .await
        .map_err(|(_, error)| error)?;
    if let Some(error) = error {
        return Err(error.into());
    }
    ensure!(received == expected, "incomplete Enpass reply frame");
    Ok(buffer)
}

struct ReplyBytes(Vec<u8>);

impl AsMut<[u8]> for ReplyBytes {
    fn as_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

impl Drop for ReplyBytes {
    fn drop(&mut self) {
        wipe_bytes(&mut self.0);
    }
}

fn wipe_bytes(bytes: &mut [u8]) {
    for byte in bytes {
        // A volatile write cannot be elided when the allocation is freed next.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

async fn read_reply<T: serde::de::DeserializeOwned>(input: &gio::InputStream) -> Result<T> {
    let header = read_exact(input, [0; 4])
        .await
        .context("read Enpass reply length")?;
    let length = frame_length(header)?;
    let body = read_exact(input, ReplyBytes(vec![0; length]))
        .await
        .context("read Enpass reply body")?;
    // A decoder error can include bytes from the reply, including a password.
    serde_json::from_slice(&body.0).map_err(|error| {
        anyhow::anyhow!(
            "invalid Enpass reply JSON at {}:{}",
            error.line(),
            error.column()
        )
    })
}

async fn write_frame(output: &gio::OutputStream, frame: Vec<u8>) -> Result<()> {
    let expected = frame.len();
    let (_, written, error) = output
        .write_all_future(frame, glib::Priority::DEFAULT)
        .await
        .map_err(|(_, error)| error)
        .context("write Enpass request frame")?;
    if let Some(error) = error {
        return Err(error).context("write Enpass request frame");
    }
    ensure!(written == expected, "incomplete Enpass request frame");
    Ok(())
}

/// Even if an asynchronous read still holds a reference to the stream when
/// the operation is cancelled, close the underlying socket to cancel the prompt.
struct CloseOnDrop(gio::SocketConnection);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Err(error) = self.0.socket().close() {
            log::warn!("close Enpass connection: {error}");
        }
    }
}

/// Lets Enpass place its dialog over the asking window. The page controls part of the title,
/// so neither side may use it for origin, pairing or approval decisions.
#[derive(Debug, Serialize)]
pub struct BrowserWindow {
    pub title: String,
    /// Whether the user used this window last among Browser's own windows.
    pub last_used: bool,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum EnpassPasskey<'a> {
    PickerGet {
        code: &'static str,
        request: PlacedRequest<'a>,
    },
    #[serde(untagged)]
    Create(&'a Request),
}

#[derive(Serialize)]
struct PlacedRequest<'a> {
    #[serde(flatten)]
    request: &'a Request,
    #[serde(skip_serializing_if = "Option::is_none")]
    browser_window: Option<&'a BrowserWindow>,
}

fn enpass_passkey<'a>(
    request: &'a Request,
    browser_window: Option<&'a BrowserWindow>,
) -> EnpassPasskey<'a> {
    match request.ceremony {
        Ceremony::Get { .. } => EnpassPasskey::PickerGet {
            code: picker_code(),
            request: PlacedRequest {
                request,
                browser_window,
            },
        },
        Ceremony::Create(_) => EnpassPasskey::Create(request),
    }
}

/// Run on the engine's GLib main context. Dropping this future cancels the
/// request (including an outstanding approval prompt).
pub async fn request_passkey(
    passkey: &Request,
    browser_window: Option<&BrowserWindow>,
) -> Result<Reply> {
    request(&enpass_passkey(passkey, browser_window))
        .await?
        .context("Enpass is not running")
}

async fn request<T: serde::de::DeserializeOwned>(value: &impl Serialize) -> Result<Option<T>> {
    let Some(path) = socket_path(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
    else {
        log::debug!("Enpass socket unavailable: neither XDG_STATE_HOME nor HOME is set");
        return Ok(None);
    };
    request_at(&path, value).await
}

/// `$XDG_STATE_HOME/enpass-gui/socket`, defaulting to `~/.local/state`.
fn socket_path(state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    crate::session::xdg_base(state_home, home, ".local/state").map(|state| state.join(SOCKET_PATH))
}

async fn request_at<T: serde::de::DeserializeOwned>(
    path: &Path,
    request: &impl Serialize,
) -> Result<Option<T>> {
    let frame = encode_frame(request)?;
    let Some(connection) = connect_provider(path).await else {
        return Ok(None);
    };
    write_frame(&connection.0.output_stream(), frame).await?;
    read_reply(&connection.0.input_stream()).await.map(Some)
}

/// Open and close the app listener without sending site or account data.
pub async fn platform_available() -> bool {
    let Some(path) = socket_path(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
    else {
        return false;
    };
    connect_provider(&path).await.is_some()
}

async fn connect_provider(path: &Path) -> Option<CloseOnDrop> {
    let client = gio::SocketClient::new();
    client.set_enable_proxy(false);
    let address = gio::UnixSocketAddress::new(path);
    match client.connect_future(&address).await {
        Ok(connection) => Some(CloseOnDrop(connection)),
        Err(error) => {
            log::debug!("Enpass socket {} unavailable: {error}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn wiping_zeroes_every_secret_byte() {
        let mut secret = *b"hunter2";
        wipe_bytes(&mut secret);
        assert_eq!(secret, [0; 7]);
    }

    #[test]
    fn serializes_supported_origins() {
        for (uri, expected) in [
            (
                "https://EXAMPLE.com:443/path?q=1#x",
                Some("https://example.com"),
            ),
            (
                "https://sub.example.com:8443/",
                Some("https://sub.example.com:8443"),
            ),
            (
                "https://bücher.example/",
                Some("https://xn--bcher-kva.example"),
            ),
            ("http://localhost:80/path", Some("http://localhost")),
            ("http://localhost:8080", Some("http://localhost:8080")),
            ("http://localhost.example.com", None),
            ("http://127.0.0.1", None),
            ("http://example.com", None),
            ("file:///tmp/index.html", None),
            ("about:blank", None),
            ("data:text/html,hello", None),
            ("blob:https://example.com/id", None),
            ("not a URI", None),
        ] {
            assert_eq!(origin_of(uri).as_deref(), expected, "{uri}");
        }
    }

    #[test]
    fn client_data_bytes_and_hash() {
        let json = client_data_json("webauthn.get", "AAECAw", "https://example.com");
        assert_eq!(
            json,
            r#"{"type":"webauthn.get","challenge":"AAECAw","origin":"https://example.com","crossOrigin":false}"#
        );
        assert_eq!(
            client_data_hash(&json),
            "rt8CneIEQoaOTCGmVJmEImbq0nQMvJmfAATw7QoRSCw"
        );
    }

    #[test]
    fn checks_rp_id_label_boundary_and_canonical_dns() {
        let host = "login.example.com";
        for rp in [host, "example.com"] {
            assert!(valid_rp_id(rp, host), "{rp}");
        }
        for rp in [
            "",
            "ample.com",
            "EXAMPLE.com",
            "example.com.",
            "other.example.com",
            "example..com",
            "-example.com",
            "example.com:443",
            "éxample.com",
        ] {
            assert!(!valid_rp_id(rp, host), "{rp}");
        }
        // WHATWG accepts these hosts, but their labels are not valid DNS names.
        for (rp, host) in [
            ("-example.com", "login.-example.com"),
            ("example-.com", "login.example-.com"),
        ] {
            assert!(!valid_rp_id(rp, host), "{rp}");
        }
        assert!(valid_rp_id("localhost", "localhost"));
        assert!(!valid_rp_id("localhost", "evil.localhost"));
        assert!(!valid_rp_id("com", "accounts.google.com"));
        assert!(!valid_rp_id("co.uk", "shop.example.co.uk"));
        assert!(!valid_rp_id("github.io", "tenant.github.io"));
        assert!(!valid_rp_id("127.0.0.1", "127.0.0.1"));
        assert!(valid_rp_id("google.com", "accounts.google.com"));
        // Digits and inner hyphens are valid DNS label characters.
        assert!(valid_rp_id("web-2.example.com", "login.web-2.example.com"));
        // Each check must reject on its own, even when the RP ID equals the host.
        for rp in ["example..com", "EXAMPLE.com"] {
            assert!(!valid_rp_id(rp, rp), "{rp}");
        }
        // DNS labels are at most 63 bytes.
        for (length, accepted) in [(63, true), (64, false)] {
            let rp = format!("{}.example.com", "a".repeat(length));
            assert_eq!(valid_rp_id(&rp, &format!("login.{rp}")), accepted);
        }
    }

    fn fixture_request() -> Request {
        let page = serde_json::from_str(
            r#"{"type":"get","document_origin":"https://example.com","challenge":"AAECAwQFBgcICQoLDA0ODw","rp_id":"example.com","allow_credentials":["AQID"]}"#,
        )
        .unwrap();
        Request::from_page("test-id".into(), "https://example.com/path", page)
            .unwrap()
            .0
    }

    #[test]
    fn validates_page_request_and_uses_browser_origin() {
        let page = serde_json::from_str(
            r#"{"type":"get","document_origin":"https://example.com","challenge":"AAECAwQFBgcICQoLDA0ODw","origin":"https://untrusted.example"}"#,
        ).unwrap();
        let (request, json) =
            Request::from_page("test-id".into(), "https://example.com/path", page).unwrap();
        assert_eq!(request.rp_id, "example.com");
        assert_eq!(request.origin, "https://example.com");
        assert_eq!(
            request.ceremony,
            Ceremony::Get {
                allow_credentials: vec![]
            }
        );
        assert_eq!(request.user_verification, UserVerification::Preferred);
        assert_eq!(request.client_data_hash, client_data_hash(&json));

        for page in [
            r#"{"type":"get","document_origin":"https://example.com","challenge":"AAECAwQFBgcICQoLDA0ODw","rp_id":"other.com"}"#,
            r#"{"type":"get","document_origin":"https://example.com","challenge":"AAECAwQFBgcICQoLDA0ODw","allow_credentials":["AQ=="]}"#,
            r#"{"type":"get","document_origin":"https://example.com","challenge":"AAECAwQFBgcICQoLDA0ODw","allow_credentials":[""]}"#,
            r#"{"type":"get","document_origin":"https://example.com","challenge":"not+base64+not+base64+not"}"#,
        ] {
            let page = serde_json::from_str(page).unwrap();
            assert!(Request::from_page("id".into(), "https://example.com", page).is_err());
        }
        assert!(
            serde_json::from_str::<PageRequest>(
                r#"{"type":"get","document_origin":"https://example.com","challenge":"AAECAwQFBgcICQoLDA0ODw","user_verification":"invalid"}"#
            )
            .is_err()
        );
    }

    fn page_request() -> PageRequest {
        PageRequest {
            document_origin: "https://example.com".into(),
            challenge: URL_SAFE_NO_PAD.encode([0; 16]),
            rp_id: None,
            ceremony: Ceremony::Get {
                allow_credentials: vec![],
            },
            user_verification: UserVerification::Preferred,
            app_id: None,
        }
    }

    #[test]
    fn app_id_must_belong_to_the_calling_site_and_never_reaches_enpass() {
        let app_id = |origin: &str, app_id: &str| {
            let mut page = page_request();
            page.document_origin = origin.into();
            page.app_id = Some(app_id.into());
            let (request, _) = Request::from_page("id".into(), origin, page).unwrap();
            let wire = serde_json::to_value(enpass_passkey(&request, None)).unwrap();
            assert!(wire["request"].get("app_id").is_none());
            request.app_id
        };
        let bitbucket = "https://bitbucket.org";
        assert_eq!(app_id(bitbucket, bitbucket).as_deref(), Some(bitbucket));
        assert_eq!(app_id(bitbucket, "").as_deref(), Some(bitbucket));
        let sibling = "https://www.example.com/app-id.json";
        assert_eq!(
            app_id("https://login.example.com", sibling).as_deref(),
            Some(sibling)
        );
        for foreign in [
            "https://example.org",
            "http://bitbucket.org",
            "https://org",
            "bitbucket.org",
        ] {
            assert_eq!(app_id(bitbucket, foreign), None, "{foreign}");
        }
        assert_eq!(app_id("https://a.github.io", "https://b.github.io"), None);
    }

    #[test]
    fn registration_binds_origin_and_create_hash_and_rejects_invalid_ids() {
        let mut input = serde_json::json!({
            "type":"create", "document_origin":"https://example.com", "rp_id":"example.com",
            "challenge":"AAECAwQFBgcICQoLDA0ODw", "user_verification":"required",
            "rp_name":"Example", "user_id":"AQID", "user_name":"alice", "user_display_name":"Alice",
            "resident_key":"required", "attachment":"platform", "exclude_credentials":["BAU"]
        });
        let create = |value: &serde_json::Value| {
            Request::from_page(
                "test".into(),
                "https://example.com/signup",
                serde_json::from_value(value.clone())?,
            )
        };
        let (request, client) = create(&input).unwrap();
        assert_eq!(
            client,
            r#"{"type":"webauthn.create","challenge":"AAECAwQFBgcICQoLDA0ODw","origin":"https://example.com","crossOrigin":false}"#
        );
        let wire = serde_json::to_value(enpass_passkey(&request, None)).unwrap();
        assert_eq!(wire, serde_json::to_value(&request).unwrap());
        assert_eq!(wire["client_data_hash"], client_data_hash(&client));
        assert_eq!(wire["type"], "create");
        assert_eq!(wire["exclude_credentials"], serde_json::json!(["BAU"]));
        assert!(wire.get("allow_credentials").is_none());
        for (name, bad) in [
            ("rp_id", "other.example"),
            ("document_origin", "https://other.example"),
            ("user_id", ""),
            ("user_id", "AQ=="),
            ("resident_key", "never"),
        ] {
            let mut invalid = input.clone();
            invalid[name] = bad.into();
            assert!(create(&invalid).is_err());
        }
        input["user_id"] = URL_SAFE_NO_PAD.encode([0; 65]).into();
        assert!(create(&input).is_err());
        input["user_id"] = "AQID".into();
        input["exclude_credentials"] = serde_json::json!(["AQ=="]);
        assert!(create(&input).is_err());
    }

    #[test]
    fn rejects_opaque_and_mismatched_document_origins() {
        for origin in ["null", "https://other.example", "https://example.com:8443"] {
            let mut page = page_request();
            page.document_origin = origin.into();
            assert!(Request::from_page("id".into(), "https://example.com/path", page).is_err());
        }
    }

    #[test]
    fn rejects_requests_with_unsupported_committed_origins() {
        for uri in [
            "http://example.test",
            "file:///tmp/page.html",
            "about:blank",
        ] {
            let error = Request::from_page("id".into(), uri, page_request()).unwrap_err();
            assert_eq!(error.to_string(), "unsupported passkey origin");
        }
    }

    #[test]
    fn rejects_requests_with_invalid_rp_ids() {
        for rp_id in ["other.test", "", "com"] {
            let mut page = page_request();
            page.rp_id = Some(rp_id.into());
            let error = Request::from_page("id".into(), "https://example.com", page).unwrap_err();
            assert_eq!(error.to_string(), "invalid passkey RP ID");
        }
    }

    #[test]
    fn enforces_challenge_and_credential_byte_limits() {
        for (size, accepted) in [
            (15, false),
            (16, true),
            (1025, true),
            (4096, true),
            (4097, false),
        ] {
            let mut page = page_request();
            page.challenge = URL_SAFE_NO_PAD.encode(vec![0; size]);
            assert_eq!(
                Request::from_page("id".into(), "https://example.com", page).is_ok(),
                accepted
            );
        }
        for (size, accepted) in [(1024, true), (1025, false)] {
            let mut page = page_request();
            page.ceremony = Ceremony::Get {
                allow_credentials: vec![URL_SAFE_NO_PAD.encode(vec![0; size])],
            };
            assert_eq!(
                Request::from_page("id".into(), "https://example.com", page).is_ok(),
                accepted
            );
        }
        for (count, accepted) in [(64, true), (65, false)] {
            let mut page = page_request();
            page.ceremony = Ceremony::Get {
                allow_credentials: vec!["AQID".into(); count],
            };
            assert_eq!(
                Request::from_page("id".into(), "https://example.com", page).is_ok(),
                accepted
            );
        }
    }

    #[test]
    fn enforces_rp_id_and_serialized_message_limits() {
        let rp_id = [
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61),
        ]
        .join(".");
        for (id, accepted) in [(rp_id.clone(), true), (format!("{rp_id}d"), false)] {
            let uri = format!("https://{id}");
            let mut page = page_request();
            page.document_origin = uri.clone();
            page.rp_id = Some(id);
            assert_eq!(
                Request::from_page("id".into(), &uri, page).is_ok(),
                accepted
            );
        }
        for (size, accepted) in [(65536, true), (65537, false)] {
            let json = format!("\"{}\"", "x".repeat(size - 2));
            assert_eq!(page_message_within_bounds(&json), accepted);
        }
    }

    #[test]
    fn encodes_and_decodes_protocol_frames() {
        let request = fixture_request();
        let frame = encode_frame(&request).unwrap();
        let length = frame_length(frame[..4].try_into().unwrap()).unwrap();
        assert_eq!(length, frame.len() - 4);
        let expected = serde_json::json!({
            "type": "get", "request_id": "test-id", "origin": "https://example.com",
            "rp_id": "example.com", "allow_credentials": ["AQID"],
            "client_data_hash": "pDibnIBczykv6QLlT-9H1s7iAjNziKZyJGsWq8Qkxlk",
            "user_verification": "preferred"
        });
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&frame[4..]).unwrap(),
            expected
        );
        assert_eq!(
            serde_json::from_slice::<Request>(&frame[4..]).unwrap(),
            request
        );
        assert_eq!(
            serde_json::to_value(enpass_passkey(&request, None)).unwrap(),
            serde_json::json!({"type":"picker_get", "code":picker_code(), "request":expected.clone()})
        );
        let window = BrowserWindow {
            title: "Atlas — Browser".into(),
            last_used: true,
        };
        let mut placed = expected;
        placed["browser_window"] =
            serde_json::json!({"title": "Atlas — Browser", "last_used": true});
        assert_eq!(
            serde_json::to_value(enpass_passkey(&request, Some(&window))).unwrap(),
            serde_json::json!({"type":"picker_get", "code":picker_code(), "request":placed})
        );
        assert_eq!(
            serde_json::from_str::<Reply>(r#"{"type":"denied"}"#).unwrap(),
            Reply::Denied
        );
        assert_eq!(
            serde_json::from_str::<Reply>(r#"{"type":"error","message":"invalid"}"#).unwrap(),
            Reply::Error {
                message: "invalid".into()
            }
        );
    }

    #[test]
    fn rejects_oversize_frames() {
        assert!(encode_frame(&"x".repeat(MAX_FRAME_SIZE)).is_err());
        // A JSON string body of exactly the limit (two quotes included) still fits.
        let frame = encode_frame(&"x".repeat(MAX_FRAME_SIZE - 2)).unwrap();
        assert_eq!(frame.len(), 4 + MAX_FRAME_SIZE);
        assert_eq!(frame[..4], (MAX_FRAME_SIZE as u32).to_le_bytes());
        assert_eq!(
            frame_length((MAX_FRAME_SIZE as u32).to_le_bytes()).unwrap(),
            MAX_FRAME_SIZE
        );
        assert!(frame_length((MAX_FRAME_SIZE as u32 + 1).to_le_bytes()).is_err());
        // enpass-gui accepts frames up to 1 MiB.
        assert!(frame_length(1_048_576u32.to_le_bytes()).is_ok());
        assert!(frame_length(1_048_577u32.to_le_bytes()).is_err());
    }

    fn read_request(stream: &mut UnixStream) -> Request {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut header = [0; 4];
        stream.read_exact(&mut header).unwrap();
        let mut body = vec![0; frame_length(header).unwrap()];
        stream.read_exact(&mut body).unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    fn exchange(reply: Option<&'static [u8]>) -> Result<Reply> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("socket");
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            assert_eq!(read_request(&mut stream), fixture_request());
            if let Some(reply) = reply {
                stream
                    .write_all(&(reply.len() as u32).to_le_bytes())
                    .unwrap();
                stream.write_all(reply).unwrap();
            }
        });
        let result = glib::MainContext::new().block_on(request_at(&path, &fixture_request()));
        server.join().unwrap();
        result.map(|reply: Option<Reply>| reply.expect("connected to test socket"))
    }

    #[test]
    fn address_reply_only_exposes_the_five_form_fields() {
        let reply = serde_json::from_value::<AddressReply>(serde_json::json!({
            "type":"address", "street":"1 Test St", "city":"Austin", "postal_code":"78701",
            "state":"Texas", "country":"US", "extra":"unused"
        }))
        .unwrap();
        let AddressReply::Address(address) = reply else {
            panic!("expected address")
        };
        assert_eq!(
            serde_json::to_value(address).unwrap(),
            serde_json::json!({
                "street":"1 Test St", "city":"Austin", "postalCode":"78701", "state":"Texas", "country":"US"
            })
        );
    }

    #[test]
    fn encodes_login_requests() {
        let caller = CliIdentity {
            pid: 17,
            dev: 4,
            ino: 77,
        };
        let origin = "http://localhost:8181";
        for (request, expected) in [
            (
                LoginRequest::Logins { origin },
                serde_json::json!({"type":"logins", "origin":origin}),
            ),
            (
                LoginRequest::PickerAddress {
                    origin,
                    document: "document-a",
                    code: "1234abcd",
                },
                serde_json::json!({"type":"picker_address", "origin":origin, "document":"document-a", "code":"1234abcd"}),
            ),
            (
                LoginRequest::PickerLogins {
                    origin,
                    document: "document-a",
                    code: "1234abcd",
                },
                serde_json::json!({"type":"picker_logins", "origin":origin, "document":"document-a", "code":"1234abcd"}),
            ),
            (
                LoginRequest::VerifyCli { caller },
                serde_json::json!({"type":"verify_cli","caller":{"pid":17,"dev":4,"ino":77}}),
            ),
        ] {
            assert_login_request_frame(request, expected);
        }
    }

    fn assert_login_request_frame(request: LoginRequest<'_>, expected: serde_json::Value) {
        let frame = encode_frame(&request).unwrap();
        assert_eq!(
            frame_length(frame[..4].try_into().unwrap()).unwrap(),
            frame.len() - 4
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&frame[4..]).unwrap(),
            expected
        );
    }

    #[test]
    fn picker_fill_wire_type_depends_on_second_step() {
        for (second_step, kind) in [(false, "picker_fill"), (true, "picker_code")] {
            let fill = PickerFillRequest {
                origin: "https://example.test",
                document: "document-a",
                ticket: "synthetic-ticket",
                id: "account-2",
            };
            assert_login_request_frame(
                fill.into_request(second_step),
                serde_json::json!({
                    "type": kind,
                    "origin": "https://example.test",
                    "document": "document-a",
                    "ticket": "synthetic-ticket",
                    "id": "account-2"
                }),
            );
        }
    }

    #[test]
    fn agent_fill_wire_type_depends_on_second_step() {
        for (second_step, kind) in [(false, "agent_fill_v2"), (true, "agent_code")] {
            let fill = AgentFillRequest {
                caller: CliIdentity {
                    pid: 17,
                    dev: 4,
                    ino: 77,
                },
                account: &AgentAccount {
                    origin: "https://example.test".into(),
                    username: "account@example.test".into(),
                    item: Some("11111111-1111-4111-8111-111111111111".into()),
                },
                document: "document-a",
                tab: 42,
                request_id: "request-a",
            };
            assert_login_request_frame(
                fill.into_request(second_step),
                serde_json::json!({
                    "type": kind,
                    "caller": {"pid": 17, "dev": 4, "ino": 77},
                    "origin": "https://example.test",
                    "document": "document-a",
                    "tab": 42,
                    "username": "account@example.test",
                    "item": "11111111-1111-4111-8111-111111111111",
                    "request_id": "request-a"
                }),
            );
        }
    }

    #[test]
    fn decodes_login_list_without_exposing_metadata_in_debug() {
        let reply = serde_json::from_str::<LoginsReply>(
            r#"{"type":"logins","accounts":[{"id":"one","title":"Home","username":"alex@test"}]}"#,
        )
        .unwrap();
        let LoginsReply::Logins { accounts } = reply else {
            panic!("expected accounts")
        };
        assert_eq!(accounts.len(), 1);
        assert_eq!(
            (
                &*accounts[0].id,
                &*accounts[0].title,
                &*accounts[0].username
            ),
            ("one", "Home", "alex@test")
        );
        assert_eq!(
            format!("{:?}", LoginList::Accounts(accounts)),
            "Accounts(1)"
        );
        assert!(matches!(
            serde_json::from_str(r#"{"type":"locked"}"#).unwrap(),
            LoginsReply::Locked
        ));
        assert!(matches!(
            serde_json::from_str(r#"{"type":"error","message":"bad origin"}"#).unwrap(),
            LoginsReply::Error
        ));
    }

    #[test]
    fn account_debug_is_redacted_and_username_argument_has_no_password() {
        let account = LoginAccount {
            id: "fixture-id".into(),
            title: "Fixture title".into(),
            username: "fixture\"user".into(),
            has_password: true,
            has_code: false,
        };
        assert_eq!(format!("{account:?}"), "LoginAccount(<redacted>)");
        let argument = account.username_argument();
        let decoded: (String, Option<String>) = serde_json::from_str(argument.as_str()).unwrap();
        assert_eq!(decoded, (account.username, None));
    }

    #[test]
    fn an_account_has_a_password_unless_enpass_says_otherwise() {
        let has_password = |json| {
            serde_json::from_str::<LoginAccount>(json)
                .unwrap()
                .has_password
        };
        assert!(has_password(r#"{"id":"a","title":"t","username":"u"}"#));
        assert!(!has_password(
            r#"{"id":"a","title":"t","username":"u","has_password":false}"#
        ));
    }

    #[test]
    fn an_account_has_a_code_only_when_enpass_says_so() {
        let has_code = |json| serde_json::from_str::<LoginAccount>(json).unwrap().has_code;
        assert!(!has_code(r#"{"id":"a","title":"t","username":"u"}"#));
        assert!(!has_code(
            r#"{"id":"a","title":"t","username":"u","has_code":false}"#
        ));
        assert!(has_code(
            r#"{"id":"a","title":"t","username":"u","has_code":true}"#
        ));
    }

    #[test]
    fn login_list_debug_distinguishes_terminal_states() {
        assert_eq!(format!("{:?}", LoginList::Locked), "Locked");
        assert_eq!(format!("{:?}", LoginList::CannotConnect), "CannotConnect");
        assert_eq!(format!("{:?}", LoginList::LoadFailed), "LoadFailed");
    }

    #[test]
    fn picker_code_is_eight_hex_digits_and_stable_in_process() {
        let code = picker_code();
        assert_eq!(code.len(), 8);
        assert!(code.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(code, picker_code());
    }

    #[test]
    fn picker_list_requires_a_ticket_and_rejects_metadata_only_replies() {
        let reply = serde_json::from_str::<PickerLoginsReply>(
            r#"{"type":"picker_logins","accounts":[{"id":"one","title":"Test","username":"fixture-user"}],"ticket":"synthetic-ticket"}"#,
        )
        .unwrap();
        let PickerLoginsReply::PickerLogins { accounts, ticket } = reply else {
            panic!("expected picker accounts and ticket");
        };
        assert_eq!(accounts[0].id, "one");
        assert_eq!(ticket.as_str(), "synthetic-ticket");
        for invalid in [
            r#"{"type":"picker_logins","accounts":[]}"#,
            r#"{"type":"logins","accounts":[]}"#,
        ] {
            assert!(serde_json::from_str::<PickerLoginsReply>(invalid).is_err());
        }
        assert!(matches!(
            serde_json::from_str(r#"{"type":"locked"}"#).unwrap(),
            PickerLoginsReply::Locked
        ));
        assert!(matches!(
            serde_json::from_str(r#"{"type":"error"}"#).unwrap(),
            PickerLoginsReply::Error
        ));
    }

    #[test]
    fn decodes_password_terminal_replies() {
        let reply = serde_json::from_str::<PasswordReply>(
            r#"{"type":"password","username":"test-user","password":"test-password"}"#,
        )
        .unwrap();
        let PasswordReply::Password(credentials) = reply else {
            panic!("expected credentials")
        };
        assert_eq!(credentials.username, "test-user");
        assert_eq!(credentials.password.as_str(), "test-password");
        for (reply, answer) in [
            (r#"{"type":"denied"}"#, "denied"),
            (r#"{"type":"denied","reason":"locked"}"#, "denied: locked"),
            (
                r#"{"type":"denied","reason":"multiple_matches","matches":2}"#,
                "denied: 2 items match",
            ),
        ] {
            let PasswordReply::Denied(denial) = serde_json::from_str(reply).unwrap() else {
                panic!("expected a denial")
            };
            assert_eq!(denial.to_string(), answer);
        }
        assert!(matches!(
            serde_json::from_str(r#"{"type":"error","message":"unknown id"}"#).unwrap(),
            PasswordReply::Error
        ));
    }

    #[test]
    fn code_reply_encodes_an_argument_with_no_username() {
        let reply =
            serde_json::from_str::<PasswordReply>(r#"{"type":"code","code":"012345"}"#).unwrap();
        let PasswordReply::Code { code } = reply else {
            panic!("expected a code reply");
        };
        let argument = code.into_code_argument().unwrap();
        assert_eq!(argument.as_str(), r#"[null,"012345"]"#);
    }

    #[test]
    fn code_argument_rejects_empty_and_non_ascii_digit_strings() {
        for invalid in ["", " 123", "123\n", "-123", "12a3", "１２３", "12\0"] {
            assert!(SecretString(invalid.into()).into_code_argument().is_none());
        }
    }

    #[test]
    fn login_password_matches_only_the_exact_username() {
        let credentials: LoginPassword =
            serde_json::from_str(r#"{"username":"Test-user","password":"fixture"}"#).unwrap();
        assert!(credentials.matches_username("Test-user"));
        assert!(!credentials.matches_username("test-user"));
        assert!(!credentials.matches_username("Test-user "));
    }

    #[test]
    fn password_argument_round_trips_json_special_characters() {
        let credentials: LoginPassword =
            serde_json::from_str(r#"{"username":"test\"user","password":"fixture\n\u0000value"}"#)
                .unwrap();
        let argument = credentials.into_json_argument();
        assert!(!argument.as_str().contains('\0'));
        let decoded: (String, String) = serde_json::from_str(argument.as_str()).unwrap();
        assert_eq!(decoded, ("test\"user".into(), "fixture\n\0value".into()));
    }

    #[test]
    fn dropping_agent_fill_closes_pending_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("socket");
        let listener = UnixListener::bind(&path).unwrap();
        let (ready, wait) = futures::channel::oneshot::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut header = [0; 4];
            stream.read_exact(&mut header).unwrap();
            let mut body = vec![0; frame_length(header).unwrap()];
            stream.read_exact(&mut body).unwrap();
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                value,
                serde_json::json!({
                    "type": "agent_fill_v2", "caller":{"pid":17,"dev":4,"ino":77}, "origin": "https://example.test", "document": "doc-a",
                    "tab": 42, "username": "test-user", "request_id": "req-a"
                })
            );
            ready.send(()).unwrap();
            assert_eq!(stream.read(&mut [0]).unwrap(), 0);
        });
        glib::MainContext::new().block_on(async {
            let fill = AgentFillRequest {
                caller: CliIdentity {
                    pid: 17,
                    dev: 4,
                    ino: 77,
                },
                account: &AgentAccount {
                    origin: "https://example.test".into(),
                    username: "test-user".into(),
                    item: None,
                },
                document: "doc-a",
                tab: 42,
                request_id: "req-a",
            };
            let request = fill.into_request(false);
            let pending = Box::pin(request_at::<PasswordReply>(&path, &request));
            match futures::future::select(pending, Box::pin(wait)).await {
                futures::future::Either::Left(_) => {
                    panic!("agent fill completed before cancellation")
                }
                futures::future::Either::Right((ready, pending)) => {
                    ready.unwrap();
                    drop(pending);
                }
            }
        });
        server.join().unwrap();
    }

    #[test]
    fn round_trip_assertion() {
        let reply = exchange(Some(br#"{"type":"assertion","credential_id":"AQID","authenticator_data":"BAU","signature":"Bgc","user_handle":null}"#)).unwrap();
        assert_eq!(
            reply,
            Reply::Assertion {
                credential_id: "AQID".into(),
                authenticator_data: "BAU".into(),
                signature: "Bgc".into(),
                user_handle: None,
                app_id: false,
            }
        );
    }

    #[test]
    fn closed_without_reply_is_an_error() {
        let error = exchange(None).unwrap_err();
        assert!(format!("{error:#}").contains("incomplete Enpass reply frame"));
    }

    #[test]
    fn malformed_reply_reports_location_without_reply_contents() {
        let error = exchange(Some(br#"{"type":"synthetic-invalid-type"}"#)).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.starts_with("invalid Enpass reply JSON at 1:"));
        assert!(!message.contains("synthetic-invalid-type"));
    }

    #[test]
    fn closed_input_stream_reports_read_failure() {
        let input = gio::MemoryInputStream::new();
        input.close(gio::Cancellable::NONE).unwrap();
        let error = glib::MainContext::new()
            .block_on(read_reply::<Reply>(input.upcast_ref()))
            .unwrap_err();
        assert!(format!("{error:#}").starts_with("read Enpass reply length:"));
        assert!(
            error
                .downcast_ref::<glib::Error>()
                .unwrap()
                .matches(gio::IOErrorEnum::Closed)
        );
    }

    #[test]
    fn closed_output_stream_reports_write_failure() {
        let output = gio::MemoryOutputStream::new_resizable();
        output.close(gio::Cancellable::NONE).unwrap();
        let frame = encode_frame(&fixture_request()).unwrap();
        let error = glib::MainContext::new()
            .block_on(write_frame(output.upcast_ref(), frame))
            .unwrap_err();
        assert!(format!("{error:#}").starts_with("write Enpass request frame:"));
        assert!(
            error
                .downcast_ref::<glib::Error>()
                .unwrap()
                .matches(gio::IOErrorEnum::Closed)
        );
        assert_eq!(output.data_size(), 0);
    }

    #[test]
    fn missing_socket_means_no_credential() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("socket");
        let reply = glib::MainContext::new()
            .block_on(request_at::<Reply>(&path, &fixture_request()))
            .unwrap();
        assert_eq!(reply, None);
    }

    #[test]
    fn dropping_future_closes_pending_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("socket");
        let listener = UnixListener::bind(&path).unwrap();
        let (ready, wait) = futures::channel::oneshot::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            assert_eq!(read_request(&mut stream), fixture_request());
            ready.send(()).unwrap();
            assert_eq!(stream.read(&mut [0]).unwrap(), 0);
        });
        glib::MainContext::new().block_on(async {
            let request = fixture_request();
            let pending = Box::pin(request_at::<Reply>(&path, &request));
            let ready = Box::pin(wait);
            match futures::future::select(pending, ready).await {
                futures::future::Either::Left(_) => panic!("request completed before cancellation"),
                futures::future::Either::Right((ready, pending)) => {
                    ready.unwrap();
                    drop(pending);
                }
            }
        });
        server.join().unwrap();
    }

    #[test]
    fn socket_lives_in_the_state_directory() {
        assert_eq!(
            socket_path(Some("/s".into()), Some("/h".into())),
            Some(PathBuf::from("/s/enpass-gui/socket"))
        );
        assert_eq!(
            socket_path(Some("".into()), Some("/h".into())),
            Some(PathBuf::from("/h/.local/state/enpass-gui/socket"))
        );
        assert_eq!(socket_path(None, None), None);
    }
}
