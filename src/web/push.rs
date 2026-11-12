use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::Serialize;
use serde_json::Value;
use web_push_native::WebPushBuilder;
use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike, ES256KeyPair};

use super::snapshot::Snapshot;
use crate::store::Store;

const KEYCHAIN_SERVICE: &str = "pushpak-webpush";
const KEYCHAIN_ACCOUNT: &str = "vapid";
pub const SUBSCRIPTIONS_SETTING: &str = "web:push_subscriptions";
const MAX_SUBSCRIPTIONS: usize = 5;
const PUSH_VALID_FOR: Duration = Duration::from_secs(60 * 60);
const SEND_TIMEOUT: Duration = Duration::from_secs(20);
const AUTH_SECRET_LEN: usize = 16;
const GONE: [u16; 2] = [404, 410];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub url: String,
    pub tag: String,
}

impl Notice {
    pub fn test() -> Self {
        Self {
            title: "Pushpak".into(),
            body: "Test notification. Notifications from the board reach this phone.".into(),
            url: "/".into(),
            tag: "test".into(),
        }
    }
}

fn with_board(board: Option<&str>, title: String) -> String {
    match board {
        Some(name) => format!("[{name}] {title}"),
        None => title,
    }
}

pub fn notices_between(old: &Snapshot, new: &Snapshot) -> Vec<Notice> {
    if old.version == 0 {
        return Vec::new();
    }
    let mut notices = Vec::new();
    let known: HashSet<&str> = old.approvals.iter().map(|a| a.id.as_str()).collect();
    let mut asked_cards = HashSet::new();
    for approval in new
        .approvals
        .iter()
        .filter(|a| !known.contains(a.id.as_str()))
    {
        asked_cards.insert(approval.card_id.as_str());
        let tool = approval.tool.rsplit("__").next().unwrap_or(&approval.tool);
        notices.push(Notice {
            title: with_board(
                approval.board_name.as_deref(),
                format!("Approval: {}", approval.card_title),
            ),
            body: format!("Wants to use {tool}"),
            url: format!("/#approval/{}", encode(&approval.id)),
            tag: format!("approval-{}", approval.id),
        });
    }
    for card in &new.cards {
        let before = old.cards.iter().find(|c| c.id == card.id).map(|c| c.column);
        if before == Some(card.column) || before.is_none() {
            continue;
        }
        let title = match card.column {
            "needs_you" if !asked_cards.contains(card.id.as_str()) => "Needs you",
            "review" => "Finished, ready for review",
            _ => continue,
        };
        notices.push(Notice {
            title: with_board(
                card.board_name.as_deref(),
                format!("{title}: {}", card.title),
            ),
            body: card.step.clone().unwrap_or_default(),
            url: format!("/#card/{}", encode(&card.id)),
            tag: format!("card-{}", card.id),
        });
    }
    if let (Some(before), Some(after)) = (&old.account, &new.account)
        && before.email != after.email
    {
        notices.push(Notice {
            title: format!("Switched account to {}", after.label),
            body: format!("{} was near its limit", before.label),
            url: "/".into(),
            tag: "account".into(),
        });
    }
    notices
}

fn encode(raw: &str) -> String {
    raw.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn keychain() -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)?)
}

fn load_or_make_key() -> Result<ES256KeyPair> {
    let entry = keychain()?;
    match entry.get_password() {
        Ok(saved) => {
            let raw = STANDARD
                .decode(saved.trim())
                .context("saved push key is not base64")?;
            ES256KeyPair::from_bytes(&raw).map_err(|err| anyhow!("saved push key: {err}"))
        }
        Err(keyring::Error::NoEntry) => {
            let fresh = ES256KeyPair::generate();
            entry
                .set_password(&STANDARD.encode(fresh.to_bytes()))
                .context("save the push key in the Keychain")?;
            Ok(fresh)
        }
        Err(err) => Err(err).context("read the push key from the Keychain"),
    }
}

fn key() -> Option<&'static ES256KeyPair> {
    static KEY: OnceLock<Option<ES256KeyPair>> = OnceLock::new();
    KEY.get_or_init(|| load_or_make_key().ok()).as_ref()
}

pub fn public_key_b64() -> Option<String> {
    key().map(public_key_of)
}

fn public_key_of(pair: &ES256KeyPair) -> String {
    URL_SAFE_NO_PAD.encode(pair.public_key().public_key().to_bytes_uncompressed())
}

pub fn saved_subscriptions(store: &Store) -> Vec<Value> {
    store
        .setting(SUBSCRIPTIONS_SETTING)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
        .unwrap_or_default()
}

fn save_subscriptions(store: &Store, list: &[Value]) -> Result<()> {
    store.set_setting(SUBSCRIPTIONS_SETTING, &serde_json::to_string(list)?)
}

pub fn add_subscription(store: &Store, subscription: Value) -> Result<()> {
    builder_for(&subscription)?;
    let endpoint = subscription["endpoint"].clone();
    let mut list: Vec<Value> = saved_subscriptions(store)
        .into_iter()
        .filter(|s| s["endpoint"] != endpoint)
        .collect();
    list.push(subscription);
    let keep_from = list.len().saturating_sub(MAX_SUBSCRIPTIONS);
    save_subscriptions(store, &list[keep_from..])
}

fn builder_for(subscription: &Value) -> Result<WebPushBuilder> {
    let endpoint = subscription["endpoint"]
        .as_str()
        .filter(|e| e.starts_with("https://"))
        .context("the subscription endpoint is not an https address")?;
    let auth_len = subscription["keys"]["auth"]
        .as_str()
        .and_then(|a| URL_SAFE_NO_PAD.decode(a.trim_end_matches('=')).ok())
        .map(|bytes| bytes.len());
    if auth_len != Some(AUTH_SECRET_LEN) {
        anyhow::bail!("the subscription auth secret is not 16 bytes");
    }
    let mut cleaned = serde_json::json!({
        "endpoint": endpoint,
        "keys": {
            "auth": subscription["keys"]["auth"].as_str().unwrap_or_default().trim_end_matches('='),
            "p256dh": subscription["keys"]["p256dh"].as_str().unwrap_or_default().trim_end_matches('='),
        },
    });
    cleaned["expirationTime"] = Value::Null;
    serde_json::from_value(cleaned).context("the subscription keys are not valid")
}

pub fn build_request(
    subscription: &Value,
    pair: &ES256KeyPair,
    contact: &str,
    notice: &Notice,
) -> Result<ureq::http::Request<Vec<u8>>> {
    let payload = serde_json::to_vec(notice)?;
    builder_for(subscription)?
        .with_valid_duration(PUSH_VALID_FOR)
        .with_vapid(pair, contact)
        .build(payload)
        .map_err(|err| anyhow!("encrypt the push message: {err}"))
}

pub struct Pusher {
    tx: Sender<Notice>,
}

impl Pusher {
    pub fn start(db_file: PathBuf, contact: String) -> Self {
        let (tx, rx) = mpsc::channel::<Notice>();
        std::thread::spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(SEND_TIMEOUT))
                .build()
                .into();
            for notice in rx {
                let Some(pair) = key() else { continue };
                let Ok(store) = Store::open(&db_file) else {
                    continue;
                };
                let _ = send_to_all(&agent, &store, pair, &contact, &notice);
            }
        });
        Self { tx }
    }

    pub fn send(&self, notice: Notice) {
        let _ = self.tx.send(notice);
    }
}

fn send_to_all(
    agent: &ureq::Agent,
    store: &Store,
    pair: &ES256KeyPair,
    contact: &str,
    notice: &Notice,
) -> Result<()> {
    let list = saved_subscriptions(store);
    let mut kept = Vec::with_capacity(list.len());
    for subscription in list {
        let request = build_request(&subscription, pair, contact, notice)?;
        let gone = agent
            .run(request)
            .map(|response| GONE.contains(&response.status().as_u16()))
            .unwrap_or(false);
        if !gone {
            kept.push(subscription);
        }
    }
    save_subscriptions(store, &kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::snapshot::{AccountView, ApprovalView, CardView};
    use web_push_native::p256::SecretKey;
    use web_push_native::p256::elliptic_curve::sec1::ToEncodedPoint;

    fn card(column: &'static str) -> CardView {
        CardView {
            id: "github:r#1".into(),
            title: "Fix login".into(),
            column,
            ..Default::default()
        }
    }

    fn board(version: u64, cards: Vec<CardView>, approvals: Vec<ApprovalView>) -> Snapshot {
        Snapshot {
            version,
            cards,
            approvals,
            ..Default::default()
        }
    }

    #[test]
    fn a_new_approval_sends_one_notice_without_the_draft() {
        let old = board(3, vec![card("running")], vec![]);
        let approval = ApprovalView {
            id: "a1".into(),
            card_id: "github:r#1".into(),
            card_title: "Fix login".into(),
            tool: "mcp__claude_ai_Slack__slack_send_message".into(),
            input: "secret draft".into(),
            ..Default::default()
        };
        let new = board(4, vec![card("needs_you")], vec![approval]);
        let notices = notices_between(&old, &new);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].title, "Approval: Fix login");
        assert_eq!(notices[0].body, "Wants to use slack_send_message");
        assert_eq!(notices[0].url, "/#approval/a1");
        assert!(
            !serde_json::to_string(&notices[0])
                .unwrap()
                .contains("secret")
        );
    }

    #[test]
    fn titles_name_the_board_when_there_are_several() {
        let old = board(1, vec![card("running")], vec![]);
        let approval = ApprovalView {
            id: "a2".into(),
            card_title: "Fix login".into(),
            board_name: Some("Work".into()),
            ..Default::default()
        };
        let new = board(2, vec![card("running")], vec![approval]);
        assert_eq!(
            notices_between(&old, &new)[0].title,
            "[Work] Approval: Fix login"
        );
    }

    #[test]
    fn moves_to_needs_you_and_review_and_account_switches_are_sent() {
        let old = board(3, vec![card("running")], vec![]);
        let needs = board(4, vec![card("needs_you")], vec![]);
        assert_eq!(
            notices_between(&old, &needs)[0].title,
            "Needs you: Fix login"
        );
        assert_eq!(
            notices_between(&old, &needs)[0].url,
            "/#card/github%3Ar%231"
        );
        let review = board(4, vec![card("review")], vec![]);
        assert!(
            notices_between(&old, &review)[0]
                .title
                .starts_with("Finished")
        );
        let done = board(4, vec![card("done")], vec![]);
        assert!(notices_between(&old, &done).is_empty());
        let account = |email: &str| AccountView {
            email: email.into(),
            label: email.into(),
            ..Default::default()
        };
        let mut before = board(3, vec![], vec![]);
        before.account = Some(account("a@x"));
        let mut after = board(4, vec![], vec![]);
        after.account = Some(account("b@x"));
        assert_eq!(
            notices_between(&before, &after)[0].title,
            "Switched account to b@x"
        );
    }

    #[test]
    fn the_first_snapshot_after_start_sends_nothing() {
        let old = board(0, vec![], vec![]);
        let new = board(1, vec![card("needs_you")], vec![]);
        assert!(notices_between(&old, &new).is_empty());
    }

    #[test]
    fn the_push_request_is_signed_and_decrypts_to_the_notice() {
        let phone_secret = SecretKey::from_slice(&[7u8; 32]).unwrap();
        let phone_public = phone_secret.public_key().to_encoded_point(false);
        let auth = [9u8; 16];
        let subscription = serde_json::json!({
            "endpoint": "https://web.push.apple.com/QAbc",
            "expirationTime": 12345,
            "keys": {
                "p256dh": URL_SAFE_NO_PAD.encode(phone_public.as_bytes()),
                "auth": URL_SAFE_NO_PAD.encode(auth),
            }
        });
        let pair = ES256KeyPair::generate();
        let notice = Notice::test();
        let request = build_request(&subscription, &pair, "https://mac.ts.net", &notice).unwrap();
        assert_eq!(request.uri(), "https://web.push.apple.com/QAbc");
        assert_eq!(request.headers()["content-encoding"], "aes128gcm");
        assert_eq!(request.headers()["ttl"], "3600");
        let authorization = request.headers()["authorization"].to_str().unwrap();
        assert!(authorization.starts_with("vapid t="));
        assert!(authorization.ends_with(&format!("k={}", public_key_of(&pair))));
        let plain = web_push_native::decrypt(
            request.body().clone(),
            &phone_secret,
            &web_push_native::Auth::clone_from_slice(&auth),
        )
        .unwrap();
        let sent: Notice = serde_json::from_slice::<Value>(&plain)
            .map(|v| Notice {
                title: v["title"].as_str().unwrap().into(),
                body: v["body"].as_str().unwrap().into(),
                url: v["url"].as_str().unwrap().into(),
                tag: v["tag"].as_str().unwrap().into(),
            })
            .unwrap();
        assert_eq!(sent, notice);
    }

    #[test]
    fn broken_subscriptions_are_refused_and_good_ones_replace_their_old_copy() {
        let store = Store::open_in_memory().unwrap();
        let bad_auth =
            serde_json::json!({"endpoint": "https://e", "keys": {"auth": "AA", "p256dh": "x"}});
        assert!(add_subscription(&store, bad_auth).is_err());
        let plain_http = serde_json::json!({"endpoint": "http://e", "keys": {}});
        assert!(add_subscription(&store, plain_http).is_err());
        let phone = SecretKey::from_slice(&[7u8; 32]).unwrap().public_key();
        let good = |endpoint: &str| {
            serde_json::json!({
                "endpoint": endpoint,
                "keys": {
                    "p256dh": URL_SAFE_NO_PAD.encode(phone.to_encoded_point(false).as_bytes()),
                    "auth": URL_SAFE_NO_PAD.encode([1u8; 16]),
                }
            })
        };
        add_subscription(&store, good("https://a")).unwrap();
        add_subscription(&store, good("https://a")).unwrap();
        add_subscription(&store, good("https://b")).unwrap();
        let saved = saved_subscriptions(&store);
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[1]["endpoint"], "https://b");
    }
}
