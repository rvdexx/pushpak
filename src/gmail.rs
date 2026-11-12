use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::GmailConfig;
use crate::paths::expand_home;

const KEYCHAIN_SERVICE: &str = "pushpak-gmail";
const READONLY_SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
const GMAIL_API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const SNIPPET_LIMIT: usize = 240;

#[derive(Clone, Debug, PartialEq)]
pub struct ClientSecret {
    pub client_id: String,
    pub client_secret: String,
    pub auth_uri: String,
    pub token_uri: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadSummary {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub date: String,
    pub snippet: String,
    pub unread: bool,
    pub starred: bool,
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: Option<String>,
    refresh_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

pub fn load_client(path: &Path) -> Result<ClientSecret> {
    let raw = std::fs::read_to_string(path).with_context(|| {
        format!(
            "read the Google OAuth client file {} (see README: Gmail sign-in)",
            path.display()
        )
    })?;
    parse_client(&raw)
}

pub fn parse_client(raw: &str) -> Result<ClientSecret> {
    let value: Value = serde_json::from_str(raw).context("client file is not JSON")?;
    let section = value
        .get("installed")
        .or_else(|| value.get("web"))
        .ok_or_else(|| {
            anyhow!("client file has no \"installed\" section; create a Desktop app OAuth client")
        })?;
    let field = |key: &str, fallback: &str| {
        section
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or(fallback)
            .to_string()
    };
    let client = ClientSecret {
        client_id: field("client_id", ""),
        client_secret: field("client_secret", ""),
        auth_uri: field("auth_uri", "https://accounts.google.com/o/oauth2/v2/auth"),
        token_uri: field("token_uri", "https://oauth2.googleapis.com/token"),
    };
    if client.client_id.is_empty() {
        bail!("client file has no client_id");
    }
    Ok(client)
}

pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

pub fn pkce() -> Pkce {
    let random: Vec<u8> = (0..2)
        .flat_map(|_| *uuid::Uuid::new_v4().as_bytes())
        .collect();
    let verifier = URL_SAFE_NO_PAD.encode(random);
    Pkce {
        challenge: challenge_for(&verifier),
        verifier,
    }
}

pub fn challenge_for(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn auth_url(
    client: &ClientSecret,
    redirect: &str,
    challenge: &str,
    state: &str,
    account: &str,
) -> String {
    let params = [
        ("client_id", client.client_id.as_str()),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", READONLY_SCOPE),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("login_hint", account),
    ];
    let query: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{k}={}", percent_encode(v)))
        .collect();
    format!("{}?{}", client.auth_uri, query.join("&"))
}

fn percent_encode(raw: &str) -> String {
    raw.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => match std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                Some(byte) => {
                    out.push(byte);
                    i += 3;
                    continue;
                }
                None => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[derive(Debug, PartialEq)]
pub enum Redirect {
    Code { code: String, state: String },
    Denied(String),
    Other,
}

pub fn parse_redirect(request_line: &str) -> Redirect {
    let target = request_line.split_whitespace().nth(1).unwrap_or_default();
    let Some((_, query)) = target.split_once('?') else {
        return Redirect::Other;
    };
    let pairs: Vec<(String, String)> = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.to_string(), percent_decode(v)))
        .collect();
    let get = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    match (get("code"), get("state"), get("error")) {
        (_, _, Some(error)) => Redirect::Denied(error),
        (Some(code), Some(state), None) => Redirect::Code { code, state },
        _ => Redirect::Other,
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(HTTP_TIMEOUT))
        .build()
        .into()
}

pub fn login(cfg: &GmailConfig) -> Result<String> {
    let client = load_client(&expand_home(&cfg.client_file))?;
    let listener =
        TcpListener::bind("127.0.0.1:0").context("open a local port for the Google redirect")?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let pkce = pkce();
    let state = uuid::Uuid::new_v4().simple().to_string();
    let url = auth_url(&client, &redirect, &pkce.challenge, &state, &cfg.account);
    println!(
        "Opening Google sign-in for {} in your browser.",
        cfg.account
    );
    println!("If it does not open, visit:\n{url}\n");
    let _ = Command::new("open").arg(&url).status();

    let code = wait_for_code(&listener, &state)?;
    let reply: TokenReply = agent()
        .post(&client.token_uri)
        .send_form([
            ("code", code.as_str()),
            ("client_id", client.client_id.as_str()),
            ("client_secret", client.client_secret.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", pkce.verifier.as_str()),
        ])?
        .body_mut()
        .read_json()?;
    let refresh = token_or_error(reply.refresh_token.clone(), &reply)?;
    let access = token_or_error(reply.access_token.clone(), &reply)?;
    let email = profile_email(&access)?;
    if !email.eq_ignore_ascii_case(&cfg.account) {
        bail!(
            "you signed in as {email}, but gmail.account is {}; nothing was saved",
            cfg.account
        );
    }
    keychain(&cfg.account)?
        .set_password(&refresh)
        .context("save the token in the macOS Keychain")?;
    Ok(email)
}

fn wait_for_code(listener: &TcpListener, expected_state: &str) -> Result<String> {
    for stream in listener.incoming() {
        let mut stream = stream?;
        let mut request_line = String::new();
        BufReader::new(stream.try_clone()?).read_line(&mut request_line)?;
        let outcome = parse_redirect(&request_line);
        let page = match &outcome {
            Redirect::Code { .. } => {
                "Signed in. You can close this tab and go back to the terminal."
            }
            Redirect::Denied(_) => "Sign-in was cancelled. You can close this tab.",
            Redirect::Other => "Waiting for Google sign-in.",
        };
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        match outcome {
            Redirect::Code { code, state } if state == expected_state => return Ok(code),
            Redirect::Code { .. } => {
                bail!("Google returned a sign-in for a different request; try again")
            }
            Redirect::Denied(error) => bail!("Google sign-in was not completed: {error}"),
            Redirect::Other => continue,
        }
    }
    bail!("the local redirect listener closed")
}

fn token_or_error(token: Option<String>, reply: &TokenReply) -> Result<String> {
    token.ok_or_else(|| {
        anyhow!(
            "Google token request failed: {} {}",
            reply.error.as_deref().unwrap_or("no token in reply"),
            reply.error_description.as_deref().unwrap_or("")
        )
    })
}

fn keychain(account: &str) -> Result<keyring::Entry> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, account)?;
    crate::migrate::adopt_keychain_secret(&entry, KEYCHAIN_SERVICE, account);
    Ok(entry)
}

pub fn has_login(cfg: &GmailConfig) -> bool {
    !cfg.account.is_empty()
        && keychain(&cfg.account)
            .and_then(|e| Ok(e.get_password()?))
            .is_ok()
}

pub fn logout(cfg: &GmailConfig) -> Result<bool> {
    match keychain(&cfg.account)?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn access_token(cfg: &GmailConfig) -> Result<String> {
    let client = load_client(&expand_home(&cfg.client_file))?;
    let refresh = keychain(&cfg.account)?.get_password().with_context(|| {
        format!(
            "no Gmail sign-in for {}; run pushpak auth gmail",
            cfg.account
        )
    })?;
    let reply: TokenReply = agent()
        .post(&client.token_uri)
        .send_form([
            ("client_id", client.client_id.as_str()),
            ("client_secret", client.client_secret.as_str()),
            ("refresh_token", refresh.as_str()),
            ("grant_type", "refresh_token"),
        ])?
        .body_mut()
        .read_json()?;
    if reply.error.as_deref() == Some("invalid_grant") {
        bail!(
            "the Gmail sign-in for {} expired or was revoked; run pushpak auth gmail",
            cfg.account
        );
    }
    token_or_error(reply.access_token.clone(), &reply)
}

fn get_json(access: &str, url: &str, query: &[(&str, &str)]) -> Result<Value> {
    let mut request = agent()
        .get(url)
        .header("Authorization", format!("Bearer {access}"));
    for (k, v) in query {
        request = request.query(*k, *v);
    }
    let mut response = request.call()?;
    let status = response.status();
    let body: Value = response.body_mut().read_json()?;
    if !status.is_success() {
        let message = body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        bail!("Gmail API {status}: {message}");
    }
    Ok(body)
}

fn profile_email(access: &str) -> Result<String> {
    let profile = get_json(access, &format!("{GMAIL_API}/profile"), &[])?;
    profile
        .get("emailAddress")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow!("Gmail profile has no emailAddress"))
}

pub fn recent_threads(cfg: &GmailConfig) -> Result<Vec<ThreadSummary>> {
    let access = access_token(cfg)?;
    let max = cfg.max_threads.to_string();
    let list = get_json(
        &access,
        &format!("{GMAIL_API}/threads"),
        &[("q", &cfg.query), ("maxResults", &max)],
    )?;
    let ids: Vec<String> = list
        .get("threads")
        .and_then(Value::as_array)
        .map(|threads| {
            threads
                .iter()
                .filter_map(|t| t.get("id").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut summaries = Vec::with_capacity(ids.len());
    for id in ids {
        let thread = get_json(
            &access,
            &format!("{GMAIL_API}/threads/{id}"),
            &[
                ("format", "metadata"),
                ("metadataHeaders", "From"),
                ("metadataHeaders", "Subject"),
                ("metadataHeaders", "Date"),
            ],
        )?;
        summaries.push(summarize(&thread));
    }
    Ok(summaries)
}

pub fn summarize(thread: &Value) -> ThreadSummary {
    let messages = thread
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let first = messages.first().cloned().unwrap_or(Value::Null);
    let last = messages.last().cloned().unwrap_or(Value::Null);
    let header = |message: &Value, name: &str| {
        message
            .pointer("/payload/headers")
            .and_then(Value::as_array)
            .and_then(|headers| {
                headers.iter().find(|h| {
                    h.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                })
            })
            .and_then(|h| h.get("value").and_then(Value::as_str))
            .unwrap_or_default()
            .to_string()
    };
    let has_label = |label: &str| {
        messages.iter().any(|m| {
            m.get("labelIds")
                .and_then(Value::as_array)
                .is_some_and(|labels| labels.iter().any(|l| l == label))
        })
    };
    let snippet_source = last
        .get("snippet")
        .and_then(Value::as_str)
        .unwrap_or_default();
    ThreadSummary {
        id: thread
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        from: header(&last, "From"),
        subject: header(&first, "Subject"),
        date: header(&last, "Date"),
        snippet: snippet_source.chars().take(SNIPPET_LIMIT).collect(),
        unread: has_label("UNREAD"),
        starred: has_label("STARRED"),
    }
}

pub fn thread_url(account: &str, id: &str) -> String {
    format!(
        "https://mail.google.com/mail/u/?authuser={}#all/{id}",
        percent_encode(account)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_desktop_client_files_and_rejects_others() {
        let client =
            parse_client(r#"{"installed":{"client_id":"id","client_secret":"s"}}"#).unwrap();
        assert_eq!(client.client_id, "id");
        assert_eq!(client.token_uri, "https://oauth2.googleapis.com/token");
        assert!(parse_client(r#"{"other":{}}"#).is_err());
        assert!(parse_client(r#"{"installed":{}}"#).is_err());
    }

    #[test]
    fn pkce_challenge_matches_the_rfc_example() {
        assert_eq!(
            challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let generated = pkce();
        assert!(generated.verifier.len() >= 43);
        assert_eq!(generated.challenge, challenge_for(&generated.verifier));
    }

    #[test]
    fn auth_url_is_read_only_offline_and_encoded() {
        let client =
            parse_client(r#"{"installed":{"client_id":"id","client_secret":"s"}}"#).unwrap();
        let url = auth_url(
            &client,
            "http://127.0.0.1:5000",
            "ch",
            "st",
            "me@example.com",
        );
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?client_id=id&"));
        assert!(url.contains("scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fgmail.readonly"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5000"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("login_hint=me%40example.com"));
    }

    #[test]
    fn redirect_parsing_covers_code_denial_and_noise() {
        assert_eq!(
            parse_redirect("GET /?state=abc&code=4%2F0Ab_x&scope=x HTTP/1.1"),
            Redirect::Code {
                code: "4/0Ab_x".into(),
                state: "abc".into()
            }
        );
        assert_eq!(
            parse_redirect("GET /?error=access_denied&state=abc HTTP/1.1"),
            Redirect::Denied("access_denied".into())
        );
        assert_eq!(parse_redirect("GET /favicon.ico HTTP/1.1"), Redirect::Other);
    }

    #[test]
    fn summarize_takes_subject_from_first_and_sender_from_last() {
        let thread = json!({
            "id": "t1",
            "messages": [
                { "labelIds": ["INBOX"], "snippet": "old", "payload": { "headers": [
                    { "name": "Subject", "value": "Renewal" }, { "name": "From", "value": "a@x.com" } ] } },
                { "labelIds": ["INBOX", "UNREAD"], "snippet": "please confirm by Friday", "payload": { "headers": [
                    { "name": "from", "value": "Vendor <v@y.com>" }, { "name": "Date", "value": "Tue, 3 Nov 2026" } ] } }
            ]
        });
        let summary = summarize(&thread);
        assert_eq!(summary.id, "t1");
        assert_eq!(summary.subject, "Renewal");
        assert_eq!(summary.from, "Vendor <v@y.com>");
        assert_eq!(summary.snippet, "please confirm by Friday");
        assert!(summary.unread);
        assert!(!summary.starred);
    }

    #[test]
    fn thread_url_opens_the_right_mailbox() {
        assert_eq!(
            thread_url("me@example.com", "t1"),
            "https://mail.google.com/mail/u/?authuser=me%40example.com#all/t1"
        );
    }

    fn browser_hit(port: u16, path: &str) {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut reply = String::new();
        let _ = std::io::Read::read_to_string(&mut stream, &mut reply);
        assert!(reply.starts_with("HTTP/1.1 200 OK"));
    }

    #[test]
    fn listener_skips_noise_and_checks_state() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || {
            browser_hit(port, "/favicon.ico");
            browser_hit(port, "/?state=good&code=c1");
        });
        assert_eq!(wait_for_code(&listener, "good").unwrap(), "c1");
        browser.join().unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || browser_hit(port, "/?state=forged&code=c2"));
        assert!(wait_for_code(&listener, "good").is_err());
        browser.join().unwrap();
    }
}
