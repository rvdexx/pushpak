use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use serde_json::{Value, json};
use tiny_http::{Header, Request, Response, Server};

pub mod chat;
pub mod push;
pub mod setup;
pub mod snapshot;

use crate::config::WebConfig;
use crate::model::Autonomy;
use crate::server::Incoming;
use crate::store::Store;
use snapshot::Snapshot;

const BOARD_ANSWER_WAIT: Duration = Duration::from_secs(10);
const STREAM_STEP: Duration = Duration::from_secs(1);
const KEEP_ALIVE_EVERY: Duration = Duration::from_secs(15);
const SCREEN_LINES: usize = 60;
const CHAT_LIMIT: usize = 400;
const TRANSCRIPT_LOOKUP_EVERY: Duration = Duration::from_secs(5);
const BODY_LIMIT: u64 = 64 * 1024;
const LOGIN_HEADER: &str = "Tailscale-User-Login";
const TOKEN_HEADER: &str = "X-Pushpak-Token";
const TOKEN_MARK: &str = "{{PUSHPAK_TOKEN}}";
const CONTENT_POLICY: &str = "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const APP_CSS: &str = include_str!("../web/app.css");
const SERVICE_WORKER: &str = include_str!("../web/sw.js");
const MANIFEST: &str = include_str!("../web/manifest.webmanifest");
const ICON_180: &[u8] = include_bytes!("../web/icon-180.png");
const ICON_192: &[u8] = include_bytes!("../web/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../web/icon-512.png");
const LOGO: &[u8] = include_bytes!("../web/logo.png");

#[derive(Clone, Debug, PartialEq)]
pub enum WebCommand {
    Decide {
        approval_id: String,
        allow: bool,
        note: String,
    },
    Start {
        card_id: String,
    },
    Stop {
        card_id: String,
    },
    Close {
        card_id: String,
    },
    Reply {
        card_id: String,
        text: String,
    },
    NewCard {
        idea: String,
        start: bool,
        board: Option<String>,
    },
    Refresh {
        board: Option<String>,
    },
    Autonomy {
        mode: Autonomy,
        board: Option<String>,
    },
    Account {
        email: String,
    },
    AccountAuto {
        strategy: Option<crate::accounts::Strategy>,
        switch_at: Option<u32>,
    },
    Subscribe {
        subscription: Value,
    },
    TestPush,
    AfterRestart {
        resume: bool,
    },
}

pub type WebReply = std::result::Result<String, String>;

pub struct Hub {
    published: Mutex<Arc<Snapshot>>,
    changed: Condvar,
}

impl Hub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            published: Mutex::new(Arc::new(Snapshot::default())),
            changed: Condvar::new(),
        })
    }

    pub fn publish(&self, mut fresh: Snapshot) -> Option<Arc<Snapshot>> {
        let mut current = self.published.lock().unwrap_or_else(|e| e.into_inner());
        fresh.version = current.version;
        if *current.as_ref() == fresh {
            return None;
        }
        fresh.version += 1;
        let old = std::mem::replace(&mut *current, Arc::new(fresh));
        self.changed.notify_all();
        Some(old)
    }

    pub fn current(&self) -> Arc<Snapshot> {
        self.published
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn wait_newer(&self, seen: u64, timeout: Duration) -> Arc<Snapshot> {
        let current = self.published.lock().unwrap_or_else(|e| e.into_inner());
        let (current, _) = self
            .changed
            .wait_timeout_while(current, timeout, |snap| snap.version == seen)
            .unwrap_or_else(|e| e.into_inner());
        current.clone()
    }
}

pub type Capture = fn(&str, usize) -> Result<String>;

pub struct Context {
    pub cfg: WebConfig,
    pub hub: Arc<Hub>,
    pub events: Sender<Incoming>,
    pub db_file: PathBuf,
    pub token: String,
    pub capture: Capture,
    pub chats: chat::Chats,
    pub claude_dirs: Vec<PathBuf>,
}

impl Context {
    pub fn new(cfg: WebConfig, hub: Arc<Hub>, events: Sender<Incoming>, db_file: PathBuf) -> Self {
        Self {
            cfg,
            hub,
            events,
            db_file,
            token: uuid::Uuid::new_v4().simple().to_string(),
            capture: crate::tmux::capture,
            chats: chat::Chats::default(),
            claude_dirs: chat::default_claude_dirs(),
        }
    }
}

pub fn start(ctx: Context) -> Result<SocketAddr> {
    let address = format!("127.0.0.1:{}", ctx.cfg.port);
    let server = Server::http(&address)
        .map_err(|err| anyhow!("{err}"))
        .with_context(|| format!("listen on {address} (is another program using the port?)"))?;
    let bound = server
        .server_addr()
        .to_ip()
        .context("the web server has no IP address")?;
    let ctx = Arc::new(ctx);
    thread::spawn(move || {
        for request in server.incoming_requests() {
            let ctx = ctx.clone();
            thread::spawn(move || serve(&ctx, request));
        }
    });
    Ok(bound)
}

#[derive(Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Reply {
    fn json(status: u16, value: &Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: value.to_string().into_bytes(),
        }
    }

    fn error(status: u16, message: &str) -> Self {
        Self::json(status, &json!({ "error": message }))
    }

    fn text(content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            content_type,
            body: body.into(),
        }
    }
}

pub struct WebRequest<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub token: Option<&'a str>,
    pub body: &'a str,
}

fn serve(ctx: &Context, mut request: Request) {
    let host = header(&request, "Host");
    let login = header(&request, LOGIN_HEADER);
    let token = header(&request, TOKEN_HEADER);
    if let Err(reason) = check_caller(&ctx.cfg, host.as_deref(), login.as_deref()) {
        respond(request, Reply::error(403, reason));
        return;
    }
    let url = request.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let method = request.method().as_str().to_string();
    if method == "GET" && path == "/api/events" {
        stream(ctx, request, query_value(query, "watch"));
        return;
    }
    let mut body = String::new();
    if method == "POST"
        && request
            .as_reader()
            .take(BODY_LIMIT)
            .read_to_string(&mut body)
            .is_err()
    {
        respond(request, Reply::error(400, "the request body is not text"));
        return;
    }
    let reply = route(
        ctx,
        &WebRequest {
            method: &method,
            path,
            token: token.as_deref(),
            body: &body,
        },
    );
    respond(request, reply);
}

fn header(request: &Request, name: &'static str) -> Option<String> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_string())
}

fn respond(request: Request, reply: Reply) {
    let mut response = Response::from_data(reply.body).with_status_code(reply.status);
    for (name, value) in [
        ("Content-Type", reply.content_type),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        ("Content-Security-Policy", CONTENT_POLICY),
    ] {
        if let Ok(header) = Header::from_bytes(name, value) {
            response.add_header(header);
        }
    }
    let _ = request.respond(response);
}

pub fn check_caller(
    cfg: &WebConfig,
    host: Option<&str>,
    login: Option<&str>,
) -> std::result::Result<(), &'static str> {
    if cfg.host.trim().is_empty() || cfg.allowed_login.trim().is_empty() {
        return Err("pushpak web is not set up; run pushpak web setup on the Mac");
    }
    let expected_host = cfg.host.trim().trim_end_matches('.');
    let host = host.unwrap_or_default();
    let host_name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    if !host_name.eq_ignore_ascii_case(expected_host) {
        return Err("this address is not the Mac's tailnet name");
    }
    match login {
        None => Err("no Tailscale login on the request; open it through tailscale serve"),
        Some(login) if login.trim().eq_ignore_ascii_case(cfg.allowed_login.trim()) => Ok(()),
        Some(_) => Err("this Tailscale login is not allowed"),
    }
}

pub fn route(ctx: &Context, request: &WebRequest) -> Reply {
    match request.method {
        "GET" => get(ctx, request.path),
        "POST" => {
            if request.token != Some(ctx.token.as_str()) {
                return Reply::error(403, "missing or old page token; reload the page");
            }
            match command_for(request.path, request.body) {
                Ok(command) => send_command(ctx, command),
                Err(reply) => reply,
            }
        }
        _ => Reply::error(405, "method not allowed"),
    }
}

fn get(ctx: &Context, path: &str) -> Reply {
    match path {
        "/" | "/index.html" => Reply::text(
            "text/html; charset=utf-8",
            INDEX_HTML.replace(TOKEN_MARK, &ctx.token),
        ),
        "/app.js" => Reply::text("text/javascript; charset=utf-8", APP_JS),
        "/app.css" => Reply::text("text/css; charset=utf-8", APP_CSS),
        "/sw.js" => Reply::text("text/javascript; charset=utf-8", SERVICE_WORKER),
        "/manifest.webmanifest" => Reply::text("application/manifest+json", MANIFEST),
        "/icon-180.png" => Reply::text("image/png", ICON_180),
        "/icon-192.png" => Reply::text("image/png", ICON_192),
        "/icon-512.png" => Reply::text("image/png", ICON_512),
        "/logo.png" => Reply::text("image/png", LOGO),
        "/api/state" => Reply::json(200, &state_json(&ctx.hub.current(), &ctx.cfg)),
        _ => match card_path(path) {
            Some((id, "")) => card_detail(ctx, &id),
            Some((id, "screen")) => screen(ctx, &id),
            Some((id, "chat")) => chat_reply(ctx, &id),
            _ => Reply::error(404, "not found"),
        },
    }
}

fn state_json(snapshot: &Snapshot, cfg: &WebConfig) -> Value {
    let mut value = serde_json::to_value(snapshot).unwrap_or_default();
    value["vapid_key"] = json!(cfg.push.then(push::public_key_b64).flatten());
    value
}

fn card_detail(ctx: &Context, id: &str) -> Reply {
    let found = Store::open(&ctx.db_file).and_then(|store| snapshot::card_detail(&store, id));
    match found {
        Ok(Some(detail)) => Reply::json(200, &serde_json::to_value(detail).unwrap_or_default()),
        Ok(None) => Reply::error(404, "no such card"),
        Err(err) => Reply::error(500, &format!("{err:#}")),
    }
}

fn screen(ctx: &Context, id: &str) -> Reply {
    let snapshot = ctx.hub.current();
    let Some(window) = snapshot.windows.get(id) else {
        return Reply::error(404, "this card has no worker window");
    };
    match (ctx.capture)(window, SCREEN_LINES) {
        Ok(text) => Reply::json(200, &json!({ "id": id, "text": text })),
        Err(err) => Reply::error(502, &format!("could not read the worker screen: {err:#}")),
    }
}

fn transcript_of(ctx: &Context, id: &str) -> Option<PathBuf> {
    let card = Store::open(&ctx.db_file).ok()?.card(id).ok()??;
    chat::find_transcript(&ctx.claude_dirs, card.session_id.as_deref()?)
}

fn chat_json(
    ctx: &Context,
    id: &str,
    transcript: &std::path::Path,
) -> Option<(Value, (usize, usize))> {
    let (total, messages) = ctx.chats.latest(transcript, CHAT_LIMIT).ok()?;
    let failed = messages.iter().filter(|message| message.failed).count();
    let value = json!({ "id": id, "total": total, "messages": messages });
    Some((value, (total, failed)))
}

fn chat_reply(ctx: &Context, id: &str) -> Reply {
    let empty = json!({ "id": id, "total": 0, "messages": [] });
    let Some(transcript) = transcript_of(ctx, id) else {
        return Reply::json(200, &empty);
    };
    match chat_json(ctx, id, &transcript) {
        Some((value, _)) => Reply::json(200, &value),
        None => Reply::json(200, &empty),
    }
}

fn card_path(path: &str) -> Option<(String, &str)> {
    let rest = path.strip_prefix("/api/cards/")?;
    let (raw_id, action) = rest.split_once('/').unwrap_or((rest, ""));
    let id = percent_decode(raw_id)?;
    (!id.is_empty()).then_some((id, action))
}

fn percent_decode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = raw.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(if bytes[at] == b'+' { b' ' } else { bytes[at] });
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn query_value(query: &str, name: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .and_then(|(_, value)| percent_decode(value))
        .filter(|value| !value.is_empty())
}

fn command_for(path: &str, body: &str) -> std::result::Result<WebCommand, Reply> {
    let fields: Value = if body.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(body).map_err(|_| Reply::error(400, "the body is not JSON"))?
    };
    let text = |name: &str| {
        fields
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let flag = |name: &str| fields.get(name).and_then(Value::as_bool);
    let board = fields
        .get("board")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string);
    if let Some(raw_id) = path.strip_prefix("/api/approvals/") {
        let approval_id = percent_decode(raw_id).ok_or_else(|| Reply::error(400, "bad id"))?;
        let allow =
            flag("allow").ok_or_else(|| Reply::error(400, "allow must be true or false"))?;
        return Ok(WebCommand::Decide {
            approval_id,
            allow,
            note: text("note"),
        });
    }
    if let Some((card_id, action)) = card_path(path) {
        return match action {
            "start" => Ok(WebCommand::Start { card_id }),
            "stop" => Ok(WebCommand::Stop { card_id }),
            "close" => Ok(WebCommand::Close { card_id }),
            "reply" => Ok(WebCommand::Reply {
                card_id,
                text: text("text"),
            }),
            _ => Err(Reply::error(404, "not found")),
        };
    }
    match path {
        "/api/cards" => Ok(WebCommand::NewCard {
            idea: text("idea"),
            start: flag("start").unwrap_or(false),
            board,
        }),
        "/api/refresh" => Ok(WebCommand::Refresh { board }),
        "/api/autonomy" => Autonomy::parse(&text("mode"))
            .map(|mode| WebCommand::Autonomy { mode, board })
            .ok_or_else(|| Reply::error(400, "mode must be ask, autopilot or autonomous")),
        "/api/account" => Ok(WebCommand::Account {
            email: text("email"),
        }),
        "/api/account/auto" => auto_switch_command(&text("mode"), fields.get("switch_at")),
        "/api/push/subscribe" => fields
            .get("subscription")
            .filter(|s| s.is_object())
            .cloned()
            .map(|subscription| WebCommand::Subscribe { subscription })
            .ok_or_else(|| Reply::error(400, "subscription is missing")),
        "/api/push/test" => Ok(WebCommand::TestPush),
        "/api/restart" => flag("resume")
            .map(|resume| WebCommand::AfterRestart { resume })
            .ok_or_else(|| Reply::error(400, "resume must be true or false")),
        _ => Err(Reply::error(404, "not found")),
    }
}

const SWITCH_AT_RANGE: std::ops::RangeInclusive<u64> = 50..=99;
const AUTO_OFF: &str = "off";

fn auto_switch_command(
    mode: &str,
    switch_at: Option<&Value>,
) -> std::result::Result<WebCommand, Reply> {
    let strategy = match mode {
        AUTO_OFF => None,
        other => Some(crate::accounts::Strategy::parse(other).ok_or_else(|| {
            Reply::error(
                400,
                "mode must be off, best, consume_first or next_available",
            )
        })?),
    };
    let switch_at = match switch_at {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .filter(|pct| SWITCH_AT_RANGE.contains(pct))
                .ok_or_else(|| {
                    Reply::error(400, "switch_at must be a whole number from 50 to 99")
                })? as u32,
        ),
    };
    Ok(WebCommand::AccountAuto {
        strategy,
        switch_at,
    })
}

fn send_command(ctx: &Context, command: WebCommand) -> Reply {
    let (reply, answer) = mpsc::channel();
    if ctx.events.send(Incoming::Web { command, reply }).is_err() {
        return Reply::error(503, "the board has stopped");
    }
    match answer.recv_timeout(BOARD_ANSWER_WAIT) {
        Ok(Ok(message)) => Reply::json(200, &json!({ "ok": true, "message": message })),
        Ok(Err(message)) => Reply::error(409, &message),
        Err(_) => Reply::error(504, "the board did not answer in time"),
    }
}

fn stream(ctx: &Context, request: Request, watch: Option<String>) {
    let mut out = request.into_writer();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\nX-Accel-Buffering: no\r\n\r\nretry: 3000\n\n";
    if out
        .write_all(head.as_bytes())
        .and_then(|_| out.flush())
        .is_err()
    {
        return;
    }
    let mut seen = None;
    let mut last_screen: HashMap<String, String> = HashMap::new();
    let mut quiet_since = Instant::now();
    let mut transcript: Option<PathBuf> = None;
    let mut transcript_looked_at: Option<Instant> = None;
    let mut chat_seen = None;
    loop {
        let snapshot = ctx.hub.wait_newer(seen.unwrap_or(u64::MAX), STREAM_STEP);
        let mut chunk = String::new();
        if seen != Some(snapshot.version) {
            seen = Some(snapshot.version);
            let data = state_json(&snapshot, &ctx.cfg);
            chunk.push_str(&format!("event: snapshot\ndata: {data}\n\n"));
        }
        if let Some(id) = &watch
            && let Some(window) = snapshot.windows.get(id)
            && let Ok(text) = (ctx.capture)(window, SCREEN_LINES)
            && last_screen.get(id) != Some(&text)
        {
            let data = json!({ "id": id, "text": text });
            chunk.push_str(&format!("event: screen\ndata: {data}\n\n"));
            last_screen.insert(id.clone(), text);
        }
        if let Some(id) = &watch {
            let lookup_due =
                transcript_looked_at.is_none_or(|at| at.elapsed() >= TRANSCRIPT_LOOKUP_EVERY);
            if transcript.is_none() && lookup_due {
                transcript_looked_at = Some(Instant::now());
                transcript = transcript_of(ctx, id);
            }
            if let Some(path) = &transcript
                && let Some((data, signature)) = chat_json(ctx, id, path)
                && chat_seen != Some(signature)
            {
                chat_seen = Some(signature);
                chunk.push_str(&format!("event: chat\ndata: {data}\n\n"));
            }
        }
        if chunk.is_empty() && quiet_since.elapsed() >= KEEP_ALIVE_EVERY {
            chunk.push_str(": keep-alive\n\n");
        }
        if chunk.is_empty() {
            continue;
        }
        quiet_since = Instant::now();
        if out
            .write_all(chunk.as_bytes())
            .and_then(|_| out.flush())
            .is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpStream;

    fn cfg() -> WebConfig {
        WebConfig {
            enabled: true,
            port: 0,
            host: "mac.tail.ts.net".into(),
            allowed_login: "dex@example.com".into(),
            push: false,
        }
    }

    fn fake_capture(window: &str, _lines: usize) -> Result<String> {
        Ok(format!("screen of {window}"))
    }

    fn context() -> (Context, mpsc::Receiver<Incoming>) {
        let (tx, rx) = mpsc::channel();
        let mut ctx = Context::new(cfg(), Hub::new(), tx, PathBuf::from("/nonexistent/db"));
        ctx.capture = fake_capture;
        (ctx, rx)
    }

    fn post<'a>(ctx: &'a Context, path: &'a str, body: &'a str) -> WebRequest<'a> {
        WebRequest {
            method: "POST",
            path,
            token: Some(&ctx.token),
            body,
        }
    }

    #[test]
    fn only_the_allowed_login_on_the_tailnet_name_gets_in() {
        let cfg = cfg();
        let host = Some("mac.tail.ts.net");
        assert!(check_caller(&cfg, host, Some("dex@example.com")).is_ok());
        assert!(check_caller(&cfg, Some("MAC.tail.ts.net:443"), Some("Dex@Example.com")).is_ok());
        assert!(check_caller(&cfg, host, None).is_err());
        assert!(check_caller(&cfg, host, Some("eve@example.com")).is_err());
        assert!(check_caller(&cfg, Some("127.0.0.1:7878"), Some("dex@example.com")).is_err());
        assert!(check_caller(&cfg, Some("evil.com"), Some("dex@example.com")).is_err());
        let unset = WebConfig::default();
        assert!(check_caller(&unset, host, Some("dex@example.com")).is_err());
    }

    #[test]
    fn a_post_without_the_page_token_is_refused() {
        let (ctx, rx) = context();
        let mut request = post(&ctx, "/api/refresh", "");
        request.token = None;
        assert_eq!(route(&ctx, &request).status, 403);
        request.token = Some("old");
        assert_eq!(route(&ctx, &request).status, 403);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_page_carries_the_token() {
        let (ctx, _rx) = context();
        let page = route(
            &ctx,
            &WebRequest {
                method: "GET",
                path: "/",
                token: None,
                body: "",
            },
        );
        let html = String::from_utf8(page.body).unwrap();
        assert!(html.contains(&ctx.token));
        assert!(!html.contains(TOKEN_MARK));
    }

    fn command_sent(path: &str, body: &str) -> WebCommand {
        let (ctx, rx) = context();
        let ctx = Arc::new(ctx);
        let path = path.to_string();
        let body = body.to_string();
        let asker = {
            let ctx = ctx.clone();
            thread::spawn(move || route(&ctx, &post(&ctx, &path, &body)))
        };
        let Ok(Incoming::Web { command, reply }) = rx.recv() else {
            panic!("expected a web command");
        };
        reply.send(Ok("done".into())).unwrap();
        let answer = asker.join().unwrap();
        assert_eq!(answer.status, 200);
        let value: Value = serde_json::from_slice(&answer.body).unwrap();
        assert_eq!(value["message"], "done");
        command
    }

    #[test]
    fn each_post_route_sends_its_command() {
        assert_eq!(
            command_sent(
                "/api/approvals/a%201",
                r#"{"allow": false, "note": "shorter"}"#
            ),
            WebCommand::Decide {
                approval_id: "a 1".into(),
                allow: false,
                note: "shorter".into()
            }
        );
        let id = "github:acme/webapp#412";
        let encoded = "github%3Aacme%2Fwebapp%23412";
        for (action, expected) in [
            ("start", WebCommand::Start { card_id: id.into() }),
            ("stop", WebCommand::Stop { card_id: id.into() }),
            ("close", WebCommand::Close { card_id: id.into() }),
        ] {
            assert_eq!(
                command_sent(&format!("/api/cards/{encoded}/{action}"), ""),
                expected
            );
        }
        assert_eq!(
            command_sent(&format!("/api/cards/{encoded}/reply"), r#"{"text": "yes"}"#),
            WebCommand::Reply {
                card_id: id.into(),
                text: "yes".into()
            }
        );
        assert_eq!(
            command_sent("/api/cards", r#"{"idea": "fix it", "start": true}"#),
            WebCommand::NewCard {
                idea: "fix it".into(),
                start: true,
                board: None,
            }
        );
        assert_eq!(
            command_sent("/api/refresh", ""),
            WebCommand::Refresh { board: None }
        );
        assert_eq!(
            command_sent("/api/restart", r#"{"resume": true}"#),
            WebCommand::AfterRestart { resume: true }
        );
        assert_eq!(
            command_sent("/api/restart", r#"{"resume": false}"#),
            WebCommand::AfterRestart { resume: false }
        );
        assert_eq!(
            command_sent("/api/refresh", r#"{"board": "work"}"#),
            WebCommand::Refresh {
                board: Some("work".into())
            }
        );
        assert_eq!(
            command_sent("/api/autonomy", r#"{"mode": "autopilot"}"#),
            WebCommand::Autonomy {
                mode: Autonomy::Autopilot,
                board: None,
            }
        );
        assert_eq!(
            command_sent("/api/cards", r#"{"idea": "x", "board": " work "}"#),
            WebCommand::NewCard {
                idea: "x".into(),
                start: false,
                board: Some("work".into()),
            }
        );
        assert_eq!(
            command_sent("/api/account", r#"{"email": "a@b.c"}"#),
            WebCommand::Account {
                email: "a@b.c".into()
            }
        );
        assert_eq!(
            command_sent(
                "/api/account/auto",
                r#"{"mode": "consume_first", "switch_at": 90}"#
            ),
            WebCommand::AccountAuto {
                strategy: Some(crate::accounts::Strategy::ConsumeFirst),
                switch_at: Some(90)
            }
        );
        assert_eq!(
            command_sent("/api/account/auto", r#"{"mode": "off"}"#),
            WebCommand::AccountAuto {
                strategy: None,
                switch_at: None
            }
        );
        assert_eq!(
            command_sent("/api/account", r#"{"email": "a@b.c"}"#),
            WebCommand::Account {
                email: "a@b.c".into()
            }
        );
        assert_eq!(
            command_sent(
                "/api/push/subscribe",
                r#"{"subscription": {"endpoint": "e"}}"#
            ),
            WebCommand::Subscribe {
                subscription: json!({"endpoint": "e"})
            }
        );
    }

    #[test]
    fn a_refused_action_comes_back_as_an_error() {
        let (ctx, rx) = context();
        let ctx = Arc::new(ctx);
        let asker = {
            let ctx = ctx.clone();
            thread::spawn(move || route(&ctx, &post(&ctx, "/api/refresh", "")))
        };
        let Ok(Incoming::Web { reply, .. }) = rx.recv() else {
            panic!("expected a web command");
        };
        reply.send(Err("already running".into())).unwrap();
        let answer = asker.join().unwrap();
        assert_eq!(answer.status, 409);
        assert!(
            String::from_utf8(answer.body)
                .unwrap()
                .contains("already running")
        );
    }

    #[test]
    fn bad_bodies_are_refused_before_the_board() {
        let (ctx, rx) = context();
        assert_eq!(
            route(&ctx, &post(&ctx, "/api/approvals/a", "{}")).status,
            400
        );
        assert_eq!(
            route(&ctx, &post(&ctx, "/api/autonomy", r#"{"mode":"x"}"#)).status,
            400
        );
        assert_eq!(route(&ctx, &post(&ctx, "/api/refresh", "nope")).status, 400);
        assert_eq!(
            route(&ctx, &post(&ctx, "/api/account/auto", r#"{"mode":"fast"}"#)).status,
            400
        );
        assert_eq!(
            route(
                &ctx,
                &post(
                    &ctx,
                    "/api/account/auto",
                    r#"{"mode":"best","switch_at":20}"#
                )
            )
            .status,
            400
        );
        assert_eq!(route(&ctx, &post(&ctx, "/api/nothing", "")).status, 404);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn publishing_the_same_board_twice_keeps_the_version() {
        let hub = Hub::new();
        let board = Snapshot {
            autonomy: "ask".into(),
            ..Default::default()
        };
        assert!(hub.publish(board.clone()).is_some());
        assert_eq!(hub.current().version, 1);
        assert!(hub.publish(board.clone()).is_none());
        assert_eq!(hub.current().version, 1);
        let changed = Snapshot {
            autonomy: "autopilot".into(),
            ..board
        };
        let old = hub.publish(changed).unwrap();
        assert_eq!(old.autonomy, "ask");
        assert_eq!(hub.current().version, 2);
    }

    #[test]
    fn the_worker_screen_is_read_from_its_window() {
        let (ctx, _rx) = context();
        let mut board = Snapshot::default();
        board.windows.insert("c".into(), "pushpak-c".into());
        ctx.hub.publish(board);
        let reply = get(&ctx, "/api/cards/c/screen");
        let value: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(value["text"], "screen of pushpak-c");
        assert_eq!(get(&ctx, "/api/cards/other/screen").status, 404);
    }

    fn read_event(reader: &mut BufReader<TcpStream>) -> (String, String) {
        let (mut name, mut data) = (String::new(), String::new());
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() && !name.is_empty() {
                return (name, data);
            }
            if let Some(rest) = line.strip_prefix("event: ") {
                name = rest.to_string();
            } else if let Some(rest) = line.strip_prefix("data: ") {
                data = rest.to_string();
            }
        }
    }

    #[test]
    fn the_event_stream_sends_a_new_snapshot_after_a_change() {
        let (ctx, _rx) = context();
        let hub = ctx.hub.clone();
        let mut board = Snapshot {
            autonomy: "ask".into(),
            ..Default::default()
        };
        board.windows.insert("c".into(), "pushpak-c".into());
        hub.publish(board.clone());
        let address = start(ctx).unwrap();
        let mut socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            socket,
            "GET /api/events?watch=c HTTP/1.1\r\nHost: mac.tail.ts.net\r\n{LOGIN_HEADER}: dex@example.com\r\n\r\n"
        )
        .unwrap();
        let mut reader = BufReader::new(socket);
        let mut status = String::new();
        reader.read_line(&mut status).unwrap();
        assert!(status.starts_with("HTTP/1.1 200"), "{status}");
        let mut seen = HashMap::new();
        for _ in 0..2 {
            let (name, data) = read_event(&mut reader);
            seen.insert(name, data);
        }
        assert!(seen["snapshot"].contains(r#""autonomy":"ask""#));
        assert!(seen["screen"].contains("screen of pushpak-c"));
        hub.publish(Snapshot {
            autonomy: "autonomous".into(),
            ..board
        });
        let (name, data) = read_event(&mut reader);
        assert_eq!(name, "snapshot");
        assert!(data.contains(r#""autonomy":"autonomous""#));
        assert!(data.contains(r#""version":2"#));
    }

    #[test]
    fn requests_without_the_login_header_get_403_over_http() {
        let (ctx, _rx) = context();
        let address = start(ctx).unwrap();
        let mut socket = TcpStream::connect(address).unwrap();
        write!(
            socket,
            "GET /api/state HTTP/1.1\r\nHost: mac.tail.ts.net\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut status = String::new();
        BufReader::new(socket).read_line(&mut status).unwrap();
        assert!(status.starts_with("HTTP/1.1 403"), "{status}");
    }
}
