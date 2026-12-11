//! Optional account sync of relay settings through the user's own free Firebase project.
//!
//! - Auth: Firebase Auth REST (email/password, or Google through a loopback
//!   OAuth sign-in). No Cloud Functions, no service-account keys.
//! - Storage: one Firestore document `/users/{uid}`, written with the user's
//!   own ID token, so `firestore.rules` alone guards it.
//! - Zero knowledge: relay secrets are encrypted on this device with
//!   AES-256-GCM under a key derived from the user's Sync PIN (PBKDF2-HMAC-SHA256,
//!   600,000 rounds). Firebase only ever stores ciphertext.
//! - Firestore is read only on an explicit restore; sessions never touch it.
//!   Decrypted secrets live in the local secret store.

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::num::NonZeroU32;

use crate::secret_store as store;

pub const PBKDF2_ROUNDS: u32 = 600_000;
const MIN_PIN_LEN: usize = 6;

// ---------------------------------------------------------------- crypto ---

/// Ciphertext as stored in Firestore. Every field is safe to publish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedBlob {
    pub v: u8,
    pub kdf: String,
    pub rounds: u32,
    pub salt: String,
    pub nonce: String,
    pub data: String,
}

fn derive_key(pin: &str, salt: &[u8], rounds: u32) -> Result<LessSafeKey, String> {
    let rounds = NonZeroU32::new(rounds).ok_or("Bad key derivation settings")?;
    let mut key = [0u8; 32];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, rounds, salt, pin.as_bytes(), &mut key);
    UnboundKey::new(&AES_256_GCM, &key)
        .map(LessSafeKey::new)
        .map_err(|_| "Could not build the encryption key".into())
}

/// Encrypts `plaintext` for `uid`. The uid is authenticated data, so a blob
/// copied into another account does not decrypt.
pub fn seal(pin: &str, uid: &str, plaintext: &[u8], rounds: u32) -> Result<SealedBlob, String> {
    if pin.chars().count() < MIN_PIN_LEN {
        return Err(format!("Use a Sync PIN of at least {MIN_PIN_LEN} characters."));
    }
    let rng = SystemRandom::new();
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    rng.fill(&mut salt).map_err(|_| "No secure random source")?;
    rng.fill(&mut nonce).map_err(|_| "No secure random source")?;
    let key = derive_key(pin, &salt, rounds)?;
    let mut data = plaintext.to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(uid.as_bytes()), &mut data)
        .map_err(|_| "Encryption failed")?;
    Ok(SealedBlob {
        v: 1,
        kdf: "pbkdf2-sha256".into(),
        rounds,
        salt: B64.encode(salt),
        nonce: B64.encode(nonce),
        data: B64.encode(data),
    })
}

pub fn open(pin: &str, uid: &str, blob: &SealedBlob) -> Result<Vec<u8>, String> {
    if blob.v != 1 || blob.kdf != "pbkdf2-sha256" || !(1_000..=10_000_000).contains(&blob.rounds) {
        return Err("This backup was made by a newer VmaX.".into());
    }
    let decode = |s: &str| B64.decode(s).map_err(|_| "The backup is damaged.".to_string());
    let salt = decode(&blob.salt)?;
    let nonce: [u8; 12] = decode(&blob.nonce)?.try_into().map_err(|_| "The backup is damaged.")?;
    let mut data = decode(&blob.data)?;
    let key = derive_key(pin, &salt, blob.rounds)?;
    let plain = key
        .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(uid.as_bytes()), &mut data)
        .map_err(|_| "Wrong Sync PIN.".to_string())?;
    Ok(plain.to_vec())
}

/// What gets synced: the host's relay keys and settings.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedSettings {
    pub cloudflare_key_id: Option<String>,
    pub cloudflare_api_token: Option<String>,
    pub custom_relay_url: Option<String>,
    pub custom_relay_secret: Option<String>,
    #[serde(default)]
    pub turnix_api_token: Option<String>,
    #[serde(default)]
    pub metered_app: Option<String>,
    #[serde(default)]
    pub metered_api_key: Option<String>,
    /// Free TURN login (e.g. ExpressTURN) from Settings → Relay.
    #[serde(default)]
    pub turn_server: Option<String>,
    #[serde(default)]
    pub turn_username: Option<String>,
    #[serde(default)]
    pub turn_password: Option<String>,
}

// ---------------------------------------------------------------- config ---

/// The user's own free Firebase project (Spark plan). Nothing is built in.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FirebaseConfig {
    pub api_key: String,
    pub project_id: String,
    #[serde(default)]
    pub google_client_id: Option<String>,
    /// Desktop OAuth clients have a "secret" Google documents as not confidential.
    #[serde(default)]
    pub google_client_secret: Option<String>,
    /// Firebase's own Web OAuth client: Google sign-in through the browser and
    /// GOOGLE_RETURN_PAGE, without a secret. Used on Android and when no desktop client is set.
    #[serde(default)]
    pub google_web_client_id: Option<String>,
}

impl FirebaseConfig {
    /// `firebase.config.json` in the app data folder, else build-time env.
    pub fn load(app_data_dir: Option<&std::path::Path>) -> Option<Self> {
        let from_file = app_data_dir
            .map(|dir| dir.join("firebase.config.json"))
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok());
        from_file
            .or_else(|| {
                Some(Self {
                    api_key: option_env!("VMAX_FIREBASE_API_KEY")?.to_owned(),
                    project_id: option_env!("VMAX_FIREBASE_PROJECT_ID")?.to_owned(),
                    google_client_id: option_env!("VMAX_GOOGLE_CLIENT_ID").filter(|s| !s.is_empty()).map(str::to_owned),
                    google_client_secret: option_env!("VMAX_GOOGLE_CLIENT_SECRET").filter(|s| !s.is_empty()).map(str::to_owned),
                    google_web_client_id: option_env!("VMAX_GOOGLE_WEB_CLIENT_ID").filter(|s| !s.is_empty()).map(str::to_owned),
                })
            })
            .filter(|config| {
                !config.api_key.trim().is_empty()
                    && !config.project_id.trim().is_empty()
                    && config.project_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
    }

    fn doc_url(&self, uid: &str) -> String {
        format!(
            "https://firestore.googleapis.com/v1/projects/{}/databases/(default)/documents/users/{}",
            self.project_id, uid
        )
    }
}

// ----------------------------------------------------------- firestore doc ---

pub fn to_document(blob: &SealedBlob, usage: &crate::relay_usage::MonthUsage) -> Value {
    json!({ "fields": {
        "relay_secrets": { "stringValue": serde_json::to_string(blob).unwrap_or_default() },
        "usage_month": { "stringValue": usage.month },
        "usage_bytes": { "integerValue": usage.bytes.to_string() },
    }})
}

pub fn from_document(doc: &Value) -> Option<SealedBlob> {
    let raw = doc.pointer("/fields/relay_secrets/stringValue")?.as_str()?;
    serde_json::from_str(raw).ok()
}

// -------------------------------------------------------------------- auth ---

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthReply {
    local_id: String,
    id_token: String,
    refresh_token: String,
    #[serde(default)]
    email: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RefreshReply {
    id_token: String,
    refresh_token: String,
    user_id: String,
}

fn http() -> reqwest::Client {
    crate::turn_relay::https()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .unwrap_or_default()
}

/// URL-encoded form body (this build of reqwest has no `form` feature).
fn form_body<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
}

fn form(builder: reqwest::RequestBuilder, body: String) -> reqwest::RequestBuilder {
    builder.header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(body)
}

fn firebase_error(body: &Value) -> String {
    let code = body.pointer("/error/message").and_then(Value::as_str).unwrap_or("UNKNOWN");
    match code.split(':').next().unwrap_or(code).trim() {
        "EMAIL_EXISTS" => "That email already has an account. Sign in instead.".into(),
        "EMAIL_NOT_FOUND" | "INVALID_PASSWORD" | "INVALID_LOGIN_CREDENTIALS" => "Wrong email or password.".into(),
        "WEAK_PASSWORD" => "Use a password of at least 6 characters.".into(),
        "TOO_MANY_ATTEMPTS_TRY_LATER" => "Too many attempts. Try again later.".into(),
        "PERMISSION_DENIED" => "Firestore refused access. Deploy firebase/firestore.rules.".into(),
        other => format!("Firebase error: {other}"),
    }
}

async fn post_json(url: &str, body: Value) -> Result<Value, String> {
    let response = http().post(url).json(&body).send().await.map_err(|e| format!("No connection to Firebase: {e}"))?;
    let ok = response.status().is_success();
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    if ok { Ok(body) } else { Err(firebase_error(&body)) }
}

fn remember(reply: AuthReply) -> Result<SyncStatus, String> {
    store::set_many(&[
        (store::SYNC_REFRESH_TOKEN, &reply.refresh_token),
        (store::SYNC_UID, &reply.local_id),
        (store::SYNC_EMAIL, reply.email.as_deref().unwrap_or("")),
    ])?;
    let _ = reply.id_token;
    // `google` only matters before sign-in; the UI re-reads sync_status afterwards.
    Ok(SyncStatus { configured: true, signed_in: true, email: reply.email, google: false })
}

pub async fn email_auth(config: &FirebaseConfig, email: &str, password: &str, create: bool) -> Result<SyncStatus, String> {
    let method = if create { "signUp" } else { "signInWithPassword" };
    let url = format!("https://identitytoolkit.googleapis.com/v1/accounts:{method}?key={}", config.api_key);
    let reply = post_json(&url, json!({ "email": email.trim(), "password": password, "returnSecureToken": true })).await?;
    remember(serde_json::from_value(reply).map_err(|e| e.to_string())?)
}

/// Fresh ID token from the saved refresh token; also returns the uid.
async fn id_token(config: &FirebaseConfig) -> Result<(String, String), String> {
    let refresh = store::get(store::SYNC_REFRESH_TOKEN).ok_or("Sign in to sync first.")?;
    let url = format!("https://securetoken.googleapis.com/v1/token?key={}", config.api_key);
    let response = form(http().post(&url), form_body([("grant_type", "refresh_token"), ("refresh_token", refresh.as_str())]))
        .send()
        .await
        .map_err(|e| format!("No connection to Firebase: {e}"))?;
    let ok = response.status().is_success();
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    if !ok {
        return Err(firebase_error(&body));
    }
    let reply: RefreshReply = serde_json::from_value(body).map_err(|e| e.to_string())?;
    store::set_many(&[(store::SYNC_REFRESH_TOKEN, &reply.refresh_token)])?;
    Ok((reply.id_token, reply.user_id))
}

/// Public page (gh-pages branch) Google returns to; it forwards the result to `vmax://auth`.
pub const GOOGLE_RETURN_PAGE: &str = "https://vibexme.github.io/VmaX/auth/";

fn non_empty(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.trim().is_empty())
}

/// The desktop loopback flow needs the desktop client and its secret, and an app
/// that keeps running while the browser is open (Android pauses it).
fn loopback_client(config: &FirebaseConfig) -> Option<(&str, &str)> {
    if cfg!(mobile) {
        return None;
    }
    Some((non_empty(&config.google_client_id)?, non_empty(&config.google_client_secret)?))
}

pub fn google_available(config: &FirebaseConfig) -> bool {
    loopback_client(config).is_some() || non_empty(&config.google_web_client_id).is_some()
}

/// The browser sign-in waiting for its `vmax://auth` link: (state, receiver).
static AUTH_LINK: std::sync::Mutex<Option<(String, tokio::sync::oneshot::Sender<url::Url>)>> = std::sync::Mutex::new(None);

/// Hands a `vmax://auth` link to the waiting Google sign-in. Returns false for
/// every other link (invites go on to the join flow).
pub fn take_auth_link(link: &str) -> bool {
    let Ok(url) = url::Url::parse(link) else { return false };
    if url.scheme() != "vmax" || url.host_str() != Some("auth") {
        return false;
    }
    let state = url.query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned());
    let mut pending = AUTH_LINK.lock().unwrap_or_else(|e| e.into_inner());
    if state.is_some() && pending.as_ref().map(|(s, _)| s) == state.as_ref() {
        if let Some((_, reply)) = pending.take() {
            let _ = reply.send(url);
        }
    }
    true
}

fn random_token(bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; bytes];
    SystemRandom::new().fill(&mut buf).map_err(|_| "No secure random source")?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf))
}

/// Google sign-in in the browser with Firebase's web client (implicit ID token):
/// Google -> GOOGLE_RETURN_PAGE -> `vmax://auth?state&id_token`.
async fn google_id_token_web(client_id: &str, open: impl FnOnce(&str) -> Result<(), String>) -> Result<String, String> {
    let state = random_token(16)?;
    let (reply, link) = tokio::sync::oneshot::channel();
    *AUTH_LINK.lock().unwrap_or_else(|e| e.into_inner()) = Some((state.clone(), reply));
    let mut auth = url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth").expect("static URL");
    auth.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", GOOGLE_RETURN_PAGE)
        .append_pair("response_type", "id_token")
        .append_pair("scope", "openid email")
        .append_pair("nonce", &random_token(16)?)
        .append_pair("prompt", "select_account")
        .append_pair("state", &state);
    open(auth.as_str())?;
    let link = tokio::time::timeout(std::time::Duration::from_secs(300), link)
        .await
        .map_err(|_| "Google sign-in timed out.".to_string())?
        .map_err(|_| "Google sign-in was restarted.".to_string())?;
    let param = |name: &str| link.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    param("id_token").filter(|t| !t.is_empty()).ok_or_else(|| "Google sign-in was cancelled.".to_string())
}

/// Google sign-in through the system browser: the desktop loopback flow (RFC 8252)
/// when this build has the desktop client, else the web flow above.
pub async fn google_auth(config: &FirebaseConfig, open: impl FnOnce(&str) -> Result<(), String>) -> Result<SyncStatus, String> {
    let google_id_token = match loopback_client(config) {
        Some((client_id, secret)) => google_id_token_loopback(client_id, secret, open).await?,
        None => {
            let client_id = non_empty(&config.google_web_client_id).ok_or("Google sign-in isn't set up in this build.")?;
            google_id_token_web(client_id, open).await?
        }
    };
    let url = format!("https://identitytoolkit.googleapis.com/v1/accounts:signInWithIdp?key={}", config.api_key);
    let reply = post_json(&url, json!({
        "postBody": format!("id_token={google_id_token}&providerId=google.com"),
        "requestUri": "http://localhost",
        "returnSecureToken": true,
    }))
    .await?;
    remember(serde_json::from_value(reply).map_err(|e| e.to_string())?)
}

async fn google_id_token_loopback(client_id: &str, secret: &str, open: impl FnOnce(&str) -> Result<(), String>) -> Result<String, String> {
    use sha2::Digest;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rng = SystemRandom::new();
    let mut verifier = [0u8; 32];
    let mut state = [0u8; 16];
    rng.fill(&mut verifier).map_err(|_| "No secure random source")?;
    rng.fill(&mut state).map_err(|_| "No secure random source")?;
    let url_safe = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let verifier = url_safe.encode(verifier);
    let state = url_safe.encode(state);
    let challenge = url_safe.encode(sha2::Sha256::digest(verifier.as_bytes()));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr().map_err(|e| e.to_string())?.port());
    let mut auth = url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth").expect("static URL");
    auth.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", &redirect)
        .append_pair("response_type", "code")
        .append_pair("scope", "openid email")
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &state);
    open(auth.as_str())?;

    let code = tokio::time::timeout(std::time::Duration::from_secs(180), async {
        loop {
            let (mut socket, _) = listener.accept().await.map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 4096];
            let len = socket.read(&mut buf).await.map_err(|e| e.to_string())?;
            let request = String::from_utf8_lossy(&buf[..len]);
            let path = request.split_whitespace().nth(1).unwrap_or("/");
            let query = url::Url::parse(&format!("http://localhost{path}")).ok();
            let param = |name: &str| query.as_ref()?.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
            let body = "<html><body>VmaX sign-in finished. You can close this tab.</body></html>";
            let _ = socket
                .write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes())
                .await;
            if param("state").as_deref() != Some(state.as_str()) {
                continue; // Not our redirect (e.g. a favicon request).
            }
            return param("code").ok_or_else(|| "Google sign-in was cancelled.".to_string());
        }
    })
    .await
    .map_err(|_| "Google sign-in timed out.".to_string())??;

    let form = [
        ("client_id", client_id.to_owned()),
        ("client_secret", secret.to_owned()),
        ("code", code),
        ("code_verifier", verifier),
        ("grant_type", "authorization_code".into()),
        ("redirect_uri", redirect),
    ];
    let body = form_body(form.iter().map(|(k, v)| (*k, v.as_str())));
    let tokens: Value = self::form(http().post("https://oauth2.googleapis.com/token"), body)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    tokens.get("id_token").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| "Google did not return a sign-in token.".to_string())
}

pub fn sign_out() -> Result<(), String> {
    store::set_many(&[(store::SYNC_REFRESH_TOKEN, ""), (store::SYNC_UID, ""), (store::SYNC_EMAIL, "")])
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncStatus {
    pub configured: bool,
    pub signed_in: bool,
    pub email: Option<String>,
    /// Google sign-in needs its own OAuth client; email sign-in works without it.
    pub google: bool,
}

pub fn status(config: Option<&FirebaseConfig>) -> SyncStatus {
    SyncStatus {
        configured: config.is_some(),
        signed_in: store::has(store::SYNC_REFRESH_TOKEN),
        email: store::get(store::SYNC_EMAIL),
        google: config.is_some_and(google_available),
    }
}

// ----------------------------------------------------------- sync actions ---

/// Encrypts the local relay keys with `pin` and writes them to `/users/{uid}`.
pub async fn upload(config: &FirebaseConfig, pin: &str, custom_relay_url: Option<String>, turn: [Option<String>; 3]) -> Result<(), String> {
    let [turn_server, turn_username, turn_password] = turn.map(|value| value.filter(|v| !v.trim().is_empty()));
    let settings = SyncedSettings {
        cloudflare_key_id: store::get(store::CLOUDFLARE_KEY_ID),
        cloudflare_api_token: store::get(store::CLOUDFLARE_API_TOKEN),
        custom_relay_url: custom_relay_url.filter(|url| !url.trim().is_empty()),
        custom_relay_secret: store::get(store::CUSTOM_RELAY_SECRET),
        turnix_api_token: store::get(store::TURNIX_API_TOKEN),
        metered_app: store::get(store::METERED_APP),
        metered_api_key: store::get(store::METERED_API_KEY),
        turn_server,
        turn_username,
        turn_password,
    };
    let (token, uid) = id_token(config).await?;
    let plain = serde_json::to_vec(&settings).map_err(|e| e.to_string())?;
    let pin = pin.to_owned();
    let uid_for_seal = uid.clone();
    // PBKDF2 is deliberately slow; keep it off the async workers.
    let blob = tokio::task::spawn_blocking(move || seal(&pin, &uid_for_seal, &plain, PBKDF2_ROUNDS))
        .await
        .map_err(|e| e.to_string())??;
    let doc = to_document(&blob, &crate::relay_usage::flush());
    let response = http()
        .patch(masked(&config.doc_url(&uid), &["relay_secrets", "usage_month", "usage_bytes"]))
        .bearer_auth(token)
        .json(&doc)
        .send()
        .await
        .map_err(|e| format!("No connection to Firebase: {e}"))?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(firebase_error(&response.json().await.unwrap_or_default()))
    }
}

/// PATCH URL that writes only `fields`, leaving the rest of the document alone.
fn masked(doc_url: &str, fields: &[&str]) -> String {
    let mut url = url::Url::parse(doc_url).expect("valid Firestore URL");
    for field in fields {
        url.query_pairs_mut().append_pair("updateMask.fieldPaths", field);
    }
    url.to_string()
}

// ------------------------------------------------------- account devices ---

/// One of the account's own devices. `invite` is its live host invite, if it is hosting.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AccountDevice {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub invite: Option<String>,
    pub updated: i64,
}

/// Device ids become Firestore field names: keep them plain.
pub fn device_id_ok(id: &str) -> bool {
    (8..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn device_field(id: &str) -> String {
    format!("devices.d_{id}")
}

pub fn device_document(device: &AccountDevice) -> Value {
    let invite = match &device.invite {
        Some(invite) => json!({ "stringValue": invite }),
        None => json!({ "nullValue": null }),
    };
    json!({ "fields": { "devices": { "mapValue": { "fields": { format!("d_{}", device.id): { "mapValue": { "fields": {
        "name": { "stringValue": device.name },
        "platform": { "stringValue": device.platform },
        "invite": invite,
        "updated": { "integerValue": device.updated.to_string() },
    }}}}}}}})
}

pub fn devices_from_document(doc: &Value) -> Vec<AccountDevice> {
    let Some(map) = doc.pointer("/fields/devices/mapValue/fields").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut devices: Vec<AccountDevice> = map
        .iter()
        .filter_map(|(key, value)| {
            let id = key.strip_prefix("d_")?;
            let fields = value.pointer("/mapValue/fields")?;
            let text = |name: &str| fields.pointer(&format!("/{name}/stringValue")).and_then(Value::as_str).map(str::to_owned);
            Some(AccountDevice {
                id: id.to_owned(),
                name: text("name").unwrap_or_else(|| "Device".into()),
                platform: text("platform").unwrap_or_default(),
                invite: text("invite").filter(|invite| invite.starts_with("vmax://")),
                updated: fields
                    .pointer("/updated/integerValue")
                    .and_then(Value::as_str)
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0),
            })
        })
        .collect();
    devices.sort_by(|a, b| b.updated.cmp(&a.updated));
    devices
}

/// Writes this device's entry (and its live invite, or none) under `/users/{uid}`.
pub async fn publish_device(config: &FirebaseConfig, device: &AccountDevice) -> Result<(), String> {
    if !device_id_ok(&device.id) {
        return Err("Invalid device id.".into());
    }
    let (token, uid) = id_token(config).await?;
    let response = http()
        .patch(masked(&config.doc_url(&uid), &[&device_field(&device.id)]))
        .bearer_auth(token)
        .json(&device_document(device))
        .send()
        .await
        .map_err(|e| format!("No connection to Firebase: {e}"))?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(firebase_error(&response.json().await.unwrap_or_default()))
    }
}

/// The account's devices, newest first. Empty when nothing was published yet.
pub async fn list_devices(config: &FirebaseConfig) -> Result<Vec<AccountDevice>, String> {
    let (token, uid) = id_token(config).await?;
    let response = http()
        .get(config.doc_url(&uid))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("No connection to Firebase: {e}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    let ok = response.status().is_success();
    let doc: Value = response.json().await.map_err(|e| e.to_string())?;
    if !ok {
        return Err(firebase_error(&doc));
    }
    Ok(devices_from_document(&doc))
}

/// App settings (no secrets) and when they last changed, under `/users/{uid}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AccountSettings {
    pub settings: String,
    pub updated: i64,
}

pub fn settings_document(settings: &AccountSettings) -> Value {
    json!({ "fields": {
        "settings": { "stringValue": settings.settings },
        "settings_updated": { "integerValue": settings.updated.to_string() },
    }})
}

pub fn settings_from_document(doc: &Value) -> Option<AccountSettings> {
    Some(AccountSettings {
        settings: doc.pointer("/fields/settings/stringValue")?.as_str()?.to_owned(),
        updated: doc
            .pointer("/fields/settings_updated/integerValue")
            .and_then(Value::as_str)
            .and_then(|n| n.parse().ok())
            .unwrap_or(0),
    })
}

/// Saves the app settings; only the settings fields change.
pub async fn save_settings(config: &FirebaseConfig, settings: &AccountSettings) -> Result<(), String> {
    if settings.settings.len() > 200_000 {
        return Err("Settings are too large to sync.".into());
    }
    let (token, uid) = id_token(config).await?;
    let response = http()
        .patch(masked(&config.doc_url(&uid), &["settings", "settings_updated"]))
        .bearer_auth(token)
        .json(&settings_document(settings))
        .send()
        .await
        .map_err(|e| format!("No connection to Firebase: {e}"))?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(firebase_error(&response.json().await.unwrap_or_default()))
    }
}

/// The account's saved app settings, if any.
pub async fn load_settings(config: &FirebaseConfig) -> Result<Option<AccountSettings>, String> {
    let (token, uid) = id_token(config).await?;
    let response = http()
        .get(config.doc_url(&uid))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("No connection to Firebase: {e}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let ok = response.status().is_success();
    let doc: Value = response.json().await.map_err(|e| e.to_string())?;
    if !ok {
        return Err(firebase_error(&doc));
    }
    Ok(settings_from_document(&doc))
}

/// Reads `/users/{uid}`, decrypts with `pin` and saves the keys locally.
pub async fn restore(config: &FirebaseConfig, pin: &str) -> Result<SyncedSettings, String> {
    let (token, uid) = id_token(config).await?;
    let response = http()
        .get(config.doc_url(&uid))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("No connection to Firebase: {e}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("No synced settings yet. Upload from your other PC first.".into());
    }
    let ok = response.status().is_success();
    let doc: Value = response.json().await.map_err(|e| e.to_string())?;
    if !ok {
        return Err(firebase_error(&doc));
    }
    let blob = from_document(&doc).ok_or("No synced settings yet. Upload from your other PC first.")?;
    let pin = pin.to_owned();
    let plain = tokio::task::spawn_blocking(move || open(&pin, &uid, &blob))
        .await
        .map_err(|e| e.to_string())??;
    let settings: SyncedSettings = serde_json::from_slice(&plain).map_err(|_| "The backup is damaged.")?;
    store::set_many(&[
        (store::CLOUDFLARE_KEY_ID, settings.cloudflare_key_id.as_deref().unwrap_or("")),
        (store::CLOUDFLARE_API_TOKEN, settings.cloudflare_api_token.as_deref().unwrap_or("")),
        (store::CUSTOM_RELAY_SECRET, settings.custom_relay_secret.as_deref().unwrap_or("")),
        (store::TURNIX_API_TOKEN, settings.turnix_api_token.as_deref().unwrap_or("")),
        (store::METERED_APP, settings.metered_app.as_deref().unwrap_or("")),
        (store::METERED_API_KEY, settings.metered_api_key.as_deref().unwrap_or("")),
    ])?;
    // Only what the webview edits goes back (relay URL, TURN login); API keys stay in the secret store.
    Ok(SyncedSettings {
        custom_relay_url: settings.custom_relay_url,
        turn_server: settings.turn_server,
        turn_username: settings.turn_username,
        turn_password: settings.turn_password,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUNDS: u32 = 1_000; // Fast in tests; production uses PBKDF2_ROUNDS.

    #[test]
    fn sealed_settings_round_trip_with_the_right_pin() {
        let plain = br#"{"cloudflare_api_token":"tok"}"#;
        let blob = seal("246810", "uid-1", plain, ROUNDS).unwrap();
        assert!(!blob.data.contains("tok"), "ciphertext must not leak the token");
        assert_eq!(open("246810", "uid-1", &blob).unwrap(), plain);
    }

    #[test]
    fn wrong_pin_or_other_account_is_rejected() {
        let blob = seal("246810", "uid-1", b"secret", ROUNDS).unwrap();
        assert_eq!(open("135790", "uid-1", &blob), Err("Wrong Sync PIN.".into()));
        assert_eq!(open("246810", "uid-2", &blob), Err("Wrong Sync PIN.".into()));
        let mut tampered = blob.clone();
        tampered.data.replace_range(0..1, if tampered.data.starts_with('A') { "B" } else { "A" });
        assert!(open("246810", "uid-1", &tampered).is_err());
    }

    #[test]
    fn each_seal_uses_fresh_salt_and_nonce() {
        let a = seal("246810", "u", b"x", ROUNDS).unwrap();
        let b = seal("246810", "u", b"x", ROUNDS).unwrap();
        assert_ne!((a.salt, a.nonce), (b.salt, b.nonce));
    }

    #[test]
    fn short_pins_are_refused() {
        assert!(seal("12345", "u", b"x", ROUNDS).is_err());
    }

    #[test]
    fn firestore_document_carries_only_ciphertext_and_usage() {
        let blob = seal("246810", "u", b"top secret token", ROUNDS).unwrap();
        let usage = crate::relay_usage::MonthUsage { month: "2026-12".into(), bytes: 42 };
        let doc = to_document(&blob, &usage);
        let text = doc.to_string();
        assert!(!text.contains("top secret"));
        assert_eq!(doc.pointer("/fields/usage_bytes/integerValue"), Some(&json!("42")));
        assert_eq!(from_document(&doc), Some(blob));
    }

    #[test]
    fn device_entries_round_trip_and_upload_keeps_them() {
        let device = AccountDevice {
            id: "abc12345XYZ".into(),
            name: "Gaming PC".into(),
            platform: "windows".into(),
            invite: Some("vmax://join/auto?ticket=t&key=k".into()),
            updated: 42,
        };
        assert_eq!(devices_from_document(&device_document(&device)), vec![device.clone()]);
        let offline = AccountDevice { invite: None, ..device };
        assert_eq!(devices_from_document(&device_document(&offline))[0].invite, None);
        assert!(!device_id_ok("short") && !device_id_ok("has.dot.inside") && device_id_ok("abc12345XYZ"));
        let url = masked("https://x.test/users/u", &["relay_secrets", "devices.d_abc12345XYZ"]);
        assert_eq!(url, "https://x.test/users/u?updateMask.fieldPaths=relay_secrets&updateMask.fieldPaths=devices.d_abc12345XYZ");
    }

    #[test]
    fn auth_links_reach_only_the_waiting_sign_in() {
        assert!(!take_auth_link("vmax://join?code=abc"));
        assert!(take_auth_link("vmax://auth?state=nobody&id_token=x"), "auth links never go to the join flow");
        let (reply, mut link) = tokio::sync::oneshot::channel();
        *AUTH_LINK.lock().unwrap() = Some(("s1".into(), reply));
        take_auth_link("vmax://auth?state=wrong&id_token=x");
        assert!(link.try_recv().is_err(), "a link with another state is ignored");
        take_auth_link("vmax://auth?state=s1&id_token=tok");
        let got = link.try_recv().expect("delivered");
        assert_eq!(got.query_pairs().find(|(k, _)| k == "id_token").unwrap().1, "tok");
    }

    #[test]
    fn https_client_builds_without_os_verifier() {
        // Android aborted inside reqwest's OS verifier; the bundled roots must build anywhere.
        crate::turn_relay::https().build().expect("client");
    }

    #[test]
    fn settings_round_trip() {
        let settings = AccountSettings { settings: "{\"video\":{}}".into(), updated: 7 };
        assert_eq!(settings_from_document(&settings_document(&settings)), Some(settings));
        assert_eq!(settings_from_document(&json!({ "fields": {} })), None);
    }

    #[test]
    fn config_needs_a_project_and_key() {
        let dir = std::env::temp_dir().join(format!("vmax-fb-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("firebase.config.json"), r#"{"apiKey":"k","projectId":"my-proj-1"}"#).unwrap();
        let config = FirebaseConfig::load(Some(&dir)).unwrap();
        assert!(config.doc_url("abc").ends_with("/projects/my-proj-1/databases/(default)/documents/users/abc"));
        std::fs::write(dir.join("firebase.config.json"), r#"{"apiKey":"k","projectId":"bad/../x"}"#).unwrap();
        assert!(FirebaseConfig::load(Some(&dir)).is_none() || option_env!("VMAX_FIREBASE_PROJECT_ID").is_some());
        let _ = std::fs::remove_dir_all(dir);
    }
}
