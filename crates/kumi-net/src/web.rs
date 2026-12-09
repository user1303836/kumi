//! Kumi's way onto the web: http and https only, and only to public addresses. A name is checked
//! before anything is sent, and again on every address it resolves to as the connection is made, so
//! a page can't point Kumi at this computer or a private network, not by a redirect either. Bodies
//! are capped, and what comes back is untrusted: the tools that read it say so.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use async_trait::async_trait;
use encoding_rs::{Encoding, UTF_8};
use futures::future::BoxFuture;
use futures::StreamExt;
use kumi_common::abort::{Aborted, Signal};
use kumi_common::js::{number, string};
use kumi_common::time::now_ms;
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, ACCEPT_ENCODING, ACCEPT_LANGUAGE, CONTENT_TYPE, LOCATION, USER_AGENT};
use serde_json::Value;
use url::Url;

use kumi_types::errors::RuntimeError;
use kumi_types::version::kumi;

/// What kind of trouble a web error is, for trying elsewhere: none of it is shown as is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WebTrouble {
    /// The service has had too many requests from here (or used up what it gives free).
    pub busy: bool,
    /// How long it asked Kumi to wait, when it said.
    pub retry_after_ms: Option<f64>,
    /// Nothing answered: no connection, no name, no answer in time.
    pub unreachable: bool,
}

impl WebTrouble {
    pub const BUSY: WebTrouble = WebTrouble { busy: true, retry_after_ms: None, unreachable: false };
    pub const UNREACHABLE: WebTrouble = WebTrouble { busy: false, retry_after_ms: None, unreachable: true };
}

/// Something Kumi couldn't read, said so the model and the producer can act on it.
#[derive(Debug, Clone, PartialEq)]
pub struct WebError {
    pub message: String,
    pub status: Option<u16>,
    pub trouble: WebTrouble,
}

impl WebError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), status: None, trouble: WebTrouble::default() }
    }

    pub fn with_status(message: impl Into<String>, status: u16) -> Self {
        Self { message: message.into(), status: Some(status), trouble: WebTrouble::default() }
    }

    pub fn with_trouble(message: impl Into<String>, status: Option<u16>, trouble: WebTrouble) -> Self {
        Self { message: message.into(), status, trouble }
    }
}

impl fmt::Display for WebError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for WebError {}

/// What a web function throws: a `WebError`, or the abort `signal.throwIfAborted()` throws, which
/// isn't the page's failure (`error instanceof WebError` is false for it).
#[derive(Debug, Clone, PartialEq)]
pub enum WebFailure {
    Web(WebError),
    Aborted,
}

impl WebFailure {
    /// `error.message`.
    pub fn message(&self) -> String {
        match self {
            Self::Web(error) => error.message.clone(),
            Self::Aborted => Aborted.to_string(),
        }
    }

    /// `error instanceof WebError ? error : undefined`.
    pub fn web(&self) -> Option<&WebError> {
        match self {
            Self::Web(error) => Some(error),
            Self::Aborted => None,
        }
    }
}

impl fmt::Display for WebFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for WebFailure {}

impl From<WebError> for WebFailure {
    fn from(error: WebError) -> Self {
        Self::Web(error)
    }
}

impl From<Aborted> for WebFailure {
    fn from(_: Aborted) -> Self {
        Self::Aborted
    }
}

impl From<WebFailure> for RuntimeError {
    fn from(failure: WebFailure) -> Self {
        match failure {
            WebFailure::Web(error) => RuntimeError::Plain(error.message),
            WebFailure::Aborted => RuntimeError::Aborted,
        }
    }
}

/// How a service says it has had too many requests: by status, or in words.
static BUSY_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)rate.?limit|too many requests|quota|slow down|out of credits|(?-u:\b)credits(?-u:\b)|(?-u:\b)429(?-u:\b)")
        .expect("regex")
});

/// `Date.parse(text)` for the dates a Retry-After carries: an HTTP date (RFC 2822), an ISO date-time, or a date.
fn date_parse(text: &str) -> Option<f64> {
    let text = string::trim(text);
    if let Ok(date) = chrono::DateTime::parse_from_rfc2822(text) {
        return Some(date.timestamp_millis() as f64);
    }
    if let Ok(date) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(date.timestamp_millis() as f64);
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Some(date.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis() as f64);
    }
    None
}

/// How long a service asked to be left alone: its Retry-After (seconds or a date), or a field in its answer.
pub fn retry_after(headers: &BTreeMap<String, String>, body: Option<&Value>, now: Option<f64>) -> Option<f64> {
    let now = now.unwrap_or_else(|| now_ms() as f64);
    if let Some(value) = headers.get("retry-after").filter(|value| !value.is_empty()) {
        let trimmed = string::trim(value);
        if !trimmed.is_empty() && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
            return Some(trimmed.parse::<f64>().unwrap_or(f64::INFINITY) * 1000.0);
        }
        if let Some(at) = date_parse(value) {
            return Some((at - now).max(0.0));
        }
    }
    let field = body
        .and_then(Value::as_object)
        .and_then(|body| body.get("retry_after_seconds").filter(|v| !v.is_null()).or_else(|| body.get("retry_after")));
    match field.and_then(Value::as_f64) {
        Some(seconds) if seconds.is_finite() && seconds >= 0.0 => Some(seconds * 1000.0),
        _ => None,
    }
}

/// A service's answer that isn't what was asked for, as a WebError that says whether it's busy.
pub fn service_trouble(service: &str, response: &WebResponse) -> WebError {
    let text = String::from_utf8_lossy(&response.body[..response.body.len().min(4096)]).into_owned();
    let body: Option<Value> = serde_json::from_str(&text).ok();
    if response.status == 429 || (response.status >= 400 && BUSY_WORDS.is_match(&text)) {
        let wait = retry_after(&response.headers, body.as_ref(), None);
        return WebError::with_trouble(
            format!("{service} has had too many requests from here for now."),
            Some(response.status),
            WebTrouble { busy: true, retry_after_ms: wait, unreachable: false },
        );
    }
    WebError::with_trouble(
        format!("{service} answered {}{}.", response.status, if response.status >= 500 { " (its server had trouble)" } else { "" }),
        Some(response.status),
        if response.status >= 500 { WebTrouble::UNREACHABLE } else { WebTrouble::default() },
    )
}

/// Whether a service's own words say it has had too many requests.
pub fn busy_words(text: &str) -> bool {
    BUSY_WORDS.is_match(text)
}

/// Sites answer a browser; Kumi says who it is too.
pub static WEB_USER_AGENT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Kumi/{}",
        kumi()
    )
});

const MAX_REDIRECTS: u32 = 5;
const TIMEOUT_MS: u64 = 20_000;
pub const MAX_BYTES: usize = 5 * 1024 * 1024;

const PRIVATE_V4: [(Ipv4Addr, u32); 15] = [
    (Ipv4Addr::new(0, 0, 0, 0), 8),
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 0, 0, 0), 24),
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    (Ipv4Addr::new(192, 88, 99, 0), 24),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    (Ipv4Addr::new(240, 0, 0, 0), 4),
];
// ::/96 holds :: and ::1; ::ffff:0:0:0/96 is SIIT IPv4-translated (RFC 2765); IPv4-mapped (::ffff:0:0/96) and
// well-known NAT64 (64:ff9b::/96) are checked by their embedded IPv4 address in `blocked`.
const PRIVATE_V6: [(Ipv6Addr, u32); 11] = [
    (Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0), 96),
    (Ipv6Addr::new(0, 0, 0, 0, 0xffff, 0, 0, 0), 96),
    (Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0), 64),
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
    (Ipv6Addr::new(0x64, 0xff9b, 1, 0, 0, 0, 0, 0), 48),
    (Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),
    (Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10),
    (Ipv6Addr::new(0xfec0, 0, 0, 0, 0, 0, 0, 0), 10),
    (Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0), 8),
];

fn in_v4(address: Ipv4Addr, net: Ipv4Addr, prefix: u32) -> bool {
    (u32::from(address) ^ u32::from(net)).checked_shr(32 - prefix).unwrap_or(0) == 0
}

fn in_v6(address: Ipv6Addr, net: Ipv6Addr, prefix: u32) -> bool {
    (u128::from(address) ^ u128::from(net)).checked_shr(128 - prefix).unwrap_or(0) == 0
}

/// The embedded IPv4 address of a well-known NAT64 address (`64:ff9b::/96`, RFC 6052).
fn nat64_ipv4(address: Ipv6Addr) -> Option<Ipv4Addr> {
    let [a, b, c, d, e, f, hi, lo] = address.segments();
    if [a, b, c, d, e, f] == [0x0064, 0xff9b, 0, 0, 0, 0] {
        Some(Ipv4Addr::from(((hi as u32) << 16) | (lo as u32)))
    } else {
        None
    }
}

/// Whether `address` falls in a non-public range: checks IPv4-mapped (`::ffff:0:0/96`) and well-known NAT64
/// (`64:ff9b::/96`) addresses against the IPv4 rules too.
fn blocked(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            PRIVATE_V4.iter().any(|&(net, prefix)| in_v4(v4, net, prefix))
                || PRIVATE_V6.iter().any(|&(net, prefix)| in_v6(v4.to_ipv6_mapped(), net, prefix))
        }
        IpAddr::V6(v6) => {
            PRIVATE_V6.iter().any(|&(net, prefix)| in_v6(v6, net, prefix))
                || v6.to_ipv4_mapped().is_some_and(|v4| PRIVATE_V4.iter().any(|&(net, prefix)| in_v4(v4, net, prefix)))
                || nat64_ipv4(v6).is_some_and(|v4| PRIVATE_V4.iter().any(|&(net, prefix)| in_v4(v4, net, prefix)))
        }
    }
}

/// `address.replace(/^\[|\]$/g, "")`.
fn unbracketed(address: &str) -> &str {
    let address = address.strip_prefix('[').unwrap_or(address);
    address.strip_suffix(']').unwrap_or(address)
}

/// `address.replace(/%.*$/, "")`: the address without its zone.
fn unzoned(address: &str) -> &str {
    address.split('%').next().unwrap_or(address)
}

/// `isIP(text)`: 4, 6 or 0.
fn is_ip(text: &str) -> u8 {
    if text.parse::<Ipv4Addr>().is_ok() {
        4
    } else if text.parse::<Ipv6Addr>().is_ok() {
        6
    } else {
        0
    }
}

/// Whether an IP address is this computer, a private network, or otherwise not somewhere public.
pub fn private_address(address: &str) -> bool {
    let bare = unzoned(unbracketed(address));
    match bare.parse::<IpAddr>() {
        Ok(ip) => blocked(ip),
        Err(_) => true,
    }
}

/// Whether a host name is somewhere public by its name alone (an IP address, by `allow`).
pub fn public_host(hostname: &str, allow: Option<&dyn Fn(&str) -> bool>) -> bool {
    let lowered = hostname.to_lowercase();
    let host = unbracketed(&lowered);
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return false;
    }
    if is_ip(unzoned(host)) != 0 {
        return match allow {
            Some(allow) => allow(host),
            None => !private_address(host),
        };
    }
    if host == "localhost"
        || [".localhost", ".local", ".internal", ".lan", ".home.arpa"].iter().any(|suffix| host.ends_with(suffix))
        || !host.contains('.')
    {
        return false;
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    #[default]
    Get,
    Post,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

#[derive(Clone, Default)]
pub struct WebRequest {
    pub method: Method,
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
    pub signal: Option<Signal>,
    /// The most read; the rest isn't (truncated).
    pub max_bytes: Option<usize>,
    pub timeout_ms: Option<u64>,
    /// Whether to read a body of this type at all: a PDF, say, is handed on by its address.
    pub wants: Option<Rc<dyn Fn(&str) -> bool>>,
}

impl fmt::Debug for WebRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebRequest")
            .field("method", &self.method)
            .field("headers", &self.headers)
            .field("body", &self.body)
            .field("max_bytes", &self.max_bytes)
            .field("timeout_ms", &self.timeout_ms)
            .field("wants", &self.wants.as_ref().map(|_| "fn"))
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebResponse {
    /// Where it came from in the end, after redirects.
    pub url: String,
    pub status: u16,
    /// Header names in lower case; repeated ones joined with ", " (a first-wins few, as Node keeps them).
    pub headers: BTreeMap<String, String>,
    /// Its media type, lower case, without parameters ("text/html").
    pub content_type: String,
    /// The charset its Content-Type names, if any.
    pub charset: Option<String>,
    pub body: Vec<u8>,
    /// The body was longer than maxBytes.
    pub truncated: bool,
    /// `wants` turned the body down, so none was read.
    pub skipped: bool,
}

#[async_trait(?Send)]
pub trait WebClient {
    async fn fetch(&self, url: &str, request: WebRequest) -> Result<WebResponse, WebFailure>;
}

/// Which addresses Kumi may connect to: public ones only, except in tests.
pub type Allow = Arc<dyn Fn(&str) -> bool + Send + Sync>;
/// How names become addresses (the system's, by default): all of a name's addresses, any family.
pub type Lookup = Arc<dyn Fn(String) -> BoxFuture<'static, std::io::Result<Vec<IpAddr>>> + Send + Sync>;

#[derive(Clone, Default)]
pub struct WebClientOptions {
    /// How names become addresses (the system's, by default).
    pub lookup: Option<Lookup>,
    /// Which addresses Kumi may connect to: public ones only, except in tests.
    pub allow: Option<Allow>,
}

/// A key's random part: 16 or more letters and digits in a row, with both in it (a slug's words aren't).
const RANDOM: &str = "(?=[A-Za-z_]*[0-9])(?=[0-9_]*[A-Za-z])[A-Za-z0-9_]{16,}";
/// Keys and tokens as services issue them, each with a digit in it as real ones have. A key starts
/// the address's part it's in: "casio-sk-1-sampler" or "boss-fc-300" is a page.
static KEY_SHAPES: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    let shapes = [
        format!("sk-(?:[A-Za-z0-9]+-){{0,3}}{RANDOM}"),
        "(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{10,}".to_string(),
        "gh[pousr]_[A-Za-z0-9]{20,}".to_string(),
        "github_pat_[A-Za-z0-9_]{20,}".to_string(),
        "glpat-[A-Za-z0-9_-]{20,}".to_string(),
        "xox[abprs]-[A-Za-z0-9-]{10,}".to_string(),
        "xapp-[0-9]+-[A-Za-z0-9-]{10,}".to_string(),
        "AIza[A-Za-z0-9_-]{30,}".to_string(),
        "AKIA[A-Z0-9]{16}".to_string(),
        "ya29\\.[A-Za-z0-9_-]{20,}".to_string(),
        "(?:hf|r8|npm|gsk|exa|fal)_[A-Za-z0-9]{20,}".to_string(),
        format!("(?:tvly|pplx|pypi|fc)-(?:[A-Za-z0-9]+-){{0,2}}{RANDOM}"),
        "SG\\.[A-Za-z0-9_-]{16,}\\.[A-Za-z0-9_-]{16,}".to_string(),
        "eyJ[A-Za-z0-9_-]{10,}\\.eyJ[A-Za-z0-9_-]{10,}\\.[A-Za-z0-9_-]{10,}".to_string(),
    ];
    fancy_regex::Regex::new(&format!("(?:^|[^A-Za-z0-9_.-])(?=[A-Za-z0-9._-]*[0-9])(?:{})", shapes.join("|"))).expect("regex")
});
/// A key passed by name in a query: ?api_key=…, &access_token=….
static NAMED_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[?&#;](?:api[_-]?key|apikey|access[_-]?token|auth[_-]?token|private[_-]?token|client[_-]?secret|secret|password|passwd)=[^&#]{8,}")
        .expect("regex")
});

/// `decodeURIComponent(text)`: None where it would throw (a percent sign without two hex digits, or bytes that aren't UTF-8).
pub(crate) fn decode_uri_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes.get(at + 1..at + 3)?;
            let byte = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether an address carries what looks like a key or token, as written or percent-decoded.
pub fn carries_key(address: &str) -> bool {
    let decoded = decode_uri_component(address).unwrap_or_else(|| address.to_string());
    [address, decoded.as_str()].iter().any(|form| KEY_SHAPES.is_match(form).unwrap_or(false) || NAMED_KEY.is_match(form))
}

/// An address Kumi may read: http(s), no credentials in it, and public by name.
pub fn checked_url(value: &str, allow: Option<&dyn Fn(&str) -> bool>) -> Result<Url, WebError> {
    let url = Url::parse(value).map_err(|_| WebError::new(format!("That isn't a web address: {}", string::head(value, 200))))?;
    if url.scheme() != "https" && url.scheme() != "http" {
        return Err(WebError::new(format!("Kumi reads http and https addresses, not {}.", url.scheme())));
    }
    if !url.username().is_empty() || url.password().is_some_and(|password| !password.is_empty()) {
        return Err(WebError::new("Kumi doesn't send names or passwords inside an address."));
    }
    let hostname = url.host_str().unwrap_or("");
    if !public_host(hostname, allow) {
        return Err(WebError::new(format!("Kumi reads only public web addresses, not this computer or a private network ({hostname}).")));
    }
    Ok(url)
}

/// A name the guarded lookup refused (the TypeScript's `EKUMIPRIVATE`).
#[derive(Debug)]
struct PrivateName(String);

impl fmt::Display for PrivateName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PrivateName {}

/// A name the system couldn't resolve (`ENOTFOUND`, `EAI_AGAIN`).
#[derive(Debug)]
struct LookupFailed(std::io::Error);

impl fmt::Display for LookupFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for LookupFailed {}

/// The system's lookup, refusing a name any of whose addresses isn't public.
struct GuardedLookup {
    resolve: Lookup,
    allow: Allow,
}

impl reqwest::dns::Resolve for GuardedLookup {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let hostname = name.as_str().to_string();
        let resolve = Arc::clone(&self.resolve);
        let allow = Arc::clone(&self.allow);
        Box::pin(async move {
            let list = match (resolve)(hostname.clone()).await {
                Ok(list) => list,
                Err(error) => return Err(Box::new(LookupFailed(error)) as Box<dyn std::error::Error + Send + Sync>),
            };
            if list.is_empty() || list.iter().any(|address| !allow(&address.to_string())) {
                return Err(Box::new(PrivateName(format!(
                    "Kumi reads only public web addresses, and {hostname} is on this computer or a private network."
                ))) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(list.into_iter().map(|address| SocketAddr::new(address, 0))) as reqwest::dns::Addrs)
        })
    }
}

fn status_word(status: u16) -> Option<&'static str> {
    Some(match status {
        401 => "it needs a sign-in",
        403 => "it refused Kumi",
        404 => "there's nothing at that address",
        410 => "it's gone",
        429 => "it's had too many requests; try again in a while",
        451 => "it's unavailable here",
        _ => return None,
    })
}

/// The system's language, as `Intl.DateTimeFormat().resolvedOptions().locale` named it (from LC_ALL,
/// LC_MESSAGES or LANG; "en-US" when none says).
fn locale() -> String {
    let tag = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|value| value.split(['.', '@']).next().unwrap_or("").replace('_', "-"))
        .find(|value| !value.is_empty() && value != "C" && value != "POSIX")
        .unwrap_or_else(|| "en-US".to_string());
    let base = tag.split('-').next().unwrap_or("");
    if !base.is_empty() && base != tag {
        format!("{tag},{base};q=0.9,*;q=0.5")
    } else {
        format!("{tag},*;q=0.5")
    }
}

/// Why one hop failed, before it's told in Kumi's words.
enum Hop {
    Web(WebError),
    Transport(reqwest::Error),
    Other(String),
}

struct NetClient {
    http: reqwest::Client,
    allow: Allow,
    language: String,
}

static CHARSET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)charset\s*=\s*"?([A-Za-z0-9_.:-]+)"#).expect("regex"));

/// Header values as Node gives them: each byte a character.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| byte as char).collect()
}

/// Node discards repeats of these headers (the first wins); the rest it joins with ", ".
const FIRST_WINS: [&str; 19] = [
    "age",
    "authorization",
    "content-length",
    "content-type",
    "etag",
    "expires",
    "from",
    "host",
    "if-modified-since",
    "if-unmodified-since",
    "last-modified",
    "location",
    "max-forwards",
    "proxy-authorization",
    "referer",
    "retry-after",
    "server",
    "user-agent",
    "set-cookie",
];

fn headers_map(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in headers {
        let name = name.as_str();
        let value = latin1(value.as_bytes());
        match map.get_mut(name) {
            None => {
                map.insert(name.to_string(), value);
            }
            Some(kept) if !FIRST_WINS.contains(&name) => {
                kept.push_str(", ");
                kept.push_str(&value);
            }
            Some(_) => {}
        }
    }
    map
}

/// Request headers carrying credentials that must not cross origins or downgrade from https to http on redirect.
const SENSITIVE_HEADERS: [&str; 3] = ["authorization", "proxy-authorization", "cookie"];

fn same_origin(from: &Url, to: &Url) -> bool {
    from.scheme() == to.scheme()
        && from.host().is_some()
        && from.host() == to.host()
        && from.port_or_known_default() == to.port_or_known_default()
}

fn strip_sensitive_headers(headers: &mut BTreeMap<String, String>) {
    headers.retain(|name, _| !SENSITIVE_HEADERS.iter().any(|sensitive| name.eq_ignore_ascii_case(sensitive)));
}

impl NetClient {
    async fn once(&self, url: &Url, request: &WebRequest, method: Method, payload: Option<&str>) -> Result<reqwest::Response, Hop> {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_str(&WEB_USER_AGENT).expect("a header value"));
        headers
            .insert(ACCEPT, HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,text/plain;q=0.8,*/*;q=0.7"));
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_str(&self.language).map_err(|error| Hop::Other(error.to_string()))?);
        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip, deflate, br"));
        for (name, value) in &request.headers {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|error| Hop::Other(error.to_string()))?;
            let value = HeaderValue::from_str(value).map_err(|error| Hop::Other(error.to_string()))?;
            headers.insert(name, value);
        }
        let method = match method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
        };
        let mut builder = self.http.request(method, url.clone()).headers(headers);
        if let Some(body) = payload {
            builder = builder.body(body.to_string());
        }
        builder.send().await.map_err(Hop::Transport)
    }

    async fn body(response: reqwest::Response, max_bytes: usize) -> Result<(Vec<u8>, bool), Hop> {
        let mut stream = response.bytes_stream();
        let mut body: Vec<u8> = Vec::new();
        let mut truncated = false;
        while let Some(chunk) = stream.next().await {
            let piece = chunk.map_err(Hop::Transport)?;
            if body.len() + piece.len() > max_bytes {
                let room = max_bytes - body.len();
                body.extend_from_slice(&piece[..room]);
                truncated = true;
                break;
            }
            body.extend_from_slice(&piece);
        }
        Ok((body, truncated))
    }

    /// The hops of one fetch; `current` is the address being read, for the error's words.
    async fn hops(&self, current: Rc<RefCell<Url>>, mut request: WebRequest, max_bytes: usize) -> Result<WebResponse, Hop> {
        let mut method = request.method;
        let mut payload = request.body.clone();
        let mut hop = 0;
        loop {
            let url = current.borrow().clone();
            let response = self.once(&url, &request, method, payload.as_deref()).await?;
            let status = response.status().as_u16();
            let location = response.headers().get(LOCATION).map(|value| latin1(value.as_bytes())).filter(|value| !value.is_empty());
            if let Some(location) = location.filter(|_| [301, 302, 303, 307, 308].contains(&status)) {
                drop(response);
                if hop >= MAX_REDIRECTS {
                    return Err(Hop::Web(WebError::new(format!("{} sent Kumi through too many redirects.", url.host_str().unwrap_or("")))));
                }
                let next = url.join(&location).map_err(|_| Hop::Other("Invalid URL".to_string()))?;
                let next = checked_url(next.as_str(), Some(&*self.allow)).map_err(Hop::Web)?;
                if !same_origin(&url, &next) {
                    strip_sensitive_headers(&mut request.headers);
                }
                *current.borrow_mut() = next;
                // As browsers do: a 303, or a 301/302 after a POST, fetches the new address plainly.
                if status == 303 || ((status == 301 || status == 302) && method == Method::Post) {
                    method = Method::Get;
                    payload = None;
                }
                hop += 1;
                continue;
            }
            let kind = response.headers().get(CONTENT_TYPE).map(|value| latin1(value.as_bytes())).unwrap_or_default();
            let content_type = string::trim(kind.split(';').next().unwrap_or("")).to_lowercase();
            let charset = CHARSET.captures(&kind).map(|found| found[1].to_string());
            let headers = headers_map(response.headers());
            if let Some(wants) = &request.wants {
                if !wants(&content_type) {
                    drop(response);
                    return Ok(WebResponse {
                        url: url.to_string(),
                        status,
                        headers,
                        content_type,
                        charset,
                        body: Vec::new(),
                        truncated: false,
                        skipped: true,
                    });
                }
            }
            let (body, truncated) = Self::body(response, max_bytes).await?;
            return Ok(WebResponse { url: url.to_string(), status, headers, content_type, charset, body, truncated, skipped: false });
        }
    }

    /// A transport failure in Kumi's words, by what the error chain says went wrong.
    fn transport_error(host: &str, error: &reqwest::Error) -> WebError {
        let mut deepest: String = error.to_string();
        let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
        while let Some(current) = source {
            if let Some(private) = current.downcast_ref::<PrivateName>() {
                return WebError::new(private.0.clone());
            }
            if current.downcast_ref::<LookupFailed>().is_some() {
                return unreachable(format!("Kumi couldn't find {host}: check the address, or the internet connection."));
            }
            if let Some(io) = current.downcast_ref::<std::io::Error>() {
                let code = match io.kind() {
                    std::io::ErrorKind::ConnectionRefused => Some("ECONNREFUSED"),
                    std::io::ErrorKind::ConnectionReset => Some("ECONNRESET"),
                    std::io::ErrorKind::BrokenPipe => Some("EPIPE"),
                    _ => None,
                };
                if let Some(code) = code {
                    return unreachable(format!("{host} wouldn't connect ({code})."));
                }
                if let Some(inner) = io.get_ref() {
                    if let Some(tls) = tls_code(&inner.to_string()) {
                        return WebError::new(format!("{host}'s secure connection didn't check out ({tls}), so Kumi didn't read it."));
                    }
                }
            }
            let text = current.to_string();
            if text == "connection closed before message completed" {
                return unreachable(format!("{host} wouldn't connect (ECONNRESET)."));
            }
            if let Some(tls) = tls_code(&text) {
                return WebError::new(format!("{host}'s secure connection didn't check out ({tls}), so Kumi didn't read it."));
            }
            deepest = text;
            source = current.source();
        }
        WebError::new(format!("Kumi couldn't read {host}: {}.", string::head(&deepest, 160)))
    }
}

/// A TLS failure's code, as Node named them, from what the TLS library says.
fn tls_code(text: &str) -> Option<String> {
    let detail = text.strip_prefix("invalid peer certificate: ")?;
    Some(
        match detail.split(['(', ' ']).next().unwrap_or(detail) {
            "Expired" => "CERT_HAS_EXPIRED",
            "NotValidYet" => "CERT_NOT_YET_VALID",
            "NotValidForName" | "NotValidForNameContext" => "ERR_TLS_CERT_ALTNAME_INVALID",
            "UnknownIssuer" => "UNABLE_TO_GET_ISSUER_CERT_LOCALLY",
            "Revoked" => "CERT_REVOKED",
            other => return Some(format!("ERR_TLS_CERT_{}", other.to_uppercase())),
        }
        .to_string(),
    )
}

#[async_trait(?Send)]
impl WebClient for NetClient {
    async fn fetch(&self, address: &str, request: WebRequest) -> Result<WebResponse, WebFailure> {
        let timeout_ms = request.timeout_ms.unwrap_or(TIMEOUT_MS);
        let max_bytes = request.max_bytes.unwrap_or(MAX_BYTES);
        let signal = request.signal.clone();
        let url = Rc::new(RefCell::new(checked_url(address, Some(&*self.allow))?));
        let work = self.hops(Rc::clone(&url), request, max_bytes);
        tokio::pin!(work);
        let timeout = tokio::time::sleep(Duration::from_millis(timeout_ms));
        tokio::pin!(timeout);
        let stopped = async {
            match &signal {
                Some(signal) => signal.cancelled().await,
                None => std::future::pending().await,
            }
        };
        let failed = tokio::select! {
            outcome = &mut work => match outcome {
                Ok(response) => return Ok(response),
                Err(hop) => Some(hop),
            },
            _ = &mut timeout => None,
            _ = stopped => return Err(WebFailure::Aborted),
        };
        if signal.as_ref().is_some_and(Signal::is_cancelled) {
            return Err(WebFailure::Aborted);
        }
        let host = url.borrow().host_str().unwrap_or("").to_string();
        Err(WebFailure::Web(match failed {
            None => unreachable(format!(
                "{host} didn't answer within {} seconds.",
                number::to_string(number::round(timeout_ms as f64 / 1000.0))
            )),
            Some(Hop::Web(error)) => error,
            Some(Hop::Transport(error)) => Self::transport_error(&host, &error),
            Some(Hop::Other(message)) => WebError::new(format!("Kumi couldn't read {host}: {}.", string::head(&message, 160))),
        }))
    }
}

/// An address that couldn't be reached, in `words`. When this computer goes out through a proxy (one set, or one an
/// auto-config file finds), they say the web tool doesn't: it checks each address is public, and a proxy would look the
/// name up again (`net::direct`).
fn unreachable(words: String) -> WebError {
    let settings = crate::proxy::current();
    let through = settings.https.is_some() || settings.auto_config;
    let words = if through { format!("{words} Kumi reads the web directly, never through a proxy.") } else { words };
    WebError::with_trouble(words, None, WebTrouble::UNREACHABLE)
}

/// Only public addresses, unless a test allows others.
fn public_only() -> Allow {
    Arc::new(|address: &str| !private_address(address))
}

/// The system's lookup, unless a test gives another.
fn system_lookup() -> Lookup {
    Arc::new(|hostname: String| {
        Box::pin(
            async move { tokio::net::lookup_host((hostname.as_str(), 0)).await.map(|found| found.map(|address| address.ip()).collect()) },
        )
    })
}

/// A client's beginning for Kumi's other fetches from addresses a page gave (a video's captions): as the web client's,
/// a name any of whose addresses isn't public is refused, and no proxy stands in between. Redirects are its own to
/// check, hop by hop.
pub fn guarded_http() -> reqwest::ClientBuilder {
    crate::direct().dns_resolver(Arc::new(GuardedLookup { resolve: system_lookup(), allow: public_only() }))
}

pub fn create_web_client(options: WebClientOptions) -> Rc<dyn WebClient> {
    let allow: Allow = options.allow.unwrap_or_else(public_only);
    let resolve: Lookup = options.lookup.unwrap_or_else(system_lookup);
    let http = crate::direct_http1()
        .dns_resolver(Arc::new(GuardedLookup { resolve, allow: Arc::clone(&allow) }))
        .redirect(reqwest::redirect::Policy::none())
        .gzip(true)
        .brotli(true)
        .deflate(true)
        .build()
        .expect("a web client");
    Rc::new(NetClient { http, allow, language: locale() })
}

/// A response's body, read until `most` bytes: a longer one is refused rather than held in memory.
pub async fn body_at_most(mut response: reqwest::Response, most: usize) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    while let Some(piece) = response.chunk().await.map_err(|error| error.to_string())? {
        if body.len() + piece.len() > most {
            return Err(format!("its answer ran past {} kB", most / 1000));
        }
        body.extend_from_slice(&piece);
    }
    Ok(body)
}

/// Why a status isn't a page, in a few words ("it refused Kumi").
pub fn status_words(status: u16) -> String {
    match status_word(status) {
        Some(words) => words.to_string(),
        None if status >= 500 => format!("its server had trouble ({status})"),
        None => format!("it answered {status}"),
    }
}

static META_CHARSET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)<meta[^>]+charset\s*=\s*["']?([A-Za-z0-9_.:-]+)"#).expect("regex"));

/// A body as text, by its charset or the page's own <meta charset>, UTF-8 otherwise.
pub fn decode_text(body: &[u8], charset: Option<&str>) -> String {
    let label = charset.map(str::to_string).or_else(|| {
        let head = latin1(&body[..body.len().min(2048)]);
        META_CHARSET.captures(&head).map(|found| found[1].to_string())
    });
    let encoding = label.as_deref().and_then(|label| Encoding::for_label_no_replacement(label.as_bytes())).unwrap_or(UTF_8);
    encoding.decode_with_bom_removal(body).0.into_owned()
}

/// `String(value)` for a JSON value, as a template writes it.
pub fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(n) => kumi_common::js::json::number(n),
        Value::String(text) => text.clone(),
        Value::Array(items) => {
            items.iter().map(|item| if item.is_null() { String::new() } else { js_string(item) }).collect::<Vec<_>>().join(",")
        }
        Value::Object(_) => "[object Object]".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

    use super::*;

    #[test]
    fn nat64_siit_and_embedded_ipv4_addresses_are_checked_by_segments() {
        for blocked_ip in [
            "64:ff9b::",
            "[64:ff9b::]",
            "64:ff9b::0.0.0.0",
            "64:ff9b::0:1",
            "64:ff9b:0:0:0:0:7f00:1",
            "0064:ff9b::7f00:1",
            "0064:ff9b:0000:0000:0000:0000:a9fe:a9fe",
            "64:ff9b::169.254.169.254",
            "64:FF9B::7F00:1",
            "64:ff9b::10.0.0.1",
            "64:ff9b::192.168.1.1",
            "64:ff9b:1::8.8.8.8",
            "::ffff:0:127.0.0.1",
            "::ffff:0:7f00:1",
            "::ffff:0:0:0",
            "::ffff:0:8.8.8.8",
            "::ffff:0:0",
            "::ffff:127.0.0.1",
            "::127.0.0.1",
            "::8.8.8.8",
            "2002:7f00:0001::1",
            "2002:0808:0808::1",
            "2001:0000:4136:e378:8000:63bf:3fff:fdd2",
        ] {
            assert!(private_address(blocked_ip), "{blocked_ip} should be blocked");
        }

        for public_ip in
            ["8.8.8.8", "2001:4860:4860::8888", "::ffff:8.8.8.8", "64:ff9b::808:808", "64:ff9b:0:0:0:0:808:808", "64:ff9b::8.8.8.8"]
        {
            assert!(!private_address(public_ip), "{public_ip} should be allowed");
        }

        for bad_url in [
            "http://[64:ff9b::]/",
            "http://[64:ff9b:0:0:0:0:7f00:1]/",
            "http://[0064:ff9b::7f00:1]/",
            "http://[::ffff:0:127.0.0.1]/",
            "http://[64:ff9b::169.254.169.254]/latest/meta-data/",
        ] {
            assert!(checked_url(bad_url, None).is_err(), "{bad_url} should be refused");
        }

        assert!(checked_url("http://[64:ff9b::808:808]/", None).is_ok());
        assert!(checked_url("http://[2001:4860:4860::8888]/", None).is_ok());
    }

    #[test]
    fn same_origin_normalizes_default_ports_and_rejects_scheme_host_or_port_changes() {
        let same = |a: &str, b: &str| same_origin(&Url::parse(a).unwrap(), &Url::parse(b).unwrap());
        assert!(same("http://example.com/a", "http://example.com:80/b"));
        assert!(same("https://example.com/a", "https://EXAMPLE.COM:443/b"));
        assert!(same("http://127.0.0.1:8080/a", "http://127.0.0.1:8080/b"));
        assert!(!same("https://example.com/a", "http://example.com/b"));
        assert!(!same("https://example.com/a", "http://example.com:443/b"));
        assert!(!same("http://example.com/a", "https://example.com/b"));
        assert!(!same("http://a.example.com/x", "http://b.example.com/x"));
        assert!(!same("http://example.com:8080/a", "http://example.com:8081/a"));
    }

    fn read_http_head(stream: &mut impl Read) -> Option<String> {
        let mut head = Vec::new();
        let mut byte = [0u8];
        while !head.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).ok()? == 0 {
                return None;
            }
            head.push(byte[0]);
        }
        Some(String::from_utf8_lossy(&head).into_owned())
    }

    /// Parses request path and lowercased headers from an HTTP/1.1 request head.
    fn parse_head(raw: &str) -> (String, BTreeMap<String, String>) {
        let mut lines = raw.split("\r\n");
        let path = lines.next().and_then(|line| line.split_whitespace().nth(1)).unwrap_or("").to_string();
        let mut headers = BTreeMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
        (path, headers)
    }

    fn spawn_http(
        handle: impl Fn(&str, &BTreeMap<String, String>) -> String + Send + Sync + 'static,
    ) -> (u16, Arc<Mutex<Vec<(String, BTreeMap<String, String>)>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        let handle = Arc::new(handle);
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let recorded = Arc::clone(&recorded);
                let handle = Arc::clone(&handle);
                std::thread::spawn(move || {
                    if let Some(raw) = read_http_head(&mut stream) {
                        let (path, headers) = parse_head(&raw);
                        let reply = handle(&path, &headers);
                        recorded.lock().unwrap().push((path, headers));
                        let _ = stream.write_all(reply.as_bytes());
                        let _ = stream.flush();
                    }
                });
            }
        });
        (port, seen)
    }

    fn tls_for(host: &str) -> (rustls::RootCertStore, Arc<rustls::ServerConfig>) {
        let mut authority = CertificateParams::default();
        authority.distinguished_name.push(DnType::CommonName, "Kumi redirect test CA");
        authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        authority.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        let key = KeyPair::generate().unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(authority.self_signed(&key).unwrap().der().clone()).unwrap();
        let issuer = Issuer::new(authority, key);
        let mut leaf = CertificateParams::new(vec![host.to_string()]).unwrap();
        leaf.distinguished_name.push(DnType::CommonName, host);
        leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        let leaf_key = KeyPair::generate().unwrap();
        let certificate = leaf.signed_by(&leaf_key, &issuer).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())))
            .unwrap();
        (roots, Arc::new(server))
    }

    fn request_with_secrets() -> WebRequest {
        WebRequest {
            headers: BTreeMap::from([
                ("Authorization".to_string(), "Bearer top-secret".to_string()),
                ("proxy-authorization".to_string(), "Basic c2VjcmV0".to_string()),
                ("COOKIE".to_string(), "session=secret123".to_string()),
                ("X-Keep".to_string(), "trace-1".to_string()),
            ]),
            ..Default::default()
        }
    }

    fn redirect(location: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
    }

    fn ok_reply() -> String {
        "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".to_string()
    }

    #[tokio::test]
    async fn redirects_strip_sensitive_headers_across_origins_and_https_downgrades_but_keep_them_same_origin() {
        let (port_b, seen_b) = spawn_http(|_, _| ok_reply());
        let listener_a = TcpListener::bind("127.0.0.1:0").unwrap();
        let port_a = listener_a.local_addr().unwrap().port();
        let seen_a = Arc::new(Mutex::new(Vec::new()));
        {
            let recorded = Arc::clone(&seen_a);
            std::thread::spawn(move || {
                for mut stream in listener_a.incoming().flatten() {
                    let recorded = Arc::clone(&recorded);
                    std::thread::spawn(move || {
                        if let Some(raw) = read_http_head(&mut stream) {
                            let (path, headers) = parse_head(&raw);
                            let reply = match path.as_str() {
                                "/same" => redirect(&format!("http://ORIGIN-A.TEST:{port_a}/done")),
                                "/cross-port" => redirect(&format!("http://127.0.0.1:{port_b}/done")),
                                "/cross-host" => redirect(&format!("http://origin-b.test:{port_a}/done-cross-host")),
                                _ => ok_reply(),
                            };
                            recorded.lock().unwrap().push((path, headers));
                            let _ = stream.write_all(reply.as_bytes());
                            let _ = stream.flush();
                        }
                    });
                }
            });
        }
        let (port_bounce_b, seen_bounce_b) = spawn_http(move |_, _| redirect(&format!("http://origin-a.test:{port_a}/done-bounce")));
        let (port_bounce_a, _) = spawn_http(move |_, _| redirect(&format!("http://origin-b.test:{port_bounce_b}/back")));

        let allow: Allow = Arc::new(|_| true);
        let lookup: Lookup = Arc::new(|_| Box::pin(async { Ok(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]) }));
        let client = create_web_client(WebClientOptions { allow: Some(Arc::clone(&allow)), lookup: Some(Arc::clone(&lookup)) });

        // 1. Same-origin redirect (including case-only host difference) preserves sensitive and non-sensitive headers.
        let res = client.fetch(&format!("http://origin-a.test:{port_a}/same"), request_with_secrets()).await.unwrap();
        assert_eq!(res.status, 200);
        {
            let recorded = seen_a.lock().unwrap();
            let (_, final_headers) = recorded.iter().find(|(path, _)| path == "/done").expect("final same-origin hop");
            assert_eq!(final_headers.get("authorization").map(String::as_str), Some("Bearer top-secret"));
            assert_eq!(final_headers.get("proxy-authorization").map(String::as_str), Some("Basic c2VjcmV0"));
            assert_eq!(final_headers.get("cookie").map(String::as_str), Some("session=secret123"));
            assert_eq!(final_headers.get("x-keep").map(String::as_str), Some("trace-1"));
        }

        // 2. Cross-port redirect (same host, different port) strips sensitive headers while keeping non-sensitive headers.
        seen_b.lock().unwrap().clear();
        let res = client.fetch(&format!("http://127.0.0.1:{port_a}/cross-port"), request_with_secrets()).await.unwrap();
        assert_eq!(res.status, 200);
        {
            let recorded = seen_b.lock().unwrap();
            let (_, final_headers) = recorded.last().expect("cross-port hop");
            assert!(!final_headers.contains_key("authorization"));
            assert!(!final_headers.contains_key("proxy-authorization"));
            assert!(!final_headers.contains_key("cookie"));
            assert_eq!(final_headers.get("x-keep").map(String::as_str), Some("trace-1"));
        }

        // 3. Cross-host redirect (same port, different host) strips sensitive headers while keeping non-sensitive headers.
        let res = client.fetch(&format!("http://origin-a.test:{port_a}/cross-host"), request_with_secrets()).await.unwrap();
        assert_eq!(res.status, 200);
        {
            let recorded = seen_a.lock().unwrap();
            let (_, final_headers) = recorded.iter().find(|(path, _)| path == "/done-cross-host").expect("cross-host hop");
            assert!(!final_headers.contains_key("authorization"));
            assert!(!final_headers.contains_key("proxy-authorization"));
            assert!(!final_headers.contains_key("cookie"));
            assert_eq!(final_headers.get("x-keep").map(String::as_str), Some("trace-1"));
        }

        // 4. Cross-origin bounce (A -> B -> A) keeps sensitive headers stripped on B and after returning to A.
        let res = client.fetch(&format!("http://origin-a.test:{port_bounce_a}/start"), request_with_secrets()).await.unwrap();
        assert_eq!(res.status, 200);
        {
            let b_recorded = seen_bounce_b.lock().unwrap();
            let (_, b_headers) = b_recorded.last().expect("bounce B hop");
            assert!(!b_headers.contains_key("authorization"));
            assert!(!b_headers.contains_key("proxy-authorization"));
            assert!(!b_headers.contains_key("cookie"));

            let a_recorded = seen_a.lock().unwrap();
            let (_, a_headers) = a_recorded.iter().find(|(path, _)| path == "/done-bounce").expect("bounce back to A");
            assert!(!a_headers.contains_key("authorization"));
            assert!(!a_headers.contains_key("proxy-authorization"));
            assert!(!a_headers.contains_key("cookie"));
            assert_eq!(a_headers.get("x-keep").map(String::as_str), Some("trace-1"));
        }

        // 5. HTTPS -> HTTP downgrade redirect on the exact same host and port strips sensitive headers.
        let (roots, server_tls) = tls_for("origin-a.test");
        let dual_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dual_port = dual_listener.local_addr().unwrap().port();
        let dual_seen = Arc::new(Mutex::new(Vec::new()));
        {
            let recorded = Arc::clone(&dual_seen);
            std::thread::spawn(move || {
                for mut stream in dual_listener.incoming().flatten() {
                    let server_tls = Arc::clone(&server_tls);
                    let recorded = Arc::clone(&recorded);
                    std::thread::spawn(move || {
                        let mut first = [0u8; 1];
                        if stream.peek(&mut first).is_err() {
                            return;
                        }
                        if first[0] == 0x16 {
                            let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(server_tls).unwrap(), stream);
                            if read_http_head(&mut tls).is_some() {
                                let reply = redirect(&format!("http://origin-a.test:{dual_port}/downgraded"));
                                let _ = tls.write_all(reply.as_bytes());
                                let _ = tls.flush();
                            }
                        } else if let Some(raw) = read_http_head(&mut stream) {
                            let (path, headers) = parse_head(&raw);
                            recorded.lock().unwrap().push((path, headers));
                            let reply = ok_reply();
                            let _ = stream.write_all(reply.as_bytes());
                            let _ = stream.flush();
                        }
                    });
                }
            });
        }
        let tls_http = reqwest::Client::builder()
            .no_proxy()
            .http1_only()
            .use_preconfigured_tls(crate::trust::trusting(roots))
            .dns_resolver(Arc::new(GuardedLookup { resolve: Arc::clone(&lookup), allow: Arc::clone(&allow) }))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let tls_client = NetClient { http: tls_http, allow, language: "en-US".to_string() };
        let res = tls_client.fetch(&format!("https://origin-a.test:{dual_port}/start"), request_with_secrets()).await.unwrap();
        assert_eq!(res.status, 200);
        {
            let recorded = dual_seen.lock().unwrap();
            let (_, downgraded_headers) = recorded.iter().find(|(path, _)| path == "/downgraded").expect("downgraded hop");
            assert!(!downgraded_headers.contains_key("authorization"));
            assert!(!downgraded_headers.contains_key("proxy-authorization"));
            assert!(!downgraded_headers.contains_key("cookie"));
            assert_eq!(downgraded_headers.get("x-keep").map(String::as_str), Some("trace-1"));
        }
    }
}
