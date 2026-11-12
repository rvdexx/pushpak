use anyhow::Result;

use super::App;
use crate::config::ResumeAfterRestart;
use crate::model::{Card, CardState};

pub const RESTART_EVENT: &str = "interrupted";

impl App {
    pub(super) fn cut_off_by_restart(&self, card: &Card) -> Result<bool> {
        if self.cfg.resume_after_restart == ResumeAfterRestart::Off {
            return Ok(false);
        }
        let Some(booted) = self.boot_time else {
            return Ok(false);
        };
        let started = self.store.last_start_at(&card.id)?;
        Ok(started.is_some_and(|at| at < booted))
    }

    pub(super) fn record_restart_stop(&mut self, card: &Card) -> Result<()> {
        self.deny_all_for(
            &card.id,
            "The worker stopped because the computer restarted.",
        )?;
        self.store.set_state(&card.id, CardState::Stopped)?;
        self.store
            .add_event(&card.id, RESTART_EVENT, "stopped by a computer restart")
    }

    pub(super) fn after_restart_stops(&mut self, count: usize) -> Result<()> {
        if count == 0 {
            return Ok(());
        }
        match self.cfg.resume_after_restart {
            ResumeAfterRestart::Auto => self.resume_interrupted().map(drop),
            ResumeAfterRestart::Ask | ResumeAfterRestart::Off => {
                self.reload()?;
                self.say(format!(
                    "{} stopped when the computer restarted.",
                    workers(self.interrupted)
                ));
                Ok(())
            }
        }
    }

    pub(super) fn waiting_after_restart(&self) -> Result<usize> {
        if self.cfg.resume_after_restart == ResumeAfterRestart::Off {
            return Ok(0);
        }
        Ok(self.store.interrupted_cards(RESTART_EVENT)?.len())
    }

    pub(super) fn resume_if_auto(&mut self) -> Result<()> {
        if self.cfg.resume_after_restart == ResumeAfterRestart::Auto && self.interrupted > 0 {
            self.resume_interrupted()?;
        }
        Ok(())
    }

    pub fn resume_interrupted(&mut self) -> Result<usize> {
        let ids = self.store.interrupted_cards(RESTART_EVENT)?;
        for id in &ids {
            let Some(card) = self.store.card(id)? else {
                continue;
            };
            self.store
                .add_event(id, "resume", "resuming after a computer restart")?;
            self.start_card(card)?;
        }
        self.reload()?;
        if !ids.is_empty() {
            self.say(format!(
                "Resuming {} after the restart. Workers over the limit wait in the queue.",
                workers(ids.len())
            ));
        }
        Ok(ids.len())
    }

    pub fn keep_interrupted_stopped(&mut self) -> Result<usize> {
        let ids = self.store.interrupted_cards(RESTART_EVENT)?;
        for id in &ids {
            self.store
                .add_event(id, "stop", "kept stopped after a computer restart")?;
        }
        self.reload()?;
        if !ids.is_empty() {
            self.say(format!(
                "Kept {} stopped. Start any card again with s.",
                workers(ids.len())
            ));
        }
        Ok(ids.len())
    }
}

const USER_ENDED_REASONS: [&str; 3] = ["prompt_input_exit", "clear", "logout"];

pub(super) fn ended_by_shutdown(reason: &str) -> bool {
    !USER_ENDED_REASONS.contains(&reason)
}

pub fn interrupted_hint(count: usize) -> String {
    format!(
        "{} stopped when the computer restarted. U resumes them, X keeps them stopped.",
        workers(count)
    )
}

fn workers(count: usize) -> String {
    if count == 1 {
        "1 worker".to_string()
    } else {
        format!("{count} workers")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::{Duration, Utc};

    use super::*;
    use crate::app::tests::app;
    use crate::web::WebCommand;

    const WINDOW: &str = "pushpak-card-0000";

    fn running_card_from_before_a_restart(mode: ResumeAfterRestart) -> App {
        let mut app = app();
        app.cfg.resume_after_restart = mode;
        app.store.set_runtime("c", "/tmp", WINDOW, "s1").unwrap();
        app.store.set_state("c", CardState::Running).unwrap();
        app.store
            .add_event("c", "start", "started in /tmp")
            .unwrap();
        app.boot_time = Some(Utc::now() + Duration::seconds(5));
        app.reload().unwrap();
        app
    }

    fn window_gone(app: &mut App) {
        let none = HashSet::new();
        app.mark_vanished_windows(&none).unwrap();
        app.mark_vanished_windows(&none).unwrap();
    }

    fn card(app: &App) -> Card {
        app.store.card("c").unwrap().unwrap()
    }

    fn event_kinds(app: &App) -> Vec<String> {
        app.store
            .events("c", 20)
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect()
    }

    #[test]
    fn a_worker_started_before_the_boot_is_marked_cut_off_and_waits_in_ask_mode() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        window_gone(&mut app);
        assert_eq!(card(&app).state, CardState::Stopped);
        assert_eq!(event_kinds(&app)[0], "interrupted");
        assert_eq!(app.interrupted, 1);
        assert_eq!(
            app.banner(),
            Some("1 worker stopped when the computer restarted.")
        );
    }

    #[test]
    fn a_worker_started_after_the_boot_is_a_plain_window_close() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        app.boot_time = Some(Utc::now() - Duration::hours(1));
        window_gone(&mut app);
        assert_eq!(card(&app).state, CardState::Stopped);
        assert_eq!(event_kinds(&app)[0], "stop");
        assert_eq!(app.interrupted, 0);
    }

    #[test]
    fn off_mode_treats_a_restart_like_a_closed_window() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Off);
        window_gone(&mut app);
        assert_eq!(event_kinds(&app)[0], "stop");
        assert_eq!(app.interrupted, 0);
    }

    #[test]
    fn an_unknown_boot_time_never_counts_as_a_restart() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Auto);
        app.boot_time = None;
        window_gone(&mut app);
        assert_eq!(event_kinds(&app)[0], "stop");
        assert_eq!(app.interrupted, 0);
    }

    #[test]
    fn auto_mode_tries_to_resume_the_cut_off_worker_at_once() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Auto);
        window_gone(&mut app);
        let kinds = event_kinds(&app);
        assert!(kinds.contains(&"resume".to_string()), "{kinds:?}");
        assert_eq!(card(&app).state, CardState::Failed);
        assert_eq!(card(&app).session_id.as_deref(), Some("s1"));
        assert_eq!(app.interrupted, 0);
    }

    #[test]
    fn resuming_over_the_worker_limit_queues_the_card() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        window_gone(&mut app);
        app.cfg.max_workers = 0;
        assert_eq!(app.resume_interrupted().unwrap(), 1);
        assert_eq!(card(&app).state, CardState::Queued);
        assert_eq!(app.interrupted, 0);
    }

    #[test]
    fn keeping_them_stopped_clears_the_prompt_but_leaves_the_card_stopped() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        window_gone(&mut app);
        assert_eq!(app.keep_interrupted_stopped().unwrap(), 1);
        assert_eq!(card(&app).state, CardState::Stopped);
        assert_eq!(app.interrupted, 0);
        assert!(
            app.store
                .interrupted_cards(RESTART_EVENT)
                .unwrap()
                .is_empty()
        );
    }

    fn session_end(app: &mut App, reason: &str) {
        app.apply_notice(crate::protocol::Request::Hook {
            card_id: "c".into(),
            event: "SessionEnd".into(),
            payload: serde_json::json!({ "reason": reason }),
        })
        .unwrap();
    }

    #[test]
    fn a_replayed_session_end_from_the_shutdown_counts_as_a_restart() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        session_end(&mut app, "other");
        assert_eq!(card(&app).state, CardState::Stopped);
        assert_eq!(app.interrupted, 1);
    }

    #[test]
    fn a_session_the_user_exited_is_a_plain_stop_even_before_the_boot() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        session_end(&mut app, "prompt_input_exit");
        assert_eq!(card(&app).state, CardState::Stopped);
        assert_eq!(app.interrupted, 0);
    }

    #[test]
    fn a_worker_waiting_for_the_user_is_cut_off_too() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        app.store.set_state("c", CardState::NeedsYou).unwrap();
        app.reload().unwrap();
        window_gone(&mut app);
        assert_eq!(app.interrupted, 1);
    }

    #[test]
    fn switching_to_off_hides_the_prompt_and_switching_to_auto_resumes() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        window_gone(&mut app);
        app.cfg.resume_after_restart = ResumeAfterRestart::Off;
        app.reload().unwrap();
        assert_eq!(app.interrupted, 0);
        app.cfg.resume_after_restart = ResumeAfterRestart::Auto;
        app.reload().unwrap();
        assert_eq!(app.interrupted, 1);
        app.resume_if_auto().unwrap();
        assert_eq!(card(&app).state, CardState::Failed);
        assert_eq!(app.interrupted, 0);
    }

    #[test]
    fn the_phone_can_resume_or_keep_them_stopped() {
        let mut app = running_card_from_before_a_restart(ResumeAfterRestart::Ask);
        assert!(
            app.run_web(WebCommand::AfterRestart { resume: false })
                .is_err()
        );
        window_gone(&mut app);
        assert_eq!(
            app.run_web(WebCommand::AfterRestart { resume: false }),
            Ok("Kept 1 stopped".to_string())
        );
        assert_eq!(app.interrupted, 0);
    }
}
