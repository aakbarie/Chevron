//! Signing in with OAuth 2: a person in the browser, or an app by itself.
//!
//! The browser way is the one for programs on a computer (RFC 8252): the answer comes to a port that only this
//! computer can reach, and PKCE makes a stolen code worthless.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::source::{escape, unescape};
use crate::web::{self, Address};

/// The answer comes here. It never changes, because many providers want to know the whole address beforehand.
const PORT: u16 = 17010;
/// How long somebody may take to sign in.
const PATIENCE: Duration = Duration::from_secs(5 * 60);

/// Who lets people in, and what they know about us.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Provider {
    /// What the user typed. It tells the two addresses below, if the provider publishes them.
    pub address: String,
    pub authorize: String,
    pub token: String,
    /// The user typed the two addresses.
    pub by_hand: bool,
    /// What the provider calls this app.
    pub client: String,
    pub scopes: String,
    /// The app signs in by itself. No person is asked.
    pub alone: bool,
    /// The secret has to be in the head of a request.
    pub basic: bool,
}

/// What a provider hands out. It must not end up in a message, so it cannot be printed.
pub struct Tokens {
    pub access: String,
    /// Gets the next one without asking anybody.
    pub refresh: Option<String>,
    /// When it runs out, in seconds since 1970.
    pub until: Option<i64>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Fault {
    /// The user has to sign in again.
    Ended(String),
    Other(String),
}

impl Fault {
    pub fn text(&self) -> &str {
        let (Self::Ended(text) | Self::Other(text)) = self;
        text
    }
}

/// The address to register with a provider.
pub fn redirect(port: u16) -> String {
    format!("http://localhost:{port}/callback")
}

pub fn usual_redirect() -> String {
    redirect(PORT)
}

/// Keys only travel encrypted, except inside this computer.
fn safe(url: &str) -> Result<String, String> {
    let address = Address::new(url).ok_or(format!("“{url}” is not a web address."))?;
    if address.secure || address.is_here() { Ok(url.to_owned()) } else { Err(format!("{} is not encrypted. It has to start with https.", address.host)) }
}

/// Make a full address of what somebody typed.
pub fn complete(typed: &str) -> Result<String, String> {
    let typed = typed.trim().trim_end_matches('/');
    let typed = typed.strip_suffix("/.well-known/openid-configuration").unwrap_or(typed);
    safe(&if typed.contains("://") { typed.to_owned() } else { format!("https://{typed}") })
}

/// Find out where to sign in. Most providers publish that at a fixed place below their address.
pub fn discover(mut provider: Provider) -> Result<Provider, String> {
    if provider.by_hand {
        provider.token = complete(&provider.token)?;
        if !provider.alone {
            provider.authorize = complete(&provider.authorize)?;
        }
        return Ok(provider);
    }
    let base = complete(&provider.address)?;
    let address = Address::new(&base).ok_or("This is not a web address.")?;
    let origin = base.find(&address.host).and_then(|i| base[i..].find('/').map(|n| &base[..i + n])).unwrap_or(&base);
    // GitHub does not publish it, but it is the same for all of its servers.
    if address.host == "github.com" || address.host.starts_with("github.") {
        (provider.authorize, provider.token) = (format!("{origin}/login/oauth/authorize"), format!("{origin}/login/oauth/access_token"));
        return Ok(provider);
    }
    for place in [format!("{base}/.well-known/openid-configuration"), format!("{origin}/.well-known/oauth-authorization-server{}", &base[origin.len()..])] {
        let reply = web::send("GET", &place, &[("Accept", "application/json")], &[], 20).map_err(|e| format!("{} could not be asked: {e}.", address.host))?;
        let Some(about) = serde_json::from_slice::<Value>(&reply.body).ok().filter(|_| reply.status == 200) else { continue };
        let Some(token) = about["token_endpoint"].as_str() else { continue };
        provider.token = safe(token)?;
        match about["authorization_endpoint"].as_str() {
            Some(url) => provider.authorize = safe(url)?,
            None if provider.alone => {}
            None => continue,
        }
        let ways: Vec<&str> = about["token_endpoint_auth_methods_supported"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        provider.basic = ways.contains(&"client_secret_basic") && !ways.contains(&"client_secret_post");
        return Ok(provider);
    }
    Err(format!("{} does not say where to sign in. Enter both addresses instead.", address.host))
}

// ---- A person in the browser

/// Somebody is signing in right now.
pub struct Waiting {
    listener: TcpListener,
    redirect: String,
    state: String,
    verifier: String,
}

fn random() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system can produce random numbers");
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

/// Get ready for the answer. Returns the page to open in the browser.
pub fn begin(provider: &Provider) -> Result<(String, Waiting), String> {
    // Tests run side by side, so each gets a port of its own.
    let listener = TcpListener::bind(("127.0.0.1", if cfg!(test) { 0 } else { PORT }))
        .map_err(|_| format!("The answer comes to port {PORT} of this computer, and another program uses that. Is a second Chevron signing in?"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let waiting = Waiting { listener, redirect: redirect(port), state: random(), verifier: random() };
    let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(waiting.verifier.as_bytes()));
    let mut fields = vec![("response_type", "code"), ("client_id", &provider.client), ("redirect_uri", &waiting.redirect), ("state", &waiting.state), ("code_challenge", &challenge), ("code_challenge_method", "S256")];
    if !provider.scopes.trim().is_empty() {
        fields.push(("scope", provider.scopes.trim()));
    }
    // Google only hands out something lasting if it is asked like this.
    if Address::new(&provider.authorize).is_some_and(|a| a.host == "accounts.google.com") {
        fields.extend([("access_type", "offline"), ("prompt", "consent")]);
    }
    let join = if provider.authorize.contains('?') { '&' } else { '?' };
    Ok((format!("{}{join}{}", provider.authorize, form(&fields)), waiting))
}

fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(name, value)| format!("{name}={}", escape(value))).collect::<Vec<_>>().join("&")
}

impl Waiting {
    /// Wait until the browser comes back, and get the tokens. `stop` ends it early.
    pub fn finish(self, provider: &Provider, secret: &str, stop: &AtomicBool) -> Result<Tokens, Fault> {
        let code = self.code(stop).map_err(Fault::Other)?;
        ask(provider, secret, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &self.redirect), ("code_verifier", &self.verifier)])
    }

    fn code(&self, stop: &AtomicBool) -> Result<String, String> {
        let start = Instant::now();
        let (answers, news) = channel();
        let state = Arc::new(self.state.clone());
        while start.elapsed() < PATIENCE {
            if stop.load(Ordering::Relaxed) {
                return Err("The sign-in was cancelled.".into());
            }
            // A browser may open a connection and say nothing on it, so each has a thread of its own.
            if let Ok((stream, _)) = self.listener.accept() {
                let (answers, state) = (answers.clone(), state.clone());
                std::thread::spawn(move || _ = listen(stream, &state, &answers));
            }
            if let Ok(answer) = news.recv_timeout(Duration::from_millis(40)) {
                return answer;
            }
        }
        Err("Nobody signed in for five minutes. Try again.".into())
    }
}

/// Read what the browser brings. Only an answer to our own question counts.
fn listen(mut stream: TcpStream, state: &str, answers: &Sender<Result<String, String>>) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut read = Vec::new();
    let mut part = [0u8; 2048];
    while !read.windows(4).any(|w| w == b"\r\n\r\n") && read.len() < 32 * 1024 {
        match stream.read(&mut part)? {
            0 => break,
            n => read.extend_from_slice(&part[..n]),
        }
    }
    let head = String::from_utf8_lossy(&read);
    let answer = head.strip_prefix("GET /callback?").and_then(|rest| rest.split_whitespace().next()).map(fields_of);
    let field = |name: &str| answer.iter().flatten().find(|f| f.0 == name).map(|f| f.1.clone());
    let ours = field("state").as_deref() == Some(state);
    let result = match (field("code"), field("error")) {
        (Some(code), _) if ours => Some(Ok(code)),
        (_, Some(error)) if ours => Some(Err(field("error_description").unwrap_or(error))),
        _ => None,
    };
    let (status, title, text) = match &result {
        Some(Ok(_)) => ("200 OK", "One moment", "Chevron is finishing the sign-in. You can close this page."),
        Some(Err(_)) => ("200 OK", "That did not work", "Chevron shows you why. You can close this page."),
        None => ("404 Not Found", "Nothing here", "This page is not part of a sign-in."),
    };
    let page = format!("<!doctype html><meta charset=utf-8><title>Chevron</title><body style='font:17px system-ui;margin:20vh auto;max-width:26em;padding:0 1em'><h1 style='font:40px Garamond,Georgia,serif'>{title}</h1><p>{text}");
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}", page.len())?;
    if let Some(result) = result {
        _ = answers.send(result);
    }
    Ok(())
}

fn fields_of(query: &str) -> Vec<(String, String)> {
    let plain = |t: &str| unescape(&t.replace('+', " "));
    query.split('&').filter_map(|f| f.split_once('=')).map(|(n, v)| (plain(n), plain(v))).collect()
}

// ---- Without anybody

/// Get the next token.
pub fn renew(provider: &Provider, secret: &str, refresh: Option<&str>) -> Result<Tokens, Fault> {
    if provider.alone {
        let mut fields = vec![("grant_type", "client_credentials")];
        if !provider.scopes.trim().is_empty() {
            fields.push(("scope", provider.scopes.trim()));
        }
        return ask(provider, secret, &fields);
    }
    let refresh = refresh.ok_or(Fault::Ended("The sign-in has ended.".into()))?;
    let mut tokens = ask(provider, secret, &[("grant_type", "refresh_token"), ("refresh_token", refresh)])?;
    // Some hand out a new one each time, and the others expect us to keep the first.
    tokens.refresh.get_or_insert_with(|| refresh.to_owned());
    Ok(tokens)
}

fn ask(provider: &Provider, secret: &str, fields: &[(&str, &str)]) -> Result<Tokens, Fault> {
    let host = Address::new(&provider.token).map(|a| a.host).unwrap_or_default();
    let try_it = |basic: bool| {
        let mut fields = fields.to_vec();
        let mut headers = vec![("Content-Type", "application/x-www-form-urlencoded"), ("Accept", "application/json")];
        let key = format!("Basic {}", BASE64_STANDARD.encode(format!("{}:{}", escape(&provider.client), escape(secret))));
        if basic {
            headers.push(("Authorization", &key));
        } else {
            fields.push(("client_id", &provider.client));
            if !secret.is_empty() {
                fields.push(("client_secret", secret));
            }
        }
        web::send("POST", &provider.token, &headers, form(&fields).as_bytes(), 30).map_err(|e| Fault::Other(format!("{host} could not be asked: {e}.")))
    };
    let basic = provider.basic && !secret.is_empty();
    let mut reply = try_it(basic)?;
    if reply.status == 401 && !basic && !secret.is_empty() {
        reply = try_it(true)?;
    }
    let answer: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    if let Some(access) = answer["access_token"].as_str().filter(|t| !t.is_empty()) {
        let seconds = answer["expires_in"].as_i64().or_else(|| answer["expires_in"].as_str()?.parse().ok());
        return Ok(Tokens { access: access.into(), refresh: answer["refresh_token"].as_str().map(str::to_owned), until: seconds.map(|s| now() + s) });
    }
    let error = answer["error"].as_str().unwrap_or_default();
    // Some add numbers for their own support in further lines.
    let why = answer["error_description"].as_str().and_then(|t| t.lines().next()).filter(|t| !t.trim().is_empty()).unwrap_or(error);
    let text = if why.is_empty() { format!("{host} answered with status {}.", reply.status) } else { format!("{host} says: {}", why.trim()) };
    Err(if matches!(error, "invalid_grant" | "interaction_required" | "login_required" | "consent_required") { Fault::Ended(text) } else { Fault::Other(text) })
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::web::tests::{Asked, pretend};

    fn sent(asked: &Asked) -> impl Fn(&str) -> Option<String> {
        let fields = fields_of(&String::from_utf8_lossy(&asked.body));
        move |name| fields.iter().find(|f| f.0 == name).map(|f| f.1.clone())
    }

    /// A provider that hands out tokens called `access 1`, `access 2` and so on, each good for an hour.
    pub fn provider() -> (String, Arc<std::sync::Mutex<Vec<Asked>>>) {
        let count = std::cell::Cell::new(0);
        pretend(move |asked| {
            // It has to be known where the answers come from, and only the request says that.
            let host = asked.headers.iter().find_map(|h| h.to_lowercase().strip_prefix("host: ").map(str::to_owned)).unwrap_or_default();
            let sent = sent(asked);
            if asked.line == "GET /tenant/.well-known/openid-configuration" {
                return (200, format!(r#"{{"authorization_endpoint": "http://{host}/tenant/authorize", "token_endpoint": "http://{host}/tenant/token"}}"#));
            }
            if asked.line != "POST /tenant/token" {
                return (404, "{}".into());
            }
            let good = match sent("grant_type").as_deref() {
                Some("authorization_code") => sent("code").as_deref() == Some("a good code") && sent("code_verifier").is_some_and(|v| v.len() == 43) && sent("redirect_uri").is_some_and(|r| r.starts_with("http://localhost:")),
                Some("refresh_token") => sent("refresh_token").is_some_and(|r| r.starts_with("refresh ")),
                Some("client_credentials") => sent("client_secret").as_deref() == Some("the secret"),
                _ => false,
            };
            if !good {
                return (400, r#"{"error": "invalid_grant", "error_description": "The grant is no good.\r\nTrace: 1"}"#.into());
            }
            count.set(count.get() + 1);
            let n = count.get();
            (200, format!(r#"{{"access_token": "access {n}", "refresh_token": "refresh {n}", "expires_in": 3600, "token_type": "Bearer"}}"#))
        })
    }

    /// What the browser does after somebody has signed in: it opens the address that the provider was given.
    pub fn come_back(page: &str, answer: &str) -> u16 {
        let fields = fields_of(page.split_once('?').unwrap().1);
        let field = |name: &str| fields.iter().find(|f| f.0 == name).unwrap().1.clone();
        assert_eq!((field("response_type").as_str(), field("code_challenge_method").as_str(), field("code_challenge").len()), ("code", "S256", 43));
        let place = field("redirect_uri").replace("localhost", "127.0.0.1");
        web::send("GET", &format!("{place}?{}", answer.replace("STATE", &escape(&field("state")))), &[], &[], 10).unwrap().status
    }

    fn at(url: &str) -> Provider {
        Provider { address: format!("{url}/tenant/"), client: "chevron".into(), scopes: " read offline_access ".into(), ..Default::default() }
    }

    #[test]
    fn somebody_signs_in_with_the_browser() {
        let (url, asked) = provider();
        let known = discover(at(&url)).unwrap();
        assert_eq!((known.authorize.as_str(), known.token.as_str()), (format!("{url}/tenant/authorize").as_str(), format!("{url}/tenant/token").as_str()));
        let (page, waiting) = begin(&known).unwrap();
        assert!(page.starts_with(&format!("{url}/tenant/authorize?response_type=code&client_id=chevron&")) && page.ends_with("&scope=read%20offline_access"), "{page}");
        let verifier = waiting.verifier.clone();
        let browser = std::thread::spawn(move || {
            // Others may try too, and a browser asks for more than it should.
            assert_eq!(come_back(&page, "code=stolen&state=wrong"), 404);
            assert_eq!(come_back(&page, "code=stolen"), 404);
            assert_eq!(come_back(&page, "code=a+good%20code&state=STATE"), 200);
        });
        let tokens = waiting.finish(&known, "", &AtomicBool::new(false)).ok().unwrap();
        browser.join().unwrap();
        assert_eq!((tokens.access.as_str(), tokens.refresh.as_deref()), ("access 1", Some("refresh 1")));
        assert!((3590..=3600).contains(&(tokens.until.unwrap() - now())));
        let last = asked.lock().unwrap().last().cloned().unwrap();
        assert_eq!(sent(&last)("code_verifier"), Some(verifier));
        assert_eq!(sent(&last)("client_secret"), None, "none was given");
        let next = renew(&known, "", tokens.refresh.as_deref()).ok().unwrap();
        assert_eq!((next.access.as_str(), next.refresh.as_deref()), ("access 2", Some("refresh 2")));
        let fault = renew(&known, "", Some("too old")).err().unwrap();
        assert!(matches!(&fault, Fault::Ended(t) if t == "127.0.0.1 says: The grant is no good."), "{fault:?}");
        assert!(matches!(renew(&known, "", None), Err(Fault::Ended(_))));
    }

    #[test]
    fn a_no_and_a_cancelled_sign_in_end_it() {
        let provider = Provider { authorize: "http://127.0.0.1:9/a?p=1".into(), client: "x".into(), ..Default::default() };
        let (page, waiting) = begin(&provider).unwrap();
        assert!(page.starts_with("http://127.0.0.1:9/a?p=1&response_type=code&"));
        let browser = std::thread::spawn(move || come_back(&page, "error=access_denied&error_description=Not+today&state=STATE"));
        assert!(matches!(waiting.finish(&provider, "", &AtomicBool::new(false)), Err(Fault::Other(t)) if t == "Not today"));
        browser.join().unwrap();
        let (_, waiting) = begin(&provider).unwrap();
        assert!(waiting.finish(&provider, "", &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn an_app_signs_in_by_itself() {
        let (url, asked) = provider();
        let known = discover(Provider { alone: true, ..at(&url) }).unwrap();
        assert_eq!(renew(&known, "the secret", None).ok().unwrap().access, "access 1");
        assert!(renew(&known, "wrong", None).is_err());
        assert_eq!(sent(&asked.lock().unwrap()[1])("scope").as_deref(), Some("read offline_access"));
    }

    #[test]
    fn some_want_the_secret_in_the_head() {
        let (url, asked) = pretend(|a| if a.headers.iter().any(|h| h == "Authorization: Basic YTpiJTIwYw==") { (200, r#"{"access_token": "yes", "expires_in": "60"}"#.into()) } else { (401, r#"{"error": "invalid_client"}"#.into()) });
        let mut provider = Provider { token: url, client: "a".into(), alone: true, ..Default::default() };
        assert!(renew(&provider, "b c", None).ok().unwrap().until.is_some());
        assert_eq!(asked.lock().unwrap().len(), 2);
        provider.basic = true;
        assert!(renew(&provider, "b c", None).is_ok());
        assert_eq!(asked.lock().unwrap().len(), 3, "once it is known, that is the first way");
        assert!(matches!(renew(&provider, "no", None), Err(Fault::Other(t)) if t == "127.0.0.1 says: invalid_client"));
    }

    #[test]
    fn addresses_are_found_or_asked_for() {
        assert_eq!(complete(" login.example.org/x/ ").unwrap(), "https://login.example.org/x");
        assert_eq!(complete("https://a.org/x/.well-known/openid-configuration").unwrap(), "https://a.org/x");
        assert!(complete("http://login.example.org").unwrap_err().contains("not encrypted"));
        assert!(complete("no address").is_err());
        let github = discover(Provider { address: "github.example.org/team".into(), ..Default::default() }).unwrap();
        assert_eq!((github.authorize.as_str(), github.token.as_str()), ("https://github.example.org/login/oauth/authorize", "https://github.example.org/login/oauth/access_token"));
        // The other place where it may be published.
        let (url, _) = pretend(|a| if a.line == "GET /.well-known/oauth-authorization-server/tenant" { (200, r#"{"authorization_endpoint": "https://a.org/a", "token_endpoint": "https://a.org/t", "token_endpoint_auth_methods_supported": ["client_secret_basic"]}"#.into()) } else { (404, String::new()) });
        let found = discover(at(&url)).unwrap();
        assert_eq!((found.token.as_str(), found.basic), ("https://a.org/t", true));
        // One that does not say, and one that would send keys around unencrypted.
        let (url, _) = pretend(|_| (200, "hello".into()));
        assert!(discover(at(&url)).unwrap_err().contains("Enter both addresses"));
        let (url, _) = pretend(|_| (200, r#"{"authorization_endpoint": "http://a.org/a", "token_endpoint": "http://a.org/t"}"#.into()));
        assert!(discover(at(&url)).unwrap_err().contains("not encrypted"));
        let by_hand = Provider { by_hand: true, authorize: "a.org/a".into(), token: "https://a.org/t".into(), ..Default::default() };
        assert_eq!(discover(by_hand).unwrap().authorize, "https://a.org/a");
    }
}
