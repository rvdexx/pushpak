use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::ops::BitOrAssign;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::config::GmailConfig;
use crate::gmail::ThreadSummary;

const KEYCHAIN_SERVICE: &str = "pushpak-gmail-imap";
const IMAP_PORT: u16 = 993;
const NETWORK_TIMEOUT: Duration = Duration::from_secs(30);
const SNIPPET_LIMIT: usize = 240;
const TEXT_BYTES: usize = 3000;
const HEADER_FIELDS: &str = "FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING";

#[derive(Debug, Default, PartialEq)]
pub struct Untagged {
    pub text: String,
    pub literals: Vec<Literal>,
}

#[derive(Debug, PartialEq)]
pub struct Literal {
    pub label: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub struct Fetched {
    pub uid: u32,
    pub thread_id: u64,
    pub flags: Vec<String>,
    pub header: Vec<u8>,
    pub text: Vec<u8>,
}

pub struct Session<S: Read + Write> {
    stream: BufReader<S>,
    next_tag: u32,
}

impl<S: Read + Write> Session<S> {
    pub fn new(stream: S) -> Result<Self> {
        let mut session = Self {
            stream: BufReader::new(stream),
            next_tag: 0,
        };
        let greeting = session.read_line()?;
        if !greeting.starts_with("* OK") {
            bail!("unexpected IMAP greeting: {}", greeting.trim());
        }
        Ok(session)
    }

    fn read_line(&mut self) -> Result<String> {
        let mut raw = Vec::new();
        let read = self.stream.read_until(b'\n', &mut raw)?;
        if read == 0 {
            bail!("the mail server closed the connection");
        }
        Ok(String::from_utf8_lossy(&raw)
            .trim_end_matches(['\r', '\n'])
            .to_string())
    }

    pub fn command(&mut self, command: &str) -> Result<Vec<Untagged>> {
        self.next_tag += 1;
        let tag = format!("c{}", self.next_tag);
        let stream = self.stream.get_mut();
        stream.write_all(format!("{tag} {command}\r\n").as_bytes())?;
        stream.flush()?;
        let mut responses = Vec::new();
        loop {
            let line = self.read_line()?;
            if let Some(status) = line.strip_prefix(&format!("{tag} ")) {
                if status.starts_with("OK") {
                    return Ok(responses);
                }
                bail!("{}", status.trim());
            }
            if line.starts_with('+') {
                bail!("the mail server asked for more input: {line}");
            }
            responses.push(self.with_literals(line)?);
        }
    }

    fn with_literals(&mut self, first: String) -> Result<Untagged> {
        let mut response = Untagged::default();
        let mut line = first;
        while let Some((before, size)) = literal_marker(&line) {
            let mut bytes = vec![0; size];
            self.stream.read_exact(&mut bytes)?;
            response.text.push_str(before);
            response.text.push_str(" {}");
            response.literals.push(Literal {
                label: literal_label(before),
                bytes,
            });
            line = self.read_line()?;
        }
        response.text.push_str(&line);
        Ok(response)
    }
}

fn literal_marker(line: &str) -> Option<(&str, usize)> {
    let open = line.rfind('{')?;
    let size = line.strip_suffix('}')?.get(open + 1..)?.parse().ok()?;
    Some((&line[..open], size))
}

fn literal_label(before: &str) -> String {
    let upper = before.to_uppercase();
    match upper.rfind("BODY[") {
        Some(at) => upper[at..].trim_end().to_string(),
        None => upper
            .trim_end()
            .rsplit(' ')
            .next()
            .unwrap_or_default()
            .to_string(),
    }
}

pub fn quote(raw: &str) -> String {
    format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn parse_search(responses: &[Untagged]) -> Vec<u32> {
    responses
        .iter()
        .filter_map(|r| r.text.strip_prefix("* SEARCH"))
        .flat_map(|rest| {
            rest.split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect::<Vec<u32>>()
        })
        .collect()
}

fn number_after(text: &str, key: &str) -> Option<u64> {
    let at = text.find(&format!("{key} "))? + key.len() + 1;
    text[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

fn flags_in(text: &str) -> Vec<String> {
    let Some(at) = text.find("FLAGS (") else {
        return Vec::new();
    };
    let rest = &text[at + "FLAGS (".len()..];
    rest[..rest.find(')').unwrap_or(rest.len())]
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

pub fn parse_fetch(responses: Vec<Untagged>) -> Vec<Fetched> {
    responses
        .into_iter()
        .filter(|r| r.text.contains(" FETCH ("))
        .filter_map(|r| {
            let uid = number_after(&r.text, "UID")? as u32;
            let thread_id = number_after(&r.text, "X-GM-THRID").unwrap_or(uid as u64);
            let flags = flags_in(&r.text);
            let mut header = Vec::new();
            let mut text = Vec::new();
            for literal in r.literals {
                if literal.label.starts_with("BODY[HEADER") {
                    header = literal.bytes;
                } else if literal.label.starts_with("BODY[TEXT]") {
                    text = literal.bytes;
                }
            }
            Some(Fetched {
                uid,
                thread_id,
                flags,
                header,
                text,
            })
        })
        .collect()
}

pub fn parse_headers(raw: &[u8]) -> HashMap<String, String> {
    let text = String::from_utf8_lossy(raw).replace("\r\n", "\n");
    let mut headers = HashMap::new();
    let mut current: Option<(String, String)> = None;
    for line in text.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = current.as_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, value)) = current.take() {
            headers.insert(name, decode_words(&value));
        }
        if let Some((name, value)) = line.split_once(':') {
            current = Some((name.trim().to_lowercase(), value.trim().to_string()));
        }
    }
    if let Some((name, value)) = current {
        headers.insert(name, decode_words(&value));
    }
    headers
}

pub fn decode_words(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    let mut last_was_word = false;
    while let Some(start) = rest.find("=?") {
        let Some(word) = parse_encoded_word(&rest[start..]) else {
            out.push_str(&rest[..start + 2]);
            rest = &rest[start + 2..];
            last_was_word = false;
            continue;
        };
        let gap = &rest[..start];
        if !(last_was_word && gap.trim().is_empty()) {
            out.push_str(gap);
        }
        out.push_str(&word.0);
        rest = &rest[start + word.1..];
        last_was_word = true;
    }
    out.push_str(rest);
    out
}

fn parse_encoded_word(text: &str) -> Option<(String, usize)> {
    let body = text.strip_prefix("=?")?;
    let mut parts = body.splitn(3, '?');
    let charset = parts.next()?.to_lowercase();
    let encoding = parts.next()?.to_uppercase();
    let tail = parts.next()?;
    let end = tail.find("?=")?;
    let data = &tail[..end];
    let bytes = match encoding.as_str() {
        "B" => STANDARD.decode(data).ok()?,
        "Q" => decode_quoted_printable(&data.replace('_', " ")),
        _ => return None,
    };
    let consumed = 2 + charset.len() + 1 + encoding.len() + 1 + end + 2;
    Some((decode_charset(&charset, &bytes), consumed))
}

fn decode_charset(charset: &str, bytes: &[u8]) -> String {
    match charset {
        "iso-8859-1" | "latin1" | "windows-1252" => bytes.iter().map(|&b| b as char).collect(),
        _ => String::from_utf8_lossy(bytes).to_string(),
    }
}

pub fn decode_quoted_printable(raw: &str) -> Vec<u8> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' {
            if bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n') {
                i += 3;
                continue;
            }
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            let hex = bytes
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok());
            if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn decode_base64_lenient(raw: &str) -> Vec<u8> {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let usable = compact.len() - compact.len() % 4;
    STANDARD.decode(&compact[..usable]).unwrap_or_default()
}

fn decode_body(body: &str, encoding: &str) -> String {
    match encoding.trim().to_lowercase().as_str() {
        "base64" => String::from_utf8_lossy(&decode_base64_lenient(body)).to_string(),
        "quoted-printable" => String::from_utf8_lossy(&decode_quoted_printable(body)).to_string(),
        _ => body.to_string(),
    }
}

fn strip_tags(html: &str) -> String {
    let without_blocks = remove_between(
        &remove_between(html, "<style", "</style>"),
        "<script",
        "</script>",
    );
    let mut out = String::with_capacity(without_blocks.len());
    let mut inside = false;
    for c in without_blocks.chars() {
        match c {
            '<' => inside = true,
            '>' => {
                inside = false;
                out.push(' ');
            }
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
}

fn remove_between(text: &str, open: &str, close: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::new();
    let mut cursor = 0;
    while let Some(start) = lower[cursor..].find(open).map(|i| i + cursor) {
        out.push_str(&text[cursor..start]);
        cursor = lower[start..]
            .find(close)
            .map(|i| i + start + close.len())
            .unwrap_or(text.len());
    }
    out.push_str(&text[cursor.min(text.len())..]);
    out
}

pub fn snippet(headers: &HashMap<String, String>, text: &[u8]) -> String {
    let raw = String::from_utf8_lossy(text).replace("\r\n", "\n");
    let content_type = headers
        .get("content-type")
        .map(|v| v.to_lowercase())
        .unwrap_or_default();
    let top_encoding = headers
        .get("content-transfer-encoding")
        .cloned()
        .unwrap_or_default();
    let readable = if content_type.starts_with("multipart/") {
        first_readable_part(&raw)
    } else {
        let decoded = decode_body(&raw, &top_encoding);
        if content_type.starts_with("text/html") {
            strip_tags(&decoded)
        } else {
            decoded
        }
    };
    let collapsed = readable.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(SNIPPET_LIMIT).collect()
}

fn first_readable_part(raw: &str) -> String {
    let mut html_fallback = None;
    let anchored = format!("\n{raw}");
    for part in anchored.split("\n--").skip(1) {
        let Some((head, body)) = part.split_once("\n\n") else {
            continue;
        };
        let head_map = parse_headers(
            head.split_once('\n')
                .map(|(_, h)| h)
                .unwrap_or(head)
                .as_bytes(),
        );
        let kind = head_map
            .get("content-type")
            .map(|v| v.to_lowercase())
            .unwrap_or_default();
        let encoding = head_map
            .get("content-transfer-encoding")
            .cloned()
            .unwrap_or_default();
        if kind.starts_with("multipart/") {
            let nested = first_readable_part(body);
            if !nested.is_empty() {
                return nested;
            }
        } else if kind.starts_with("text/plain") {
            return decode_body(body, &encoding);
        } else if kind.starts_with("text/html") && html_fallback.is_none() {
            html_fallback = Some(strip_tags(&decode_body(body, &encoding)));
        }
    }
    html_fallback.unwrap_or_default()
}

pub fn summarize(fetched: Vec<Fetched>, limit: usize) -> Vec<ThreadSummary> {
    let mut latest: HashMap<u64, Fetched> = HashMap::new();
    let mut unread: HashMap<u64, bool> = HashMap::new();
    let mut starred: HashMap<u64, bool> = HashMap::new();
    for message in fetched {
        let thread = message.thread_id;
        let is_unread = !message.flags.iter().any(|f| f == "\\Seen");
        let is_starred = message.flags.iter().any(|f| f == "\\Flagged");
        unread
            .entry(thread)
            .and_modify(|seen| seen.bitor_assign(is_unread))
            .or_insert(is_unread);
        starred
            .entry(thread)
            .and_modify(|seen| seen.bitor_assign(is_starred))
            .or_insert(is_starred);
        let newer = latest
            .get(&thread)
            .is_none_or(|kept| message.uid > kept.uid);
        if newer {
            latest.insert(thread, message);
        }
    }
    let mut threads: Vec<Fetched> = latest.into_values().collect();
    threads.sort_by_key(|m| std::cmp::Reverse(m.uid));
    threads
        .into_iter()
        .take(limit)
        .map(|m| {
            let headers = parse_headers(&m.header);
            ThreadSummary {
                id: format!("{:x}", m.thread_id),
                from: headers.get("from").cloned().unwrap_or_default(),
                subject: headers.get("subject").cloned().unwrap_or_default(),
                date: headers.get("date").cloned().unwrap_or_default(),
                snippet: snippet(&headers, &m.text),
                unread: unread.get(&m.thread_id).copied().unwrap_or(false),
                starred: starred.get(&m.thread_id).copied().unwrap_or(false),
            }
        })
        .collect()
}

pub fn read_threads<S: Read + Write>(
    session: &mut Session<S>,
    cfg: &GmailConfig,
) -> Result<Vec<ThreadSummary>> {
    session.command("EXAMINE INBOX")?;
    let mut uids =
        parse_search(&session.command(&format!("UID SEARCH X-GM-RAW {}", quote(&cfg.query)))?);
    uids.sort_unstable();
    let newest: Vec<String> = uids
        .iter()
        .rev()
        .take(cfg.max_threads as usize * 2)
        .map(u32::to_string)
        .collect();
    if newest.is_empty() {
        return Ok(Vec::new());
    }
    let fetch = format!(
        "UID FETCH {} (UID X-GM-THRID FLAGS BODY.PEEK[HEADER.FIELDS ({HEADER_FIELDS})] BODY.PEEK[TEXT]<0.{TEXT_BYTES}>)",
        newest.join(",")
    );
    let fetched = parse_fetch(session.command(&fetch)?);
    Ok(summarize(fetched, cfg.max_threads as usize))
}

type TlsStream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

fn connect(host: &str) -> Result<Session<TlsStream>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string())?;
    let connection = rustls::ClientConnection::new(Arc::new(config), name)?;
    let tcp = TcpStream::connect((host, IMAP_PORT))
        .with_context(|| format!("connect to {host}:{IMAP_PORT}"))?;
    tcp.set_read_timeout(Some(NETWORK_TIMEOUT))?;
    tcp.set_write_timeout(Some(NETWORK_TIMEOUT))?;
    Session::new(rustls::StreamOwned::new(connection, tcp))
}

fn login<S: Read + Write>(session: &mut Session<S>, account: &str, password: &str) -> Result<()> {
    session
        .command(&format!("LOGIN {} {}", quote(account), quote(password)))
        .map_err(|err| anyhow!("Gmail refused the app password: {err}"))?;
    Ok(())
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

pub fn normalize_app_password(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_whitespace()).collect()
}

pub fn save_login(cfg: &GmailConfig, raw_password: &str) -> Result<usize> {
    let password = normalize_app_password(raw_password);
    if password.is_empty() {
        bail!("no app password given");
    }
    let mut session = connect(&cfg.imap_host)?;
    login(&mut session, &cfg.account, &password)?;
    let found = read_threads(&mut session, cfg)?.len();
    let _ = session.command("LOGOUT");
    keychain(&cfg.account)?
        .set_password(&password)
        .context("save the app password in the macOS Keychain")?;
    Ok(found)
}

pub fn logout(cfg: &GmailConfig) -> Result<bool> {
    match keychain(&cfg.account)?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

pub fn recent_threads(cfg: &GmailConfig) -> Result<Vec<ThreadSummary>> {
    let password = keychain(&cfg.account)?.get_password().with_context(|| {
        format!(
            "no IMAP app password for {}; run pushpak auth gmail --imap",
            cfg.account
        )
    })?;
    let mut session = connect(&cfg.imap_host)?;
    login(&mut session, &cfg.account, &password)?;
    let threads = read_threads(&mut session, cfg)?;
    let _ = session.command("LOGOUT");
    Ok(threads)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Scripted {
        replies: Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl Read for Scripted {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.replies.read(buf)
        }
    }

    impl Write for Scripted {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.sent.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn session(script: &str) -> Session<Scripted> {
        Session::new(Scripted {
            replies: Cursor::new(script.as_bytes().to_vec()),
            sent: Vec::new(),
        })
        .unwrap()
    }

    fn sent(session: &Session<Scripted>) -> String {
        String::from_utf8_lossy(&session.stream.get_ref().sent).to_string()
    }

    const HEADER_A: &str = "From: Vendor <v@y.com>\r\nSubject: =?UTF-8?B?UmVuZXdhbCDinIU=?=\r\nDate: Tue, 3 Nov 2026\r\nContent-Type: text/plain\r\n\r\n";
    const TEXT_A: &str = "Please confirm the renewal by Friday.";

    fn fetch_line(
        seq: u32,
        uid: u32,
        thread: u64,
        flags: &str,
        header: &str,
        text: &str,
    ) -> String {
        format!(
            "* {seq} FETCH (UID {uid} X-GM-THRID {thread} FLAGS ({flags}) BODY[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] {{{}}}\r\n{header} BODY[TEXT]<0> {{{}}}\r\n{text})\r\n",
            header.len(),
            text.len()
        )
    }

    #[test]
    fn reads_threads_read_only_and_parses_literals() {
        let script = format!(
            "* OK Gimap ready\r\n* 3 EXISTS\r\nc1 OK [READ-ONLY] INBOX selected\r\n* SEARCH 7 9\r\nc2 OK SEARCH completed\r\n{}{}c3 OK Success\r\n",
            fetch_line(1, 7, 1784, "\\Seen", HEADER_A, "older message"),
            fetch_line(2, 9, 1784, "\\Flagged", HEADER_A, TEXT_A),
        );
        let mut s = session(&script);
        let cfg = GmailConfig::default();
        let threads = read_threads(&mut s, &cfg).unwrap();
        assert_eq!(threads.len(), 1);
        let t = &threads[0];
        assert_eq!(t.id, "6f8");
        assert_eq!(t.subject, "Renewal ✅");
        assert_eq!(t.from, "Vendor <v@y.com>");
        assert_eq!(t.snippet, TEXT_A);
        assert!(t.unread);
        assert!(t.starred);
        let commands = sent(&s);
        assert!(commands.starts_with("c1 EXAMINE INBOX\r\n"));
        assert!(commands.contains("c2 UID SEARCH X-GM-RAW \"in:inbox (is:unread OR is:starred)"));
        assert!(
            commands.contains("c3 UID FETCH 9,7 (UID X-GM-THRID FLAGS BODY.PEEK[HEADER.FIELDS")
        );
        assert!(!commands.contains("SELECT"));
        assert!(!commands.contains("STORE"));
    }

    #[test]
    fn empty_search_skips_fetch() {
        let mut s = session("* OK hi\r\nc1 OK selected\r\n* SEARCH\r\nc2 OK done\r\n");
        assert!(
            read_threads(&mut s, &GmailConfig::default())
                .unwrap()
                .is_empty()
        );
        assert!(!sent(&s).contains("FETCH"));
    }

    #[test]
    fn tagged_no_becomes_an_error_with_the_server_text() {
        let mut s =
            session("* OK hi\r\nc1 NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n");
        let err = login(&mut s, "a@b.c", "pw").unwrap_err().to_string();
        assert!(err.contains("Invalid credentials"));
        assert!(sent(&s).starts_with("c1 LOGIN \"a@b.c\" \"pw\""));
    }

    #[test]
    fn quoting_escapes_quotes_and_backslashes() {
        assert_eq!(quote(r#"a "b" \c"#), r#""a \"b\" \\c""#);
    }

    #[test]
    fn encoded_words_decode_and_join() {
        assert_eq!(
            decode_words("=?UTF-8?Q?caf=C3=A9_ok?= =?UTF-8?B?IQ==?= end"),
            "café ok! end"
        );
        assert_eq!(decode_words("=?ISO-8859-1?Q?Gr=FC=DFe?="), "Grüße");
        assert_eq!(decode_words("plain =? not a word"), "plain =? not a word");
    }

    #[test]
    fn headers_unfold_continuation_lines() {
        let headers = parse_headers(b"Subject: a long\r\n  subject line\r\nFrom: x@y\r\n");
        assert_eq!(headers["subject"], "a long subject line");
        assert_eq!(headers["from"], "x@y");
    }

    #[test]
    fn snippet_prefers_plain_text_part_and_decodes_it() {
        let mut headers = HashMap::new();
        headers.insert(
            "content-type".to_string(),
            "multipart/alternative; boundary=\"b1\"".to_string(),
        );
        let body = "--b1\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nHi Sam,=0A please re=\r\nview.\r\n--b1\r\nContent-Type: text/html\r\n\r\n<p>html</p>\r\n--b1--";
        assert_eq!(snippet(&headers, body.as_bytes()), "Hi Sam, please review.");
    }

    #[test]
    fn snippet_falls_back_to_html_and_handles_base64_tops() {
        let mut headers = HashMap::new();
        headers.insert(
            "content-type".to_string(),
            "multipart/alternative; boundary=b2".to_string(),
        );
        let html =
            "--b2\nContent-Type: text/html\n\n<style>p{}</style><p>Meeting&nbsp;moved</p>\n--b2--";
        assert_eq!(snippet(&headers, html.as_bytes()), "Meeting moved");
        let mut plain = HashMap::new();
        plain.insert("content-type".to_string(), "text/plain".to_string());
        plain.insert(
            "content-transfer-encoding".to_string(),
            "base64".to_string(),
        );
        assert_eq!(snippet(&plain, b"SGVsbG8gdGhlcmU=\r\n"), "Hello there");
    }

    #[test]
    fn app_password_spaces_are_removed() {
        assert_eq!(
            normalize_app_password(" abcd efgh ijkl mnop "),
            "abcdefghijklmnop"
        );
    }

    #[test]
    fn literal_labels_survive_spaces_in_field_lists() {
        assert_eq!(
            literal_label("* 1 FETCH (UID 4 BODY[HEADER.FIELDS (FROM SUBJECT)] "),
            "BODY[HEADER.FIELDS (FROM SUBJECT)]"
        );
        assert_eq!(literal_label(" BODY[TEXT]<0> "), "BODY[TEXT]<0>");
    }

    #[test]
    #[ignore = "needs the network"]
    fn live_gmail_greets_over_tls_and_rejects_a_fake_login() {
        let mut session = connect("imap.gmail.com").unwrap();
        let err = login(
            &mut session,
            "pushpak-probe@example.invalid",
            "not-a-password",
        )
        .unwrap_err()
        .to_string();
        assert!(err.starts_with("Gmail refused the app password"), "{err}");
        println!("server said: {err}");
    }
}
