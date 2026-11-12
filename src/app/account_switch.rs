use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use anyhow::Result;

use super::App;
use crate::accounts::{self, Account, RunAs};
use crate::apps::{self, AppState, CLAUDE_SWAP, ExternalApp};

pub(super) const ACTIVE_ACCOUNT_SETTING: &str = "account:active";
const SWITCH_COOLDOWN: Duration = Duration::from_secs(600);
const MINUTE: u64 = 60;

pub(super) struct Poll {
    cswap: AppState,
    accounts: Result<Vec<Account>>,
}

pub struct AccountState {
    pub cswap: Option<AppState>,
    pub accounts: Vec<Account>,
    pub saved: Option<String>,
    pub polling: bool,
    pub last_error: Option<String>,
    pub(super) runner: Option<std::path::PathBuf>,
    polled_at: Option<Instant>,
    last_switch: Option<Instant>,
    warned_all_full: bool,
    tx: Sender<Poll>,
    rx: Receiver<Poll>,
}

impl AccountState {
    pub(super) fn new(saved: Option<String>, runner: Option<std::path::PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            cswap: None,
            accounts: Vec::new(),
            saved,
            polling: false,
            last_error: None,
            runner,
            polled_at: None,
            last_switch: None,
            warned_all_full: false,
            tx,
            rx,
        }
    }
}

pub(super) fn cswap_binary(cfg: &crate::config::Config) -> String {
    cfg.accounts
        .cswap_command
        .clone()
        .unwrap_or_else(|| CLAUDE_SWAP.binary().to_string())
}

pub fn saved_run_as(
    cfg: &crate::config::Config,
    store: &crate::store::Store,
) -> Result<Option<RunAs>> {
    if !cfg.accounts.enabled {
        return Ok(None);
    }
    let email = store
        .setting(ACTIVE_ACCOUNT_SETTING)?
        .filter(|email| !email.is_empty());
    let runner = apps::locate(&cswap_binary(cfg));
    Ok(email
        .zip(runner)
        .map(|(email, runner)| RunAs { runner, email }))
}

impl App {
    pub fn active_account(&self) -> Option<&Account> {
        let state = &self.accounts;
        match &state.saved {
            Some(email) => state.accounts.iter().find(|a| &a.email == email),
            None => state.accounts.iter().find(|a| a.default_login),
        }
    }

    pub fn active_email(&self) -> Option<String> {
        self.accounts
            .saved
            .clone()
            .or_else(|| self.active_account().map(|a| a.email.clone()))
    }

    pub fn account_label(&self, email: &str) -> String {
        accounts::label(&self.cfg.accounts.names, email)
    }

    pub fn accounts_ready(&self) -> bool {
        self.cfg.accounts.enabled && self.accounts.runner.is_some()
    }

    pub(super) fn sync_run_as(&mut self) {
        let run_as = match (&self.accounts.runner, &self.accounts.saved) {
            (Some(runner), Some(email)) if self.cfg.accounts.enabled => Some(RunAs {
                runner: runner.clone(),
                email: email.clone(),
            }),
            _ => None,
        };
        self.cfg.accounts.run_as = run_as;
    }

    pub fn poll_accounts(&mut self) {
        if !self.cfg.accounts.enabled || self.accounts.polling {
            return;
        }
        self.accounts.polling = true;
        self.accounts.polled_at = Some(Instant::now());
        let binary = cswap_binary(&self.cfg);
        let tx = self.accounts.tx.clone();
        std::thread::spawn(move || {
            let cswap = apps::detect(&CLAUDE_SWAP, Some(&binary));
            let accounts = match cswap.path() {
                Some(path) => accounts::list(path),
                None => Ok(Vec::new()),
            };
            let _ = tx.send(Poll { cswap, accounts });
        });
    }

    pub(super) fn tick_accounts(&mut self) {
        let due = self.accounts.polled_at.is_none_or(|at| {
            at.elapsed() >= Duration::from_secs(self.cfg.accounts.poll_minutes.max(1) * MINUTE)
        });
        if due {
            self.poll_accounts();
        }
        while let Ok(poll) = self.accounts.rx.try_recv() {
            self.apply_poll(poll);
        }
    }

    pub(super) fn apply_poll(&mut self, poll: Poll) {
        self.accounts.polling = false;
        self.accounts.runner = poll.cswap.path().map(std::path::Path::to_path_buf);
        self.remember_app_state(CLAUDE_SWAP.key(), poll.cswap.clone());
        self.accounts.cswap = Some(poll.cswap);
        match poll.accounts {
            Ok(list) => {
                self.accounts.accounts = list;
                self.accounts.last_error = None;
            }
            Err(err) => self.accounts.last_error = Some(format!("{err:#}")),
        }
        let saved_is_gone = self.accounts.saved.as_ref().is_some_and(|email| {
            !self.accounts.accounts.is_empty()
                && !self.accounts.accounts.iter().any(|a| &a.email == email)
        });
        if saved_is_gone {
            self.accounts.saved = None;
            let _ = self.store.set_setting(ACTIVE_ACCOUNT_SETTING, "");
        }
        self.sync_run_as();
        self.switch_if_near_limit();
    }

    pub fn switch_if_near_limit(&mut self) {
        if !self.cfg.accounts.auto_switch || !self.accounts_ready() {
            return;
        }
        let threshold = f64::from(self.cfg.accounts.switch_at);
        let Some(active) = self.active_account().cloned() else {
            return;
        };
        let Some((used, window)) = active.usage.binding() else {
            return;
        };
        let strategy = self.cfg.accounts.switch_strategy;
        let cooling = self
            .accounts
            .last_switch
            .is_some_and(|at| at.elapsed() < SWITCH_COOLDOWN);
        if !active.usage.is_live() || used < threshold {
            self.accounts.warned_all_full = false;
            if strategy == accounts::Strategy::ConsumeFirst && !cooling {
                self.move_to_sooner_reset(&active, threshold);
            }
            return;
        }
        if cooling {
            return;
        }
        let next = accounts::pick_next(
            &self.accounts.accounts,
            Some(&active.email),
            threshold,
            strategy,
        )
        .map(|a| a.email.clone());
        match next {
            Some(email) => {
                let reason = format!(
                    "{} reached {used:.0}% of its {window} limit",
                    self.account_label(&active.email)
                );
                if let Err(err) = self.set_active_account(&email, Some(&reason)) {
                    self.say(format!("Could not switch account: {err:#}"));
                }
            }
            None if !self.accounts.warned_all_full => {
                self.accounts.warned_all_full = true;
                self.say(format!(
                    "All Claude accounts are near their limit; staying on {}",
                    self.account_label(&active.email)
                ));
            }
            None => {}
        }
    }

    fn move_to_sooner_reset(&mut self, active: &Account, threshold: f64) {
        if !active.usage.is_live() {
            return;
        }
        let Some(email) = accounts::resets_sooner(&self.accounts.accounts, active, threshold)
            .map(|a| a.email.clone())
        else {
            return;
        };
        let reason = format!(
            "its weekly limit resets before {}'s, so it is used first",
            self.account_label(&active.email)
        );
        if let Err(err) = self.set_active_account(&email, Some(&reason)) {
            self.say(format!("Could not switch account: {err:#}"));
        }
    }

    pub fn set_active_account(&mut self, email: &str, reason: Option<&str>) -> Result<()> {
        self.store.set_setting(ACTIVE_ACCOUNT_SETTING, email)?;
        self.accounts.saved = Some(email.to_string());
        self.accounts.last_switch = Some(Instant::now());
        self.sync_run_as();
        let label = self.account_label(email);
        let stale = self
            .accounts
            .accounts
            .iter()
            .find(|a| a.email == email)
            .filter(|a| !a.usage.is_live())
            .map(|a| format!(" ({}: run cswap to fix it)", a.usage.status_label()))
            .unwrap_or_default();
        self.say(match reason {
            Some(reason) => format!("Switched to {label}: {reason}{stale}"),
            None => format!("New workers and refreshes now use {label}{stale}"),
        });
        Ok(())
    }

    pub fn cycle_account(&mut self) -> Result<()> {
        if !self.accounts_ready() {
            self.say("Account switching needs claude-swap. Install it in Settings → Apps.");
            return Ok(());
        }
        let list = &self.accounts.accounts;
        if list.is_empty() {
            self.say("claude-swap has no accounts yet. Add them with cswap.");
            return Ok(());
        }
        let at = self
            .active_email()
            .and_then(|email| list.iter().position(|a| a.email == email));
        let next = at.map_or(0, |i| (i + 1) % list.len());
        let email = list[next].email.clone();
        self.set_active_account(&email, None)
    }

    pub fn forget_cswap(&mut self) {
        self.accounts.cswap = None;
        self.accounts.polled_at = None;
    }

    #[cfg(test)]
    pub(crate) fn assume_accounts(&mut self, runner: &str, list: Vec<Account>) {
        self.cfg.accounts.enabled = true;
        self.apply_poll(Poll {
            cswap: AppState::Installed {
                path: runner.into(),
                version: "test".into(),
            },
            accounts: Ok(list),
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::accounts::tests::sample;
    use crate::app::tests::app;

    fn at(list: &mut [crate::accounts::Account], email: &str, five_hour: f64) {
        let account = list.iter_mut().find(|a| a.email == email).unwrap();
        account.usage.five_hour.as_mut().unwrap().pct = five_hour;
    }

    #[test]
    fn the_default_login_is_active_until_one_is_picked() {
        let mut app = app();
        app.assume_accounts("/opt/cswap", sample());
        assert_eq!(app.active_email().as_deref(), Some("me@alpha.com"));
        assert_eq!(app.cfg.accounts.run_as, None);
        app.set_active_account("me@beta.net", None).unwrap();
        let run = app.cfg.accounts.run_as.clone().unwrap();
        assert_eq!(run.email, "me@beta.net");
        assert_eq!(run.runner, std::path::PathBuf::from("/opt/cswap"));
        assert!(app.banner().unwrap().contains("now use me@beta.net"));
    }

    #[test]
    fn an_account_near_its_limit_switches_to_the_least_used_live_one() {
        let mut app = app();
        let mut list = sample();
        at(&mut list, "me@alpha.com", 96.0);
        app.assume_accounts("/opt/cswap", list);
        assert_eq!(app.active_email().as_deref(), Some("me@beta.net"));
        let banner = app.banner().unwrap();
        assert!(banner.contains("Switched to me@beta.net"), "{banner}");
        assert!(
            banner.contains("me@alpha.com reached 96% of its 5h limit"),
            "{banner}"
        );
    }

    #[test]
    fn stale_usage_and_the_cooldown_stop_a_switch() {
        let mut app = app();
        let mut list = sample();
        list[1].usage.seven_day.as_mut().unwrap().pct = 99.0;
        app.assume_accounts("/opt/cswap", list.clone());
        app.set_active_account("me@beta.com", None).unwrap();
        app.accounts.last_switch = None;
        app.switch_if_near_limit();
        assert_eq!(app.active_email().as_deref(), Some("me@beta.com"));
        app.set_active_account("me@alpha.com", None).unwrap();
        at(&mut list, "me@alpha.com", 99.0);
        app.assume_accounts("/opt/cswap", list);
        assert_eq!(app.active_email().as_deref(), Some("me@alpha.com"));
    }

    #[test]
    fn when_every_account_is_full_it_stays_and_warns_once() {
        let mut app = app();
        let mut list = sample();
        at(&mut list, "me@alpha.com", 97.0);
        at(&mut list, "me@beta.net", 98.0);
        app.assume_accounts("/opt/cswap", list);
        assert_eq!(app.active_email().as_deref(), Some("me@alpha.com"));
        assert!(app.banner().unwrap().contains("near their limit"));
    }

    #[test]
    fn without_claude_swap_the_account_key_points_to_apps() {
        let mut app = app();
        app.cycle_account().unwrap();
        assert!(app.banner().unwrap().contains("Settings → Apps"));
        assert_eq!(app.cfg.accounts.run_as, None);
    }

    #[test]
    fn cycling_moves_to_the_next_account_and_saves_it() {
        let mut app = app();
        app.assume_accounts("/opt/cswap", sample());
        app.cycle_account().unwrap();
        assert_eq!(app.active_email().as_deref(), Some("me@beta.com"));
        assert_eq!(
            app.store.setting("account:active").unwrap().as_deref(),
            Some("me@beta.com")
        );
        assert!(app.banner().unwrap().contains("sign in again"));
    }
}
