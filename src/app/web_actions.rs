use anyhow::Result;

use super::{App, clip};
use crate::accounts::Strategy;
use crate::boards::MAIN_BOARD;
use crate::config_edit::{self, Value};
use crate::model::{Card, CardState};
use crate::tmux;
use crate::web::push::{self, Notice};
use crate::web::{WebCommand, WebReply, snapshot};

type Outcome = Result<WebReply>;

fn refuse(message: impl Into<String>) -> Outcome {
    Ok(Err(message.into()))
}

fn done(message: impl Into<String>) -> Outcome {
    Ok(Ok(message.into()))
}

impl App {
    pub fn run_web(&mut self, command: WebCommand) -> WebReply {
        self.try_web(command)
            .unwrap_or_else(|err| Err(format!("{err:#}")))
    }

    pub fn publish_web(&mut self) {
        let Some(hub) = self.web.clone() else {
            return;
        };
        let Some(old) = hub.publish(snapshot::build(self)) else {
            return;
        };
        if let Some(pusher) = &self.pusher {
            for notice in push::notices_between(&old, &hub.current()) {
                pusher.send(notice);
            }
        }
    }

    fn web_board(&self, board: Option<String>) -> std::result::Result<String, String> {
        match board {
            None => Ok(MAIN_BOARD.to_string()),
            Some(key) if crate::boards::exists(&self.boards, &key) => Ok(key),
            Some(key) => Err(format!("There is no board called {key}")),
        }
    }

    fn web_after_restart(&mut self, resume: bool) -> Outcome {
        if self.interrupted == 0 {
            return refuse("No workers are waiting after a restart");
        }
        if resume {
            let count = self.resume_interrupted()?;
            done(format!(
                "Resuming {count}. Workers over the limit wait in the queue."
            ))
        } else {
            let count = self.keep_interrupted_stopped()?;
            done(format!("Kept {count} stopped"))
        }
    }

    fn web_card(&self, id: &str) -> Result<Option<Card>> {
        self.store.card(id)
    }

    fn try_web(&mut self, command: WebCommand) -> Outcome {
        match command {
            WebCommand::Decide {
                approval_id,
                allow,
                note,
            } => self.web_decide(&approval_id, allow, note.trim()),
            WebCommand::Start { card_id } => self.web_start(&card_id),
            WebCommand::Stop { card_id } => self.web_stop(&card_id),
            WebCommand::Close { card_id } => self.web_close(&card_id),
            WebCommand::Reply { card_id, text } => self.web_reply(&card_id, &text),
            WebCommand::NewCard { idea, start, board } => {
                if idea.trim().is_empty() {
                    return refuse("Write the idea first");
                }
                let board = match self.web_board(board) {
                    Ok(key) => key,
                    Err(message) => return refuse(message),
                };
                self.add_own_card_on(&board, &idea, start)?;
                done(if start {
                    "Drafting a prompt. The worker starts when it is ready."
                } else {
                    "Drafting a prompt. The card waits in To do."
                })
            }
            WebCommand::Refresh { board } => {
                let board = match self.web_board(board) {
                    Ok(key) => key,
                    Err(message) => return refuse(message),
                };
                if self.refresh_pending(&board) {
                    return refuse("A refresh is already running");
                }
                let waits = self.refresh.running;
                self.request_refresh(&board);
                done(if waits {
                    "Refresh queued after the one running now"
                } else {
                    "Refresh started"
                })
            }
            WebCommand::Autonomy { mode, board } => {
                let board = match self.web_board(board) {
                    Ok(key) => key,
                    Err(message) => return refuse(message),
                };
                self.set_board_autonomy(&board, mode)?;
                let label = if self.boards.len() > 1 {
                    format!("{} autonomy", self.board(&board).name)
                } else {
                    "Global autonomy".to_string()
                };
                self.say(format!("{label}: {} (from the phone)", mode.as_str()));
                done(format!("Autonomy is now {}", mode.as_str()))
            }
            WebCommand::Account { email } => self.web_account(&email),
            WebCommand::AccountAuto {
                strategy,
                switch_at,
            } => self.web_account_auto(strategy, switch_at),
            WebCommand::Subscribe { subscription } => {
                if let Err(err) = push::add_subscription(&self.store, subscription) {
                    return refuse(format!("{err:#}"));
                }
                done("Notifications are on for this phone")
            }
            WebCommand::TestPush => self.test_push(),
            WebCommand::AfterRestart { resume } => self.web_after_restart(resume),
        }
    }

    pub fn test_push(&mut self) -> Outcome {
        let Some(pusher) = &self.pusher else {
            return refuse("Notifications are off in the config (web.push)");
        };
        if push::saved_subscriptions(&self.store).is_empty() {
            return refuse("No phone has turned on notifications yet");
        }
        pusher.send(Notice::test());
        done("Test notification sent")
    }

    fn web_decide(&mut self, approval_id: &str, allow: bool, note: &str) -> Outcome {
        if !self.approvals.iter().any(|a| a.id == approval_id) {
            return refuse("That approval is no longer waiting");
        }
        self.decide(approval_id, allow, note, None)?;
        done(if allow { "Approved" } else { "Denied" })
    }

    fn web_start(&mut self, id: &str) -> Outcome {
        let Some(card) = self.web_card(id)? else {
            return refuse("No such card");
        };
        if self.drafting.contains(id) {
            return refuse("Still drafting the prompt for this card");
        }
        if card.state.has_live_worker() {
            return refuse("The worker is already running");
        }
        if !card.state.can_start() {
            return refuse(format!(
                "A card in {} cannot start",
                card.state.label().to_lowercase()
            ));
        }
        self.start_card(card)?;
        self.store.mark_seen(id)?;
        self.reload()?;
        match self.store.card(id)?.map(|c| c.state) {
            Some(CardState::Queued) => done(format!(
                "Queued: all {} workers are busy",
                self.cfg.max_workers
            )),
            Some(CardState::Failed) => refuse("The worker could not start; see the card's events"),
            _ => done("Started"),
        }
    }

    fn web_stop(&mut self, id: &str) -> Outcome {
        let Some(card) = self.web_card(id)? else {
            return refuse("No such card");
        };
        if !card.state.has_live_worker() && card.state != CardState::Queued {
            return refuse("This card has no worker to stop");
        }
        self.stop_card(&card)?;
        done("Stopped")
    }

    fn web_close(&mut self, id: &str) -> Outcome {
        let Some(card) = self.web_card(id)? else {
            return refuse("No such card");
        };
        if card.state.has_live_worker() {
            return refuse("Stop the worker first, or let it finish");
        }
        if card.state == CardState::Done {
            return refuse("This card is already done");
        }
        self.close_card(&card)?;
        done("Closed as done")
    }

    fn web_reply(&mut self, id: &str, text: &str) -> Outcome {
        let Some(card) = self.web_card(id)? else {
            return refuse("No such card");
        };
        let line = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if line.is_empty() {
            return refuse("Write a reply first");
        }
        let window = match &card.window {
            Some(window) if card.state.has_live_worker() => window.clone(),
            _ => return refuse("This card has no running worker to reply to"),
        };
        if !self.tmux_enabled {
            return refuse("Worker sessions are turned off in this run");
        }
        tmux::type_line(&window, &line)?;
        self.store.add_event(
            id,
            "reply",
            &clip(&format!("The user replied from the phone: {line}")),
        )?;
        self.store.mark_seen(id)?;
        done("Sent to the worker")
    }

    fn web_account(&mut self, email: &str) -> Outcome {
        if !self.accounts_ready() {
            return refuse("Account switching needs claude-swap");
        }
        if !self.accounts.accounts.iter().any(|a| a.email == email) {
            return refuse("claude-swap does not know that account");
        }
        self.set_active_account(email, None)?;
        done(format!("Now using {}", self.account_label(email)))
    }

    fn web_account_auto(&mut self, strategy: Option<Strategy>, switch_at: Option<u32>) -> Outcome {
        let file = self.paths.config_file.clone();
        let mut cfg = config_edit::set(
            &file,
            &["accounts", "auto_switch"],
            Value::Bool(strategy.is_some()),
        )?;
        if let Some(strategy) = strategy {
            cfg = config_edit::set(
                &file,
                &["accounts", "switch_strategy"],
                Value::Text(strategy.as_str().into()),
            )?;
        }
        if let Some(pct) = switch_at {
            cfg = config_edit::set(
                &file,
                &["accounts", "switch_at"],
                Value::Int(i64::from(pct)),
            )?;
        }
        self.apply_config(cfg);
        self.switch_if_near_limit();
        let at = self.cfg.accounts.switch_at;
        done(match strategy {
            None => "Automatic switching is off".to_string(),
            Some(Strategy::Best) => format!("Switches at {at}% to the account with the most room"),
            Some(Strategy::ConsumeFirst) => {
                format!("Uses the account whose week resets soonest, switches at {at}%")
            }
            Some(Strategy::NextAvailable) => {
                format!("Switches at {at}% to the next account in order")
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::app;
    use crate::model::{Approval, Autonomy};
    use crate::protocol::{GateVerdict, Response};
    use std::sync::mpsc;

    fn state(app: &App) -> CardState {
        app.store.card("c").unwrap().unwrap().state
    }

    #[test]
    fn approving_from_the_phone_answers_the_waiting_worker() {
        let mut app = app();
        app.store.set_state("c", CardState::NeedsYou).unwrap();
        app.store
            .insert_approval(&Approval {
                id: "a1".into(),
                card_id: "c".into(),
                tool: "Bash".into(),
                input: "{}".into(),
                created_at: String::new(),
            })
            .unwrap();
        let (reply, answer) = mpsc::channel();
        app.gate_replies.insert("a1".into(), reply);
        app.reload().unwrap();
        let outcome = app.run_web(WebCommand::Decide {
            approval_id: "a1".into(),
            allow: false,
            note: "make it shorter".into(),
        });
        assert_eq!(outcome, Ok("Denied".into()));
        match answer.recv().unwrap() {
            Response::Gate {
                verdict, reason, ..
            } => {
                assert_eq!(verdict, GateVerdict::Deny);
                assert!(reason.contains("make it shorter"));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(state(&app), CardState::Running);
        let again = app.run_web(WebCommand::Decide {
            approval_id: "a1".into(),
            allow: true,
            note: String::new(),
        });
        assert!(again.is_err());
    }

    #[test]
    fn start_stop_and_close_check_the_card_state_first() {
        let mut app = app();
        let start = WebCommand::Start {
            card_id: "c".into(),
        };
        let started = app.run_web(start.clone());
        assert!(started.unwrap_err().contains("could not start"));
        assert_eq!(state(&app), CardState::Failed);

        app.store.set_state("c", CardState::Running).unwrap();
        assert_eq!(
            app.run_web(start),
            Err("The worker is already running".into())
        );
        let close = WebCommand::Close {
            card_id: "c".into(),
        };
        assert!(app.run_web(close.clone()).is_err());
        let stopped = app.run_web(WebCommand::Stop {
            card_id: "c".into(),
        });
        assert_eq!(stopped, Ok("Stopped".into()));
        assert_eq!(state(&app), CardState::Stopped);
        assert_eq!(app.run_web(close.clone()), Ok("Closed as done".into()));
        assert_eq!(state(&app), CardState::Done);
        assert!(app.run_web(close).is_err());
        assert!(
            app.run_web(WebCommand::Stop {
                card_id: "nope".into()
            })
            .is_err()
        );
    }

    #[test]
    fn a_reply_needs_a_running_worker_and_some_text() {
        let mut app = app();
        let reply = |text: &str| WebCommand::Reply {
            card_id: "c".into(),
            text: text.into(),
        };
        assert!(
            app.run_web(reply("yes"))
                .unwrap_err()
                .contains("no running worker")
        );
        app.store.set_state("c", CardState::Running).unwrap();
        assert_eq!(
            app.run_web(reply("  \n ")),
            Err("Write a reply first".into())
        );
    }

    #[test]
    fn autonomy_refresh_and_account_go_through_the_board() {
        let mut app = app();
        let set = app.run_web(WebCommand::Autonomy {
            mode: Autonomy::Autopilot,
            board: None,
        });
        assert!(set.is_ok());
        assert_eq!(app.global_autonomy, Autonomy::Autopilot);
        app.refresh.running = true;
        app.refresh.running_board = Some(MAIN_BOARD.into());
        assert!(app.run_web(WebCommand::Refresh { board: None }).is_err());
        assert!(
            app.run_web(WebCommand::Account {
                email: "x@y".into()
            })
            .is_err()
        );
        assert!(app.run_web(WebCommand::TestPush).is_err());
    }

    #[test]
    fn the_auto_switch_mode_is_saved_to_the_config() {
        let mut app = app();
        std::fs::create_dir_all(app.paths.config_file.parent().unwrap()).unwrap();
        std::fs::write(&app.paths.config_file, "").unwrap();
        let said = app.run_web(WebCommand::AccountAuto {
            strategy: Some(Strategy::ConsumeFirst),
            switch_at: Some(90),
        });
        assert!(said.unwrap().contains("90%"));
        assert_eq!(app.cfg.accounts.switch_strategy, Strategy::ConsumeFirst);
        assert_eq!(app.cfg.accounts.switch_at, 90);
        assert!(app.cfg.accounts.auto_switch);
        let file = std::fs::read_to_string(&app.paths.config_file).unwrap();
        assert!(
            file.contains("switch_strategy = \"consume_first\""),
            "{file}"
        );
        app.run_web(WebCommand::AccountAuto {
            strategy: None,
            switch_at: None,
        })
        .unwrap();
        assert!(!app.cfg.accounts.auto_switch);
        assert_eq!(app.cfg.accounts.switch_strategy, Strategy::ConsumeFirst);
    }

    #[test]
    fn a_published_change_bumps_the_version_once() {
        let mut app = app();
        let hub = crate::web::Hub::new();
        app.web = Some(hub.clone());
        app.publish_web();
        app.publish_web();
        assert_eq!(hub.current().version, 1);
        app.set_global_autonomy(Autonomy::Autonomous).unwrap();
        app.publish_web();
        assert_eq!(hub.current().version, 2);
        assert_eq!(hub.current().autonomy, "autonomous");
    }

    fn with_work_board(app: &mut App) {
        let mut cfg = app.cfg.clone();
        cfg.boards.insert(
            "work".into(),
            crate::boards::BoardConfig {
                name: Some("Work".into()),
                ..Default::default()
            },
        );
        app.apply_config(cfg);
    }

    #[test]
    fn phone_commands_can_name_a_board_and_unknown_boards_are_refused() {
        let mut app = app();
        with_work_board(&mut app);
        let set = app.run_web(WebCommand::Autonomy {
            mode: Autonomy::Autonomous,
            board: Some("work".into()),
        });
        assert!(set.is_ok());
        assert_eq!(app.board_autonomy("work"), Autonomy::Autonomous);
        assert_ne!(app.global_autonomy, Autonomy::Autonomous);
        let unknown = app.run_web(WebCommand::Refresh {
            board: Some("nope".into()),
        });
        assert_eq!(unknown, Err("There is no board called nope".into()));
        app.refresh.running = true;
        app.refresh.running_board = Some(MAIN_BOARD.into());
        let queued = app.run_web(WebCommand::Refresh {
            board: Some("work".into()),
        });
        assert!(queued.unwrap().contains("queued"));
        assert!(app.refresh.queue.contains(&"work".to_string()));
        let refused = app.run_web(WebCommand::NewCard {
            idea: "x".into(),
            start: false,
            board: Some("nope".into()),
        });
        assert!(refused.is_err());
    }
}
