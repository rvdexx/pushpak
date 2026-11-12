use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, TimeZone};
use serde::Deserialize;
use serde_json::Value;

use crate::config::SlackConfig;

const KEYCHAIN_SERVICE: &str = "pushpak-slack";
const KEYCHAIN_ACCOUNT: &str = "user-token";
const API: &str = "https://slack.com/api";
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const USER_TOKEN_PREFIX: &str = "xoxp-";
const MAX_PER_QUERY: usize = 100;
const TEXT_LIMIT: usize = 400;
const ME: &str = "{me}";

#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub user_id: String,
    pub user: String,
    pub team: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlackMessage {
    pub id: String,
    pub url: String,
    pub place: String,
    pub from: String,
    pub when: String,
    pub text: String,
}

#[derive(Deserialize)]
struct Match {
    #[serde(default)]
    ts: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    user: String,
    #[serde(default)]
    permalink: String,
    #[serde(default)]
    channel: Channel,
    #[serde(default, rename = "type")]
    kind: String,
}

#[derive(Deserialize, Default)]
struct Channel {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    is_im: bool,
    #[serde(default)]
    is_mpim: bool,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(HTTP_TIMEOUT))
        .build()
        .into()
}

fn keychain() -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)?)
}

pub fn has_token() -> bool {
    keychain().and_then(|e| Ok(e.get_password()?)).is_ok()
}

fn token() -> Result<String> {
    keychain()?.get_password().context(
        "no Slack token saved. Run pushpak auth slack, or add it in Settings → Sources → Slack",
    )
}

pub fn logout() -> Result<bool> {
    match keychain()?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

pub fn save_token(raw: &str) -> Result<Identity> {
    let token = raw.trim();
    if !token.starts_with(USER_TOKEN_PREFIX) {
        bail!("that is not a Slack user token. It must start with {USER_TOKEN_PREFIX}");
    }
    let identity = auth_test(token)?;
    search(token, "to:me", 1)
        .context("the token works, but it cannot search. Add the search:read user scope")?;
    keychain()?.set_password(token)?;
    Ok(identity)
}

fn call(token: &str, method: &str, query: &[(&str, &str)]) -> Result<Value> {
    let mut request = agent()
        .get(format!("{API}/{method}"))
        .header("Authorization", format!("Bearer {token}"));
    for (key, value) in query {
        request = request.query(*key, *value);
    }
    let mut response = request
        .call()
        .with_context(|| format!("call Slack {method}"))?;
    let body: Value = response.body_mut().read_json()?;
    checked(method, body)
}

pub fn checked(method: &str, body: Value) -> Result<Value> {
    if body.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(body);
    }
    let error = body
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("unknown error");
    match error {
        "missing_scope" => bail!(
            "Slack {method} needs the {} scope",
            body.get("needed")
                .and_then(Value::as_str)
                .unwrap_or("search:read")
        ),
        "invalid_auth" | "not_authed" | "token_revoked" | "token_expired" | "account_inactive" => {
            bail!("the Slack token no longer works ({error}). Save a new one")
        }
        _ => bail!("Slack {method} failed: {error}"),
    }
}

pub fn auth_test(token: &str) -> Result<Identity> {
    identity(&call(token, "auth.test", &[])?)
}

pub fn identity(body: &Value) -> Result<Identity> {
    let text = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let identity = Identity {
        user_id: text("user_id"),
        user: text("user"),
        team: text("team"),
    };
    if identity.user_id.is_empty() {
        bail!("Slack auth.test did not name a user");
    }
    Ok(identity)
}

fn search(token: &str, query: &str, count: usize) -> Result<Value> {
    call(
        token,
        "search.messages",
        &[
            ("query", query),
            ("count", &count.to_string()),
            ("sort", "timestamp"),
            ("sort_dir", "desc"),
        ],
    )
}

pub fn queries(cfg: &SlackConfig, me: &str, since: DateTime<Local>) -> Vec<String> {
    let after = (since - chrono::Duration::days(1)).format("%Y-%m-%d");
    cfg.queries
        .iter()
        .map(|q| format!("{} after:{after}", q.replace(ME, me)))
        .collect()
}

pub fn recent_messages(cfg: &SlackConfig) -> Result<(Identity, Vec<SlackMessage>)> {
    let token = token()?;
    let me = auth_test(&token)?;
    let since = Local::now() - chrono::Duration::hours(cfg.lookback_hours as i64);
    let mut bodies = Vec::new();
    for query in queries(cfg, &me.user_id, since) {
        bodies.push(search(&token, &query, cfg.max_messages.min(MAX_PER_QUERY))?);
    }
    Ok((me, messages(&bodies, since, cfg.max_messages)))
}

pub fn messages(bodies: &[Value], since: DateTime<Local>, limit: usize) -> Vec<SlackMessage> {
    let mut seen = HashSet::new();
    let mut found: Vec<(f64, SlackMessage)> = bodies
        .iter()
        .filter_map(|body| body.pointer("/messages/matches")?.as_array())
        .flatten()
        .filter_map(|raw| serde_json::from_value::<Match>(raw.clone()).ok())
        .filter_map(|m| {
            let at: f64 = m.ts.parse().ok()?;
            (at >= since.timestamp() as f64).then_some((at, m))
        })
        .filter(|(_, m)| seen.insert((m.channel.id.clone(), m.ts.clone())))
        .map(|(at, m)| (at, summarize(m, at)))
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.into_iter().take(limit).map(|(_, m)| m).collect()
}

pub fn thread_ts(permalink: &str) -> Option<String> {
    permalink
        .split(['?', '&'])
        .find_map(|part| part.strip_prefix("thread_ts="))
        .map(str::to_string)
}

fn summarize(m: Match, at: f64) -> SlackMessage {
    let thread = thread_ts(&m.permalink).unwrap_or_else(|| m.ts.clone());
    let place = if m.channel.is_im || m.kind == "im" {
        "DM".to_string()
    } else if m.channel.is_mpim || m.kind == "mpim" {
        "group DM".to_string()
    } else {
        format!("#{}", m.channel.name)
    };
    let from = if m.username.is_empty() {
        m.user
    } else {
        m.username
    };
    let when = Local
        .timestamp_opt(at as i64, 0)
        .single()
        .map(|t| t.format("%a %H:%M").to_string())
        .unwrap_or_default();
    SlackMessage {
        id: format!("slack:{}:{thread}", m.channel.id),
        url: m.permalink,
        place,
        from,
        when,
        text: m.text.replace('\n', " ").chars().take(TEXT_LIMIT).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn search_body(matches: Value) -> Value {
        json!({ "ok": true, "query": "q", "messages": { "matches": matches, "total": 2 } })
    }

    #[test]
    fn auth_test_names_the_user_and_team() {
        let body = json!({ "ok": true, "user_id": "U01", "user": "sam", "team": "Acme" });
        let me = identity(&checked("auth.test", body).unwrap()).unwrap();
        assert_eq!(me.user_id, "U01");
        assert_eq!(me.team, "Acme");
    }

    #[test]
    fn slack_errors_become_plain_sentences() {
        let scope = checked(
            "search.messages",
            json!({ "ok": false, "error": "missing_scope", "needed": "search:read" }),
        );
        assert!(
            scope
                .unwrap_err()
                .to_string()
                .contains("needs the search:read scope")
        );
        let revoked = checked(
            "auth.test",
            json!({ "ok": false, "error": "token_revoked" }),
        );
        assert!(revoked.unwrap_err().to_string().contains("no longer works"));
    }

    #[test]
    fn queries_put_in_my_id_and_a_date_floor() {
        let cfg = SlackConfig::default();
        let since = Local.with_ymd_and_hms(2026, 11, 6, 9, 0, 0).unwrap();
        assert_eq!(
            queries(&cfg, "U01", since),
            vec!["<@U01> after:2026-11-05", "to:me after:2026-11-05"]
        );
    }

    #[test]
    fn matches_become_messages_with_thread_ids_newest_first() {
        let since = Local.timestamp_opt(1_700_000_000, 0).unwrap();
        let mention = json!({
            "ts": "1700000100.000200", "text": "can you\nlook?", "username": "sam",
            "permalink": "https://acme.slack.com/archives/C1/p1700000100000200?thread_ts=1700000050.000100&cid=C1",
            "channel": { "id": "C1", "name": "webapp" }
        });
        let dm = json!({
            "ts": "1700000200.000300", "text": "ping", "user": "U9", "type": "im",
            "permalink": "https://acme.slack.com/archives/D1/p1700000200000300",
            "channel": { "id": "D1", "name": "U01" }
        });
        let old = json!({
            "ts": "1600000000.000000", "text": "old", "channel": { "id": "C1", "name": "x" }
        });
        let bodies = [
            search_body(json!([mention, old])),
            search_body(json!([dm, mention])),
        ];
        let found = messages(&bodies, since, 40);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, "slack:D1:1700000200.000300");
        assert_eq!(found[0].place, "DM");
        assert_eq!(found[0].from, "U9");
        assert_eq!(found[1].id, "slack:C1:1700000050.000100");
        assert_eq!(found[1].place, "#webapp");
        assert_eq!(found[1].text, "can you look?");
        assert_eq!(messages(&bodies, since, 1).len(), 1);
    }

    #[test]
    fn a_token_that_is_not_a_user_token_is_refused_before_any_call() {
        let err = save_token("xoxb-bot-token").unwrap_err();
        assert!(err.to_string().contains("must start with xoxp-"));
    }
}
