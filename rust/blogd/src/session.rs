use crate::util::{base64url_encode, constant_time_eq, now_ms};
use axum::extract::ConnectInfo;
use axum::extract::FromRequestParts;
use axum::http::{header, request::Parts, HeaderMap, HeaderValue};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

type HmacSha256 = Hmac<Sha256>;

pub const SESSION_COOKIE: &str = "writing_session";
pub const SESSION_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
pub const MAX_IMAGE_BYTES: usize = 3 * 1024 * 1024;
/// 3 MiB 图片 base64 后约 4 MiB，再加 JSON 元数据。
pub const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024 + 16 * 1024;

const SCRYPT_PREFIX: &str = "scrypt$";
const SCRYPT_MAXMEM: u64 = 128 * 1024 * 1024;

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 密码与会话配置。`WRITING_PASSWORD` 优先于 `WRITING_PASSWORD_HASH`，与 Node 一致。
#[derive(Clone, Debug)]
pub struct AuthConfig {
    pub password_hash: String,
    pub session_secret: String,
}

impl AuthConfig {
    pub fn from_values(
        password: Option<&str>,
        password_hash: Option<&str>,
        session_secret: Option<&str>,
    ) -> Self {
        let configured = match password {
            Some(value) if !value.is_empty() => sha256_hex(value.as_bytes()),
            _ => password_hash.unwrap_or_default().trim().to_string(),
        };
        let secret = match session_secret {
            Some(value) if !value.is_empty() => value.to_string(),
            _ => format!("firefly-writing-session:{configured}"),
        };
        Self {
            password_hash: configured,
            session_secret: secret,
        }
    }

    pub fn has_password(&self) -> bool {
        !self.password_hash.is_empty()
    }

    pub fn verify_password(&self, password: &str) -> bool {
        if password.is_empty() || self.password_hash.is_empty() {
            return false;
        }
        if self.password_hash.starts_with(SCRYPT_PREFIX) {
            verify_scrypt_hash(password, &self.password_hash)
        } else {
            verify_sha256_hex(password, &self.password_hash)
        }
    }

    pub fn sign_session(&self) -> String {
        self.sign_session_with_ttl(SESSION_TTL_MS)
    }

    pub fn sign_session_with_ttl(&self, ttl_ms: i64) -> String {
        let payload_json = serde_json::json!({ "exp": now_ms() + ttl_ms }).to_string();
        let payload = base64url_encode(payload_json.as_bytes());
        let mut mac = HmacSha256::new_from_slice(self.session_secret.as_bytes())
            .expect("HMAC accepts keys of any length");
        mac.update(payload.as_bytes());
        let signature = base64url_encode(&mac.finalize().into_bytes());
        format!("{payload}.{signature}")
    }

    pub fn verify_session(&self, token: &str) -> bool {
        if self.password_hash.is_empty() || token.is_empty() {
            return false;
        }
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() != 2 {
            return false;
        }
        let [payload, signature] = [parts[0], parts[1]];
        if !valid_token_part(payload) || !valid_token_part(signature) {
            return false;
        }
        let Ok(given) = URL_SAFE_NO_PAD.decode(signature) else {
            return false;
        };
        let mut mac = HmacSha256::new_from_slice(self.session_secret.as_bytes())
            .expect("HMAC accepts keys of any length");
        mac.update(payload.as_bytes());
        let expected = mac.finalize().into_bytes();
        if !constant_time_eq(&given, &expected) {
            return false;
        }
        let Ok(decoded) = URL_SAFE_NO_PAD.decode(payload) else {
            return false;
        };
        let Ok(data) = serde_json::from_slice::<serde_json::Value>(&decoded) else {
            return false;
        };
        let Some(exp) = data.get("exp").and_then(serde_json::Value::as_f64) else {
            return false;
        };
        exp.is_finite() && exp > now_ms() as f64
    }
}

fn valid_token_part(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
}

fn verify_sha256_hex(password: &str, expected_hex: &str) -> bool {
    let normalized = expected_hex.trim().to_ascii_lowercase();
    if normalized.len() != 64
        || !normalized
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        return false;
    }
    let given = sha256_hex(password.as_bytes());
    constant_time_eq(given.as_bytes(), normalized.as_bytes())
}

fn verify_scrypt_hash(password: &str, encoded: &str) -> bool {
    let parts: Vec<&str> = encoded.split('$').collect();
    if parts.len() != 6 || parts[0] != "scrypt" {
        return false;
    }
    let (Ok(n), Ok(r), Ok(p)) = (
        parts[1].parse::<u64>(),
        parts[2].parse::<u64>(),
        parts[3].parse::<u64>(),
    ) else {
        return false;
    };
    if !(1024..=1 << 20).contains(&n)
        || !n.is_power_of_two()
        || !(1..=32).contains(&r)
        || !(1..=16).contains(&p)
        || 128u64.saturating_mul(n).saturating_mul(r) > SCRYPT_MAXMEM
    {
        return false;
    }
    if !valid_token_part(parts[4]) || !valid_token_part(parts[5]) {
        return false;
    }
    let (Ok(salt), Ok(expected)) = (
        URL_SAFE_NO_PAD.decode(parts[4]),
        URL_SAFE_NO_PAD.decode(parts[5]),
    ) else {
        return false;
    };
    if salt.len() < 8 || !(16..=128).contains(&expected.len()) {
        return false;
    }
    let Ok(params) =
        scrypt::Params::new(n.trailing_zeros() as u8, r as u32, p as u32, expected.len())
    else {
        return false;
    };
    let mut derived = vec![0u8; expected.len()];
    if scrypt::scrypt(password.as_bytes(), &salt, &params, &mut derived).is_err() {
        return false;
    }
    constant_time_eq(&derived, &expected)
}

pub fn cookie_session(headers: &HeaderMap) -> Option<String> {
    for value in headers.get_all(header::COOKIE) {
        let Ok(cookie) = value.to_str() else {
            continue;
        };
        for part in cookie.split(';') {
            let part = part.trim();
            if let Some(token) = part.strip_prefix(&format!("{SESSION_COOKIE}=")) {
                return Some(token.to_string());
            }
        }
    }
    None
}

pub fn session_cookie(token: &str, secure: bool) -> String {
    let max_age = if token.is_empty() {
        0
    } else {
        SESSION_TTL_MS / 1000
    };
    format!(
        "{SESSION_COOKIE}={token}; Path=/api/writing/; HttpOnly; SameSite=Strict; Max-Age={max_age}{}",
        if secure { "; Secure" } else { "" }
    )
}

pub fn header_first(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(',').next().unwrap_or("").trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn request_is_https(headers: &HeaderMap) -> bool {
    header_first(headers, "x-forwarded-proto")
        .map(|value| value.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

/// 与 Node `new URL(req.url, proto://forwarded-host).origin` 对齐。
pub fn expected_origin(headers: &HeaderMap) -> String {
    let host = header_first(headers, "x-forwarded-host")
        .or_else(|| header_first(headers, "host"))
        .unwrap_or_else(|| "localhost".to_string());
    let proto = header_first(headers, "x-forwarded-proto").unwrap_or_else(|| "http".to_string());
    let raw = format!("{proto}://{host}");
    match url::Url::parse(&raw) {
        Ok(url) => url.origin().ascii_serialization(),
        Err(_) => raw,
    }
}

pub fn same_origin_ok(headers: &HeaderMap) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    if origin != expected_origin(headers) {
        return false;
    }
    !headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.eq_ignore_ascii_case("cross-site"))
        .unwrap_or(false)
}

#[derive(Clone, Debug, Default)]
pub struct ProxyConfig {
    pub trust_proxy_headers: bool,
    pub trust_cf_headers: bool,
    pub vercel: bool,
    pub cf_pages: bool,
}

fn valid_ip(value: &str) -> Option<String> {
    let trimmed = value.trim();
    trimmed.parse::<IpAddr>().ok().map(|_| trimmed.to_string())
}

/// 与 `login-limiter.mjs` 相同的可信头策略；只有显式开启时才读取代理头。
pub fn login_client(headers: &HeaderMap, proxy: &ProxyConfig, peer: Option<IpAddr>) -> String {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
    };
    if proxy.vercel {
        if let Some(ip) = valid_ip(header("x-vercel-forwarded-for")) {
            return ip;
        }
    }
    if proxy.cf_pages || proxy.trust_cf_headers {
        if let Some(ip) = valid_ip(header("cf-connecting-ip")) {
            return ip;
        }
    }
    if proxy.trust_proxy_headers {
        if let Some(ip) = valid_ip(header("x-real-ip")) {
            return ip;
        }
        for entry in header("x-forwarded-for").split(',').rev() {
            if let Some(ip) = valid_ip(entry) {
                return ip;
            }
        }
    }
    peer.map(|ip| ip.to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

pub fn is_direct_loopback(headers: &HeaderMap, peer: Option<IpAddr>) -> bool {
    let Some(peer) = peer else {
        return false;
    };
    let loopback = match peer {
        IpAddr::V4(ip) => ip.octets() == [127, 0, 0, 1],
        IpAddr::V6(ip) => {
            ip == std::net::Ipv6Addr::LOCALHOST
                || ip.to_ipv4_mapped() == Some(std::net::Ipv4Addr::new(127, 0, 0, 1))
        }
    };
    if !loopback {
        return false;
    }
    ["x-forwarded-for", "x-real-ip", "x-forwarded-host"]
        .iter()
        .all(|name| {
            headers
                .get(*name)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.is_empty())
                .unwrap_or(true)
        })
}

/// 对端地址提取器：真实服务器经 `into_make_service_with_connect_info` 注入；
/// oneshot 测试请求没有该扩展时返回 `None`（axum 0.8 不支持 `Option<ConnectInfo>`）。
#[derive(Clone, Copy, Debug)]
pub struct PeerAddr(pub Option<IpAddr>);

impl<S> FromRequestParts<S> for PeerAddr
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let address = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip());
        Ok(PeerAddr(address))
    }
}

/// 进程内登录限流：同一客户端 15 分钟 10 次，达到容量上限时失败关闭（不驱逐活跃桶）。
pub struct LoginLimiter {
    limit: u32,
    window: Duration,
    max_clients: usize,
    clients: HashMap<String, LoginState>,
}

struct LoginState {
    attempts: u32,
    expires: Instant,
}

impl Default for LoginLimiter {
    fn default() -> Self {
        Self::new(10, Duration::from_secs(15 * 60), 1000)
    }
}

impl LoginLimiter {
    pub fn new(limit: u32, window: Duration, max_clients: usize) -> Self {
        Self {
            limit,
            window,
            max_clients,
            clients: HashMap::new(),
        }
    }

    pub fn consume(&mut self, client: &str) -> Option<u64> {
        self.consume_at(client, Instant::now())
    }

    pub fn consume_at(&mut self, client: &str, now: Instant) -> Option<u64> {
        self.clients.retain(|_, state| state.expires > now);
        if !self.clients.contains_key(client) {
            if self.clients.len() >= self.max_clients {
                return Some(ceil_secs(self.window));
            }
            self.clients.insert(
                client.to_string(),
                LoginState {
                    attempts: 0,
                    expires: now + self.window,
                },
            );
        }
        let state = self.clients.get_mut(client).expect("state was inserted");
        if state.attempts >= self.limit {
            return Some(ceil_secs(state.expires.saturating_duration_since(now)));
        }
        state.attempts += 1;
        None
    }
}

fn ceil_secs(duration: Duration) -> u64 {
    ((duration.as_millis() as f64) / 1000.0).ceil().max(1.0) as u64
}

pub fn set_cookie_header(token: &str, secure: bool) -> HeaderValue {
    HeaderValue::from_str(&session_cookie(token, secure)).expect("session cookie is ASCII")
}

/// Node 测试向量：`scrypt$16384$8$1$...` 与 HS256 风格 Cookie 均由 Node 生成。
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const NODE_SCRYPT: &str =
        "scrypt$16384$8$1$dhkCrwYdWIctt90k7xw3bQ$rPH7mGS9U48FZwH5fEcFvNiCG5fKCsBxflXJv_mSXRU";
    const NODE_TOKEN: &str =
        "eyJleHAiOjQxMDI0NDQ4MDAwMDB9.jJ3UGgFBNdkKEb4cKaL5ra60YGuC_htnjeJXdCHLDxw";

    #[test]
    fn verifies_node_scrypt_hash_and_legacy_sha256() {
        let auth = AuthConfig::from_values(None, Some(NODE_SCRYPT), None);
        assert!(auth.verify_password("blogd-test-password"));
        assert!(!auth.verify_password("wrong-password"));
        let legacy = sha256_hex(b"legacy-password");
        let auth = AuthConfig::from_values(None, Some(&legacy), None);
        assert!(auth.verify_password("legacy-password"));
        assert!(!auth.verify_password("wrong"));
        assert!(!AuthConfig::from_values(None, None, None).verify_password("anything"));
        assert!(!auth.verify_password("legacy-password "));
        let bad = AuthConfig::from_values(None, Some(&format!("{NODE_SCRYPT}!")), None);
        assert!(!bad.verify_password("blogd-test-password"));
    }

    #[test]
    fn verifies_node_signed_session_and_rejects_tampering_and_expiry() {
        let auth = AuthConfig::from_values(
            None,
            Some("test-hash"),
            Some("firefly-writing-session:test-hash"),
        );
        assert!(auth.verify_session(NODE_TOKEN));
        assert!(!auth.verify_session(&format!("{NODE_TOKEN}.extra")));
        assert!(!auth.verify_session(&format!("{}!", &NODE_TOKEN[..NODE_TOKEN.len() - 1])));
        let expired = auth.sign_session_with_ttl(-1);
        assert!(!auth.verify_session(&expired));
        let valid = auth.sign_session();
        assert!(auth.verify_session(&valid));
        assert!(!AuthConfig::from_values(None, None, None).verify_session(&valid));
    }

    #[test]
    fn cookie_attributes_and_origin_checks_match_node() {
        let secure = session_cookie("token", true);
        assert!(secure.contains("HttpOnly"));
        assert!(secure.contains("Secure"));
        assert!(secure.contains("SameSite=Strict"));
        assert!(secure.contains("Path=/api/writing/"));
        assert!(session_cookie("", false).contains("Max-Age=0"));
        let mut headers = HeaderMap::new();
        headers.insert("host", HeaderValue::from_static("admin.example.test"));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://admin.example.test"),
        );
        assert!(same_origin_ok(&headers));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.test"),
        );
        assert!(!same_origin_ok(&headers));
        headers.remove(header::ORIGIN);
        assert!(!same_origin_ok(&headers));
    }

    #[test]
    fn login_limiter_retains_history_and_fails_closed_at_capacity() {
        let mut limiter = LoginLimiter::new(3, Duration::from_secs(15), 2);
        let now = Instant::now();
        for _ in 0..3 {
            assert_eq!(limiter.consume_at("one", now), None);
        }
        assert_eq!(limiter.consume_at("one", now), Some(15));
        assert_eq!(limiter.consume_at("two", now), None);
        assert_eq!(limiter.consume_at("three", now), Some(15));
        assert_eq!(
            limiter.consume_at("one", now + Duration::from_millis(15001)),
            None
        );
    }

    #[test]
    fn client_ip_only_trusts_proxy_headers_when_enabled() {
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", HeaderValue::from_static("203.0.113.10"));
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.1, 203.0.113.11"),
        );
        headers.insert("cf-connecting-ip", HeaderValue::from_static("192.0.2.55"));
        let peer = Some("127.0.0.1".parse().unwrap());
        assert_eq!(
            login_client(&headers, &ProxyConfig::default(), peer),
            "127.0.0.1"
        );
        let trust = ProxyConfig {
            trust_proxy_headers: true,
            ..Default::default()
        };
        assert_eq!(login_client(&headers, &trust, peer), "203.0.113.10");
        let cf = ProxyConfig {
            trust_cf_headers: true,
            ..Default::default()
        };
        assert_eq!(login_client(&headers, &cf, peer), "192.0.2.55");
    }

    #[test]
    fn cookie_session_reads_only_the_named_cookie() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; writing_session=abc.def; b=2"),
        );
        assert_eq!(cookie_session(&headers).as_deref(), Some("abc.def"));
        headers.insert(header::COOKIE, HeaderValue::from_static("other=1"));
        assert_eq!(cookie_session(&headers), None);
    }
}
