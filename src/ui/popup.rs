use std::collections::HashSet;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Wrap};

use super::{Action, Mode, dim, palette, panel, pill};
use crate::app::{App, View};
use crate::model::Approval;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice {
    Approve,
    Deny,
    Edit,
    Open,
    Later,
}

const CHOICES: [(Choice, &str, &str); 5] = [
    (Choice::Approve, "y", "Approve"),
    (Choice::Deny, "n", "Deny with a note"),
    (Choice::Edit, "e", "Edit the draft, then approve"),
    (Choice::Open, "o", "Open the worker"),
    (Choice::Later, "Esc", "Later"),
];

const DRAFT_LINES_MIN: u16 = 3;
const HEADER_HEIGHT: u16 = 3;
const BORDER_HEIGHT: u16 = 2;
const WIDTH_PERCENT: u16 = 76;
const MAX_HEIGHT_PERCENT: u16 = 80;

#[derive(Default)]
pub(super) struct ApprovalPopup {
    snoozed: HashSet<String>,
    focus: Option<String>,
    choice: usize,
}

impl ApprovalPopup {
    pub(super) fn forget_decided(&mut self, app: &App) {
        let pending = |id: &String| app.approvals.iter().any(|a| &a.id == id);
        self.snoozed.retain(pending);
        if self.focus.as_ref().is_some_and(|id| !pending(id)) {
            self.focus = None;
            self.choice = 0;
        }
    }

    fn waiting<'a>(&self, app: &'a App) -> Vec<&'a Approval> {
        app.approvals
            .iter()
            .filter(|a| !self.snoozed.contains(&a.id))
            .collect()
    }

    fn current<'a>(&self, app: &'a App) -> Option<&'a Approval> {
        let waiting = self.waiting(app);
        self.focus
            .as_ref()
            .and_then(|id| waiting.iter().find(|a| &a.id == id).copied())
            .or_else(|| waiting.first().copied())
    }

    pub(super) fn is_open(&self, app: &App, mode: &Mode) -> bool {
        let note_for_current = match mode {
            Mode::Normal => true,
            Mode::DenyNote { approval_id, .. } => {
                self.current(app).is_some_and(|a| &a.id == approval_id)
            }
            Mode::BoardPicker { .. } | Mode::Filter { .. } => false,
        };
        app.view != View::Approvals && note_for_current && self.current(app).is_some()
    }

    fn step_approval(&mut self, app: &App, forward: bool) {
        let waiting = self.waiting(app);
        if waiting.is_empty() {
            return;
        }
        let at = self
            .current(app)
            .and_then(|current| waiting.iter().position(|a| a.id == current.id))
            .unwrap_or(0);
        let next = if forward {
            (at + 1) % waiting.len()
        } else {
            (at + waiting.len() - 1) % waiting.len()
        };
        self.focus = Some(waiting[next].id.clone());
        self.choice = 0;
    }

    pub(super) fn handle_key(
        &mut self,
        app: &mut App,
        mode: &mut Mode,
        key: KeyEvent,
    ) -> Result<Action> {
        let picked = match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.choice = self.choice.saturating_sub(1);
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.choice = (self.choice + 1).min(CHOICES.len() - 1);
                None
            }
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                self.step_approval(app, true);
                None
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                self.step_approval(app, false);
                None
            }
            KeyCode::Char('a') => {
                app.view = View::Approvals;
                app.reload()?;
                None
            }
            KeyCode::Enter => Some(CHOICES[self.choice].0),
            KeyCode::Esc => Some(Choice::Later),
            KeyCode::Char(c) => CHOICES
                .iter()
                .find(|(_, key, _)| key.len() == 1 && key.starts_with(c))
                .map(|(choice, _, _)| *choice),
            _ => None,
        };
        match picked {
            Some(choice) => self.pick(app, mode, choice),
            None => Ok(Action::Nothing),
        }
    }

    fn pick(&mut self, app: &mut App, mode: &mut Mode, choice: Choice) -> Result<Action> {
        let Some(approval) = self.current(app).cloned() else {
            return Ok(Action::Nothing);
        };
        self.choice = 0;
        match choice {
            Choice::Approve => app.decide(&approval.id, true, "", None)?,
            Choice::Deny => {
                let note = Mode::DenyNote {
                    approval_id: approval.id,
                    buffer: String::new(),
                };
                let _ = std::mem::replace(mode, note);
            }
            Choice::Edit => return Ok(Action::EditApproval(approval.id)),
            Choice::Open => {
                app.select_card_by_id(&approval.card_id);
                app.start_selected()?;
            }
            Choice::Later => self
                .snoozed
                .extend(app.approvals.iter().map(|a| a.id.clone())),
        }
        Ok(Action::Nothing)
    }

    pub(super) fn draw(&self, frame: &mut Frame, app: &App, mode: &Mode) {
        let Some(approval) = self.current(app) else {
            return;
        };
        let waiting = self.waiting(app);
        let position = waiting
            .iter()
            .position(|a| a.id == approval.id)
            .unwrap_or(0);
        let bottom_height = CHOICES.len() as u16 + 3;
        let draft_height = (approval.input.lines().count() as u16).max(DRAFT_LINES_MIN);
        let wanted_height = HEADER_HEIGHT + draft_height + bottom_height + BORDER_HEIGHT;
        let max_height = frame.area().height * MAX_HEIGHT_PERCENT / 100;
        let area = centered(frame.area(), WIDTH_PERCENT, wanted_height.min(max_height));
        let block = panel("Approval needed", palette::YELLOW);
        let inner = block.inner(area);
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);

        let [top, draft, bottom] = Layout::vertical([
            Constraint::Length(HEADER_HEIGHT),
            Constraint::Min(DRAFT_LINES_MIN),
            Constraint::Length(bottom_height),
        ])
        .areas(inner);

        let count = if waiting.len() > 1 {
            dim(format!(
                "   {} of {} waiting · Tab for the next",
                position + 1,
                waiting.len()
            ))
        } else {
            dim("")
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(vec![
                    Span::styled(
                        app.approval_heading(approval),
                        Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
                    ),
                    count,
                ]),
                Line::from(vec![
                    dim("wants to use  "),
                    Span::styled(approval.tool.clone(), Style::new().fg(palette::YELLOW)),
                ]),
            ]),
            top,
        );

        let draft_lines: Vec<&str> = approval.input.lines().collect();
        let room = draft.height as usize;
        let shown: Vec<Line> = if draft_lines.len() > room {
            draft_lines[..room.saturating_sub(1)]
                .iter()
                .map(|l| Line::from(Span::styled(l.to_string(), Style::new().fg(palette::TEXT))))
                .chain([Line::from(dim(format!(
                    "… {} more lines, press e to see all",
                    draft_lines.len() + 1 - room
                )))])
                .collect()
        } else {
            draft_lines
                .iter()
                .map(|l| Line::from(Span::styled(l.to_string(), Style::new().fg(palette::TEXT))))
                .collect()
        };
        frame.render_widget(Paragraph::new(shown).wrap(Wrap { trim: false }), draft);

        let mut lines = vec![Line::default()];
        match mode {
            Mode::DenyNote { buffer, .. } => {
                lines.push(Line::from(vec![
                    pill("Note for the worker", palette::YELLOW),
                    Span::styled(format!(" {buffer}▏"), Style::new().fg(palette::TEXT)),
                ]));
                lines.push(Line::from(dim("Enter to deny · Esc to go back")));
            }
            Mode::Normal | Mode::BoardPicker { .. } | Mode::Filter { .. } => {
                for (index, (_, key, label)) in CHOICES.iter().enumerate() {
                    let selected = index == self.choice;
                    let marker = if selected { "▌ " } else { "  " };
                    let label_style = if selected {
                        Style::new()
                            .fg(palette::TEXT)
                            .bg(palette::CARD_SELECTED)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::new().fg(palette::TEXT)
                    };
                    lines.push(Line::from(vec![
                        Span::styled(marker, Style::new().fg(palette::YELLOW)),
                        Span::styled(
                            format!(" {key:^3} "),
                            Style::new().fg(palette::TEXT).bg(palette::FAINT),
                        ),
                        Span::styled(format!(" {label} "), label_style),
                    ]));
                }
                lines.push(Line::from(dim("↑↓ choose · Enter pick · a all approvals")));
            }
        }
        frame.render_widget(Paragraph::new(lines), bottom);
    }
}

fn centered(area: Rect, width_percent: u16, height: u16) -> Rect {
    let [row] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    let [cell] = Layout::horizontal([Constraint::Percentage(width_percent)])
        .flex(Flex::Center)
        .areas(row);
    cell
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::app;
    use crossterm::event::KeyModifiers;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn waiting_approval(app: &mut App, id: &str) {
        app.store
            .insert_approval(&Approval {
                id: id.into(),
                card_id: "c".into(),
                tool: "mcp__slack__send_message".into(),
                input: "{\n  \"text\": \"hello team\"\n}".into(),
                created_at: "2026-11-06T10:00:00+00:00".into(),
            })
            .unwrap();
        app.reload().unwrap();
    }

    fn press(popup: &mut ApprovalPopup, app: &mut App, mode: &mut Mode, code: KeyCode) -> Action {
        popup
            .handle_key(app, mode, KeyEvent::new(code, KeyModifiers::NONE))
            .unwrap()
    }

    fn screen(popup: &ApprovalPopup, app: &App, mode: &Mode) -> String {
        let mut terminal = Terminal::new(TestBackend::new(90, 30)).unwrap();
        terminal.draw(|frame| popup.draw(frame, app, mode)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn stays_closed_when_nothing_waits() {
        let app = app();
        assert!(!ApprovalPopup::default().is_open(&app, &Mode::Normal));
    }

    #[test]
    fn opens_with_the_draft_and_every_choice() {
        let mut app = app();
        waiting_approval(&mut app, "a1");
        let popup = ApprovalPopup::default();
        assert!(popup.is_open(&app, &Mode::Normal));
        let shown = screen(&popup, &app, &Mode::Normal);
        println!("{shown}");
        for expected in [
            "Approval needed",
            "mcp__slack__send_message",
            "hello team",
            "Approve",
            "Deny with a note",
            "Open the worker",
        ] {
            assert!(shown.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn y_approves_and_closes() {
        let mut app = app();
        waiting_approval(&mut app, "a1");
        let (mut popup, mut mode) = (ApprovalPopup::default(), Mode::Normal);
        press(&mut popup, &mut app, &mut mode, KeyCode::Char('y'));
        app.reload().unwrap();
        assert!(app.approvals.is_empty());
        assert!(!popup.is_open(&app, &mode));
    }

    #[test]
    fn enter_on_the_second_choice_asks_for_a_deny_note() {
        let mut app = app();
        waiting_approval(&mut app, "a1");
        let (mut popup, mut mode) = (ApprovalPopup::default(), Mode::Normal);
        press(&mut popup, &mut app, &mut mode, KeyCode::Down);
        press(&mut popup, &mut app, &mut mode, KeyCode::Enter);
        assert!(matches!(mode, Mode::DenyNote { ref approval_id, .. } if approval_id == "a1"));
        assert!(popup.is_open(&app, &mode));
        assert!(screen(&popup, &app, &mode).contains("Note for the worker"));
    }

    #[test]
    fn later_hides_it_until_a_new_approval_arrives() {
        let mut app = app();
        waiting_approval(&mut app, "a1");
        let (mut popup, mut mode) = (ApprovalPopup::default(), Mode::Normal);
        press(&mut popup, &mut app, &mut mode, KeyCode::Esc);
        assert!(!popup.is_open(&app, &mode));
        waiting_approval(&mut app, "a2");
        assert!(popup.is_open(&app, &mode));
        assert_eq!(popup.current(&app).map(|a| a.id.as_str()), Some("a2"));
    }

    #[test]
    fn e_hands_the_draft_to_the_editor() {
        let mut app = app();
        waiting_approval(&mut app, "a1");
        let (mut popup, mut mode) = (ApprovalPopup::default(), Mode::Normal);
        let action = press(&mut popup, &mut app, &mut mode, KeyCode::Char('e'));
        assert!(matches!(action, Action::EditApproval(ref id) if id == "a1"));
    }

    #[test]
    fn every_choice_has_a_distinct_key() {
        let keys: HashSet<&str> = CHOICES.iter().map(|(_, key, _)| *key).collect();
        assert_eq!(keys.len(), CHOICES.len());
    }

    #[test]
    fn single_letter_keys_do_not_clash_with_popup_navigation() {
        let navigation = ['j', 'k', 'h', 'l', 'a'];
        for (_, key, _) in CHOICES {
            assert!(
                !navigation
                    .iter()
                    .any(|n| key.len() == 1 && key.starts_with(*n))
            );
        }
    }
}
