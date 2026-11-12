use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const POLL_STEP: Duration = Duration::from_millis(100);
const LIVE_STATUS: &str = "ok";
pub const FIVE_HOUR: &str = "5h";
pub const SEVEN_DAY: &str = "7d";

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub pct: f64,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelWindow {
    pub name: String,
    pub window: Window,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub status: String,
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
    pub models: Vec<ModelWindow>,
    pub age_secs: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    #[default]
    Best,
    ConsumeFirst,
    NextAvailable,
}

impl Strategy {
    pub const ALL: [Strategy; 3] = [
        Strategy::Best,
        Strategy::ConsumeFirst,
        Strategy::NextAvailable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Strategy::Best => "best",
            Strategy::ConsumeFirst => "consume_first",
            Strategy::NextAvailable => "next_available",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|s| s.as_str() == text.trim().replace('-', "_"))
    }
}

impl Usage {
    pub fn is_live(&self) -> bool {
        self.status == LIVE_STATUS
    }

    pub fn binding(&self) -> Option<(f64, &'static str)> {
        let five = self.five_hour.as_ref().map(|w| (w.pct, FIVE_HOUR));
        let seven = self.seven_day.as_ref().map(|w| (w.pct, SEVEN_DAY));
        match (five, seven) {
            (Some(a), Some(b)) => Some(if b.0 > a.0 { b } else { a }),
            (one, other) => one.or(other),
        }
    }

    pub fn status_label(&self) -> String {
        match self.status.as_str() {
            LIVE_STATUS => "live".into(),
            "relogin_required" => "sign in again".into(),
            "token_expired" => "token expired".into(),
            "keychain_unavailable" => "Keychain locked".into(),
            other => other.replace('_', " "),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub number: u32,
    pub email: String,
    pub org: String,
    pub default_login: bool,
    pub usage: Usage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunAs {
    pub runner: PathBuf,
    pub email: String,
}

impl RunAs {
    pub fn args(&self) -> Vec<String> {
        vec!["run".into(), self.email.clone(), "--".into()]
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawList {
    #[serde(default)]
    accounts: Vec<RawAccount>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAccount {
    number: u32,
    email: String,
    #[serde(default)]
    organization_name: Option<String>,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    usage_status: String,
    #[serde(default)]
    usage: Option<RawUsage>,
    #[serde(default)]
    last_good_usage: Option<RawUsage>,
    #[serde(default)]
    last_good_age_seconds: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawUsage {
    #[serde(default)]
    five_hour: Option<RawWindow>,
    #[serde(default)]
    seven_day: Option<RawWindow>,
    #[serde(default)]
    scoped: Vec<RawScoped>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawScoped {
    name: String,
    pct: f64,
    #[serde(default)]
    resets_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWindow {
    pct: f64,
    #[serde(default)]
    resets_at: Option<String>,
}

fn reset_time(raw: Option<String>) -> Option<DateTime<Utc>> {
    raw.and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
        .map(|at| at.with_timezone(&Utc))
}

fn window(raw: Option<RawWindow>) -> Option<Window> {
    raw.map(|w| Window {
        pct: w.pct,
        resets_at: reset_time(w.resets_at),
    })
}

fn model_windows(scoped: Vec<RawScoped>) -> Vec<ModelWindow> {
    scoped
        .into_iter()
        .map(|raw| ModelWindow {
            name: raw.name,
            window: Window {
                pct: raw.pct,
                resets_at: reset_time(raw.resets_at),
            },
        })
        .collect()
}

pub fn parse_list(text: &str) -> Result<Vec<Account>> {
    let start = text.find('{').context("claude-swap gave no JSON")?;
    let raw: RawList =
        serde_json::from_str(&text[start..]).context("claude-swap JSON has a new shape")?;
    Ok(raw
        .accounts
        .into_iter()
        .map(|a| {
            let live = a.usage_status == LIVE_STATUS && a.usage.is_some();
            let (shown, age) = if live {
                (a.usage, Some(0.0))
            } else {
                (a.last_good_usage, a.last_good_age_seconds)
            };
            let (five_hour, seven_day, models) = shown
                .map(|u| {
                    (
                        window(u.five_hour),
                        window(u.seven_day),
                        model_windows(u.scoped),
                    )
                })
                .unwrap_or_default();
            Account {
                number: a.number,
                email: a.email,
                org: a.organization_name.unwrap_or_default(),
                default_login: a.active,
                usage: Usage {
                    status: a.usage_status,
                    five_hour,
                    seven_day,
                    models,
                    age_secs: age,
                },
            }
        })
        .collect())
}

pub fn list(runner: &Path) -> Result<Vec<Account>> {
    let mut child = Command::new(runner)
        .args(["list", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("start claude-swap")?;
    let mut stdout = child.stdout.take().context("no stdout")?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + LIST_TIMEOUT;
    while child.try_wait()?.is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            bail!("claude-swap did not answer in {} s", LIST_TIMEOUT.as_secs());
        }
        std::thread::sleep(POLL_STEP);
    }
    parse_list(&reader.join().unwrap_or_default())
}

fn has_room(account: &Account, threshold: f64) -> Option<f64> {
    if !account.usage.is_live() {
        return None;
    }
    account
        .usage
        .binding()
        .map(|(pct, _)| pct)
        .filter(|pct| *pct < threshold)
}

fn weekly_reset(account: &Account) -> Option<DateTime<Utc>> {
    account.usage.seven_day.as_ref()?.resets_at
}

pub fn pick_next<'a>(
    accounts: &'a [Account],
    current: Option<&str>,
    threshold: f64,
    strategy: Strategy,
) -> Option<&'a Account> {
    let others = || {
        accounts
            .iter()
            .filter(move |a| Some(a.email.as_str()) != current)
            .filter_map(move |a| has_room(a, threshold).map(|pct| (pct, a)))
    };
    match strategy {
        Strategy::Best => others().min_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, a)| a),
        Strategy::ConsumeFirst => others()
            .min_by(|x, y| {
                let soonest = |a: &Account| weekly_reset(a).map_or(i64::MAX, |at| at.timestamp());
                soonest(x.1).cmp(&soonest(y.1)).then(x.0.total_cmp(&y.0))
            })
            .map(|(_, a)| a),
        Strategy::NextAvailable => {
            let after = current
                .and_then(|email| accounts.iter().find(|a| a.email == email))
                .map_or(0, |a| a.number);
            let ring = |a: &Account| (a.number <= after, a.number);
            others().min_by_key(|(_, a)| ring(a)).map(|(_, a)| a)
        }
    }
}

pub fn resets_sooner<'a>(
    accounts: &'a [Account],
    active: &Account,
    threshold: f64,
) -> Option<&'a Account> {
    let active_reset = weekly_reset(active)?;
    pick_next(
        accounts,
        Some(&active.email),
        threshold,
        Strategy::ConsumeFirst,
    )
    .filter(|candidate| weekly_reset(candidate).is_some_and(|at| at < active_reset))
}

pub fn label(names: &BTreeMap<String, String>, email: &str) -> String {
    names
        .get(email)
        .cloned()
        .unwrap_or_else(|| email.to_string())
}

pub fn age_text(secs: f64) -> String {
    let minutes = (secs / 60.0) as u64;
    match minutes {
        0..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const SAMPLE: &str = r#"{
      "schemaVersion": 1,
      "activeAccountNumber": 1,
      "accounts": [
        { "number": 1, "email": "me@alpha.com", "organizationName": "Org", "active": true,
          "usageStatus": "ok",
          "usage": { "fiveHour": { "pct": 34.0, "resetsAt": "2026-11-06T09:00:00+00:00" },
                     "sevenDay": { "pct": 12.0, "resetsAt": "2026-11-10T09:00:00+00:00" } },
          "lastGoodUsage": null },
        { "number": 2, "email": "me@beta.com", "usageStatus": "relogin_required", "usage": null,
          "lastGoodUsage": { "fiveHour": { "pct": 0.0 }, "sevenDay": { "pct": 32.0 } },
          "lastGoodAgeSeconds": 188531.8 },
        { "number": 3, "email": "me@beta.net", "usageStatus": "ok",
          "usage": { "fiveHour": { "pct": 5.0 }, "sevenDay": { "pct": 23.0 } } }
      ]
    }"#;

    pub fn sample() -> Vec<Account> {
        parse_list(SAMPLE).unwrap()
    }

    #[test]
    fn live_and_stale_accounts_are_read_from_claude_swap() {
        let accounts = sample();
        assert_eq!(accounts.len(), 3);
        let first = &accounts[0];
        assert!(first.usage.is_live());
        assert!(first.default_login);
        assert!(!accounts[1].default_login);
        assert_eq!(first.usage.binding(), Some((34.0, FIVE_HOUR)));
        assert!(first.usage.five_hour.as_ref().unwrap().resets_at.is_some());
        let stale = &accounts[1];
        assert!(!stale.usage.is_live());
        assert_eq!(stale.usage.binding(), Some((32.0, SEVEN_DAY)));
        assert_eq!(stale.usage.status_label(), "sign in again");
        assert_eq!(stale.usage.age_secs, Some(188531.8));
    }

    #[test]
    fn text_before_the_json_is_skipped() {
        let noisy = format!("Launching Account-1\n{SAMPLE}");
        assert_eq!(parse_list(&noisy).unwrap().len(), 3);
        assert!(parse_list("no json here").is_err());
    }

    #[test]
    fn the_next_account_is_the_least_used_live_one_below_the_threshold() {
        let accounts = sample();
        let next = pick_next(&accounts, Some("me@alpha.com"), 95.0, Strategy::Best).unwrap();
        assert_eq!(next.email, "me@beta.net");
        assert_eq!(
            pick_next(&accounts, Some("me@beta.net"), 95.0, Strategy::Best)
                .unwrap()
                .email,
            "me@alpha.com"
        );
        assert!(pick_next(&accounts, Some("me@alpha.com"), 20.0, Strategy::Best).is_none());
    }

    fn live(number: u32, email: &str, used: f64, weekly_reset: &str) -> Account {
        let resets_at = DateTime::parse_from_rfc3339(weekly_reset)
            .ok()
            .map(|at| at.with_timezone(&Utc));
        Account {
            number,
            email: email.into(),
            org: String::new(),
            default_login: false,
            usage: Usage {
                status: LIVE_STATUS.into(),
                five_hour: None,
                seven_day: Some(Window {
                    pct: used,
                    resets_at,
                }),
                models: Vec::new(),
                age_secs: Some(0.0),
            },
        }
    }

    fn ring() -> Vec<Account> {
        vec![
            live(1, "one@x", 10.0, "2026-11-20T00:00:00Z"),
            live(2, "two@x", 50.0, "2026-11-14T00:00:00Z"),
            live(3, "three@x", 99.0, "2026-11-13T00:00:00Z"),
            live(4, "four@x", 30.0, "2026-11-16T00:00:00Z"),
        ]
    }

    #[test]
    fn consume_first_picks_the_account_whose_week_resets_soonest() {
        let accounts = ring();
        let next = pick_next(&accounts, Some("one@x"), 90.0, Strategy::ConsumeFirst).unwrap();
        assert_eq!(next.email, "two@x");
    }

    #[test]
    fn next_available_rotates_by_slot_and_skips_full_accounts() {
        let accounts = ring();
        let pick = |from| {
            pick_next(&accounts, Some(from), 90.0, Strategy::NextAvailable)
                .unwrap()
                .email
                .clone()
        };
        assert_eq!(pick("two@x"), "four@x");
        assert_eq!(pick("four@x"), "one@x");
        assert_eq!(pick("one@x"), "two@x");
    }

    #[test]
    fn an_account_with_a_sooner_weekly_reset_is_found_early() {
        let accounts = ring();
        assert_eq!(
            resets_sooner(&accounts, &accounts[0], 90.0).unwrap().email,
            "two@x"
        );
        assert!(resets_sooner(&accounts, &accounts[1], 90.0).is_none());
    }

    #[test]
    fn strategies_read_claude_swap_spelling() {
        assert_eq!(
            Strategy::parse("consume-first"),
            Some(Strategy::ConsumeFirst)
        );
        assert_eq!(
            Strategy::parse("next_available"),
            Some(Strategy::NextAvailable)
        );
        assert_eq!(Strategy::parse("best"), Some(Strategy::Best));
        assert_eq!(Strategy::parse("fast"), None);
    }

    #[test]
    fn per_model_weekly_limits_are_read() {
        let text = r#"{"accounts": [{"number": 1, "email": "a@b", "usageStatus": "ok",
            "usage": {"fiveHour": {"pct": 1.0}, "sevenDay": {"pct": 2.0},
                      "scoped": [{"name": "Fable", "pct": 40.0, "resetsAt": "2026-11-18T06:00:00+00:00"}]}}]}"#;
        let accounts = parse_list(text).unwrap();
        let models = &accounts[0].usage.models;
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "Fable");
        assert_eq!(models[0].window.pct, 40.0);
        assert!(models[0].window.resets_at.is_some());
    }

    #[test]
    fn accounts_are_named_by_email_unless_given_a_name() {
        let names = BTreeMap::from([("me@beta.com".to_string(), "work".to_string())]);
        assert_eq!(label(&names, "me@alpha.com"), "me@alpha.com");
        assert_eq!(label(&names, "me@beta.com"), "work");
    }

    #[test]
    fn ages_are_short() {
        assert_eq!(age_text(90.0), "1m");
        assert_eq!(age_text(7_200.0), "2h");
        assert_eq!(age_text(204_719.8), "2d");
    }

    #[test]
    fn run_as_puts_the_account_before_the_claude_arguments() {
        let run = RunAs {
            runner: "/bin/cswap".into(),
            email: "me@alpha.com".into(),
        };
        assert_eq!(run.args(), ["run", "me@alpha.com", "--"]);
    }
}
