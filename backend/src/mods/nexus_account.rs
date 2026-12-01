use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const AUTH_TIMEOUT: Duration = Duration::from_secs(180);
const REFRESH_LEEWAY_SECS: u64 = 60;
const AUTHORIZE_URL: &str = "https://users.nexusmods.com/oauth/authorize";
const TOKEN_URL: &str = "https://users.nexusmods.com/oauth/token";
const VALIDATE_URL: &str = "https://api.nexusmods.com/v1/users/validate.json";
const DEFAULT_REDIRECT_URI: &str = "http://127.0.0.1:41957/callback";
const KEYRING_SERVICE: &str = "com.chipichapa.raesir.nexus";

fn client_id() -> Option<&'static str> {
    option_env!("RAESIR_NEXUS_OAUTH_CLIENT_ID").filter(|id| {
        !id.is_empty()
            && id.len() <= 80
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    })
}

fn redirect_uri() -> &'static str {
    option_env!("RAESIR_NEXUS_OAUTH_REDIRECT_URI")
        .filter(|uri| !uri.is_empty())
        .unwrap_or(DEFAULT_REDIRECT_URI)
}

pub fn configured() -> bool {
    client_id().is_some()
}

pub fn testing() -> bool {
    cfg!(any(debug_assertions, feature = "nexus-review"))
        && std::env::var_os("RAESIR_NEXUS_TEST_API_KEY_FILE").is_some()
}

pub(super) enum Auth {
    Bearer(String),
    ApiKey(String),
}

impl Auth {
    pub(super) fn apply(
        &self,
        request: reqwest::blocking::RequestBuilder,
    ) -> reqwest::blocking::RequestBuilder {
        match self {
            Self::Bearer(token) => request.bearer_auth(token),
            Self::ApiKey(key) => request.header("apikey", key),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredTokens {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    expires_at: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

impl StoredTokens {
    fn from_response(res: TokenResponse, fallback_refresh: Option<String>, now: u64) -> Self {
        Self {
            access_token: res.access_token,
            refresh_token: res.refresh_token.filter(|t| !t.is_empty()).or(fallback_refresh),
            expires_at: now.saturating_add(res.expires_in.unwrap_or(3600)),
        }
    }

    fn is_fresh(&self, now: u64) -> bool {
        now.saturating_add(REFRESH_LEEWAY_SECS) < self.expires_at
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn keyring_error() -> String {
    "Could not access the system credential store for Nexus Mods".into()
}

fn credential() -> Result<keyring::Entry, String> {
    let id = client_id().ok_or("Raesir needs a registered Nexus Mods OAuth client ID")?;
    keyring::Entry::new(KEYRING_SERVICE, &format!("oauth:{id}")).map_err(|_| keyring_error())
}

fn load_tokens() -> Result<Option<StoredTokens>, String> {
    let raw = match credential()?.get_password() {
        Ok(raw) => raw,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(_) => return Err(keyring_error()),
    };
    match serde_json::from_str::<StoredTokens>(&raw) {
        Ok(tokens) if !tokens.access_token.is_empty() => Ok(Some(tokens)),
        _ => {
            sign_out()?;
            Ok(None)
        }
    }
}

fn save_tokens(tokens: &StoredTokens) -> Result<(), String> {
    let encoded = serde_json::to_string(tokens).map_err(|_| keyring_error())?;
    credential()?.set_password(&encoded).map_err(|_| keyring_error())
}

pub fn sign_out() -> Result<(), String> {
    match credential()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(keyring_error()),
    }
}

fn read_test_api_key() -> Result<String, String> {
    let path = std::env::var_os("RAESIR_NEXUS_TEST_API_KEY_FILE")
        .ok_or("No Nexus test key file is configured")?;
    let mut key = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(4097).read_to_string(&mut key))
        .map_err(|_| "Could not read the Nexus test key file")?;
    let key = key.trim();
    if key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("The Nexus test key file must contain a single API key".into());
    }
    Ok(key.to_owned())
}

fn post_token(
    form: &[(&str, &str)],
    fallback_refresh: Option<String>,
) -> Result<Option<StoredTokens>, String> {
    let client =
        crate::http::credentials().map_err(|_| "Could not prepare Nexus Mods sign-in request")?;
    let response = super::nexus::nexus_headers(client.post(TOKEN_URL))
        .timeout(REQUEST_TIMEOUT)
        .form(form)
        .send()
        .map_err(|_| "Could not reach Nexus Mods to complete sign-in")?;
    match response.status() {
        StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return Ok(None);
        }
        status if status.is_success() => {}
        _ => return Err("Nexus Mods could not complete sign-in. Try again.".into()),
    }
    let body: TokenResponse = response
        .json()
        .map_err(|_| "Nexus Mods returned an invalid sign-in token response")?;
    if body.access_token.is_empty() {
        return Err("Nexus Mods returned an empty sign-in token".into());
    }
    Ok(Some(StoredTokens::from_response(
        body,
        fallback_refresh,
        now_unix(),
    )))
}

fn refresh(id: &str, tokens: &StoredTokens) -> Result<Option<StoredTokens>, String> {
    let Some(refresh_token) = tokens.refresh_token.as_deref() else {
        return Ok(None);
    };
    let Some(updated) = post_token(
        &[
            ("grant_type", "refresh_token"),
            ("client_id", id),
            ("refresh_token", refresh_token),
        ],
        tokens.refresh_token.clone(),
    )?
    else {
        return Ok(None);
    };
    save_tokens(&updated)?;
    Ok(Some(updated))
}

fn fresh_tokens(id: &str) -> Result<Option<(StoredTokens, bool)>, String> {
    let Some(tokens) = load_tokens()? else {
        return Ok(None);
    };
    if tokens.is_fresh(now_unix()) {
        return Ok(Some((tokens, false)));
    }
    match refresh(id, &tokens)? {
        Some(updated) => Ok(Some((updated, true))),
        None => {
            sign_out()?;
            Ok(None)
        }
    }
}

pub fn current() -> Result<Option<String>, String> {
    if testing() && !configured() {
        return validate(&Auth::ApiKey(read_test_api_key()?))?
            .map(Some)
            .ok_or_else(|| "Nexus Mods rejected the test API key".into());
    }
    let Some(id) = client_id() else {
        return Ok(None);
    };
    let Some((tokens, refreshed)) = fresh_tokens(id)? else {
        return Ok(None);
    };
    if let Some(name) = validate(&Auth::Bearer(tokens.access_token.clone()))? {
        return Ok(Some(name));
    }
    if !refreshed
        && let Some(updated) = refresh(id, &tokens)?
        && let Some(name) = validate(&Auth::Bearer(updated.access_token))?
    {
        return Ok(Some(name));
    }
    sign_out()?;
    Ok(None)
}

pub(super) fn auth() -> Result<Auth, String> {
    if !configured() && testing() {
        return Ok(Auth::ApiKey(read_test_api_key()?));
    }
    let id = client_id().ok_or("Raesir needs a registered Nexus Mods OAuth client ID")?;
    let Some((tokens, _)) = fresh_tokens(id)? else {
        return Err("Sign in to Nexus Mods first".into());
    };
    Ok(Auth::Bearer(tokens.access_token))
}

fn validate(auth: &Auth) -> Result<Option<String>, String> {
    let client =
        crate::http::credentials().map_err(|_| "Could not prepare Nexus Mods validation")?;
    let response = auth
        .apply(super::nexus::nexus_headers(client.get(VALIDATE_URL)))
        .timeout(REQUEST_TIMEOUT)
        .send()
        .map_err(|_| "Could not reach Nexus Mods to verify your account")?;
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Ok(None),
        status if status.is_success() => {}
        _ => return Err("Nexus Mods could not verify your account. Try again.".into()),
    }
    #[derive(Deserialize)]
    struct Account {
        name: String,
    }
    response
        .json::<Account>()
        .map(|account| Some(account.name))
        .map_err(|_| "Nexus Mods returned an invalid account response".into())
}

fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub struct SignIn {
    listener: TcpListener,
    callback_path: String,
    client_id: String,
    redirect_uri: String,
    verifier: String,
    state: String,
    url: Url,
}

impl SignIn {
    pub fn start() -> Result<Self, String> {
        let id = client_id().ok_or("Raesir needs a registered Nexus Mods OAuth client ID")?;
        let mut redirect =
            Url::parse(redirect_uri()).map_err(|_| "Invalid Nexus Mods OAuth redirect URI")?;
        if redirect.scheme() != "http"
            || !matches!(redirect.host_str(), Some("127.0.0.1" | "localhost"))
            || !redirect.username().is_empty()
            || redirect.password().is_some()
        {
            return Err("Nexus Mods OAuth redirect URI must use loopback HTTP".into());
        }
        let port = redirect.port().unwrap_or(80);
        let callback_path = if redirect.path().is_empty() {
            "/".into()
        } else {
            redirect.path().to_owned()
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .map_err(|_| "Could not start the local Nexus Mods sign-in callback listener")?;
        listener
            .set_nonblocking(true)
            .map_err(|_| "Could not configure the local Nexus Mods sign-in listener")?;
        if port == 0 {
            let bound = listener
                .local_addr()
                .map_err(|_| "Could not inspect the local sign-in callback address")?
                .port();
            redirect
                .set_port(Some(bound))
                .map_err(|_| "Invalid Nexus Mods OAuth redirect URI")?;
        }
        let redirect_uri = redirect.to_string();
        let verifier = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let state = uuid::Uuid::new_v4().simple().to_string();
        let scope = option_env!("RAESIR_NEXUS_OAUTH_SCOPE").unwrap_or("");
        let mut url = Url::parse(AUTHORIZE_URL).expect("valid Nexus OAuth authorize URL");
        url.query_pairs_mut()
            .append_pair("client_id", id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("scope", scope)
            .append_pair("state", &state)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &pkce_challenge(&verifier));
        Ok(Self {
            listener,
            callback_path,
            client_id: id.to_owned(),
            redirect_uri,
            verifier,
            state,
            url,
        })
    }

    pub fn url(&self) -> &str {
        self.url.as_str()
    }

    pub fn finish(self, cancelled: impl Fn() -> bool) -> Result<String, String> {
        let code = wait_for_callback(
            &self.listener,
            &self.callback_path,
            &self.state,
            AUTH_TIMEOUT,
            &cancelled,
        )?;
        if cancelled() {
            return Err("Nexus Mods sign-in was cancelled".into());
        }
        let tokens = post_token(
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &self.client_id),
                ("redirect_uri", &self.redirect_uri),
                ("code", &code),
                ("code_verifier", &self.verifier),
            ],
            None,
        )?
        .ok_or("Nexus Mods rejected the sign-in exchange. Try again.")?;
        let name = validate(&Auth::Bearer(tokens.access_token.clone()))?
            .ok_or("Nexus Mods rejected the sign-in credentials")?;
        if cancelled() {
            return Err("Nexus Mods sign-in was cancelled".into());
        }
        save_tokens(&tokens)?;
        Ok(name)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Callback {
    Ignore,
    Code(String),
    Rejected(String),
}

fn parse_callback(request: &str, expected_path: &str, expected_state: &str) -> Callback {
    let mut parts = request.lines().next().unwrap_or_default().split_whitespace();
    let (Some("GET"), Some(target)) = (parts.next(), parts.next()) else {
        return Callback::Ignore;
    };
    let Ok(url) = Url::parse(&format!("http://127.0.0.1{target}")) else {
        return Callback::Ignore;
    };
    if !target.starts_with('/') || url.path() != expected_path {
        return Callback::Ignore;
    }
    let (mut code, mut state, mut error) = (None, None, false);
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" if !v.is_empty() => code = Some(v.into_owned()),
            "state" if !v.is_empty() => state = Some(v.into_owned()),
            "error" if !v.is_empty() => error = true,
            _ => {}
        }
    }
    if state.as_deref() != Some(expected_state) {
        return Callback::Rejected("Nexus Mods sign-in state check failed. Try again.".into());
    }
    if error {
        return Callback::Rejected("Nexus Mods declined sign-in. Try again.".into());
    }
    code.map(Callback::Code)
        .unwrap_or_else(|| Callback::Rejected("Nexus Mods did not return an auth code.".into()))
}

fn read_http(stream: &mut TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    let (mut buf, mut chunk) = (Vec::with_capacity(1024), [0u8; 1024]);
    while buf.len() < 8192 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n.min(8192 - buf.len())]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    std::str::from_utf8(&buf).ok().map(str::to_owned)
}

fn reply_http(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn wait_for_callback(
    listener: &TcpListener,
    expected_path: &str,
    expected_state: &str,
    timeout: Duration,
    cancelled: impl Fn() -> bool,
) -> Result<String, String> {
    let end = Instant::now() + timeout;
    while !cancelled() && Instant::now() < end {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let Some(req) = read_http(&mut stream) else {
                    continue;
                };
                match parse_callback(&req, expected_path, expected_state) {
                    Callback::Ignore => reply_http(&mut stream, "404 Not Found", "Not found"),
                    Callback::Code(code) => {
                        reply_http(
                            &mut stream,
                            "200 OK",
                            "<!doctype html><title>Raesir</title><p>Signed in to Nexus Mods. You can close this tab.</p>",
                        );
                        return Ok(code);
                    }
                    Callback::Rejected(msg) => {
                        reply_http(
                            &mut stream,
                            "400 Bad Request",
                            "<!doctype html><title>Raesir</title><p>Sign-in did not complete. Return to Raesir and try again.</p>",
                        );
                        return Err(msg);
                    }
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err("The local Nexus Mods sign-in listener stopped.".into()),
        }
    }
    Err(if cancelled() {
        "Nexus Mods sign-in was cancelled"
    } else {
        "Nexus Mods sign-in timed out. Try again."
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_callback_and_token_rotation() {
        // RFC 7636 S256 test vector.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        // Callback validation.
        assert_eq!(
            parse_callback("GET /favicon.ico HTTP/1.1\r\n\r\n", "/callback", "s"),
            Callback::Ignore
        );
        assert_eq!(
            parse_callback("GET /callback?code=c1&state=s HTTP/1.1\r\n\r\n", "/callback", "s"),
            Callback::Code("c1".into())
        );
        assert!(matches!(
            parse_callback("GET /callback?code=c1&state=bad HTTP/1.1\r\n\r\n", "/callback", "s"),
            Callback::Rejected(_)
        ));
        assert!(matches!(
            parse_callback(
                "GET /callback?error=denied&error_description=secret&state=s HTTP/1.1\r\n\r\n",
                "/callback",
                "s"
            ),
            Callback::Rejected(msg) if !msg.contains("secret") && !msg.contains("denied")
        ));
        // Token expiry leeway and refresh token preservation.
        let t1 = StoredTokens::from_response(
            TokenResponse { access_token: "a1".into(), refresh_token: Some("r1".into()), expires_in: Some(300) },
            None,
            1000,
        );
        assert!(t1.is_fresh(1239) && !t1.is_fresh(1240));
        let t2 = StoredTokens::from_response(
            TokenResponse { access_token: "a2".into(), refresh_token: None, expires_in: Some(300) },
            t1.refresh_token.clone(),
            1240,
        );
        assert_eq!(t2.refresh_token.as_deref(), Some("r1"));
    }

    #[test]
    fn loopback_callback_ignores_other_paths_and_returns_code() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            for (path, expected) in [("/favicon.ico", "HTTP/1.1 404"), ("/callback?code=ok&state=s1", "HTTP/1.1 200")] {
                let mut stream = TcpStream::connect(addr).unwrap();
                write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
                let mut reply = String::new();
                stream.read_to_string(&mut reply).unwrap();
                assert!(reply.starts_with(expected));
            }
        });
        assert_eq!(
            wait_for_callback(&listener, "/callback", "s1", Duration::from_secs(5), || false).unwrap(),
            "ok"
        );
        client.join().unwrap();
    }
}
