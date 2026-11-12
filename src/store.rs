use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::board::Column;
use crate::boards::MAIN_BOARD;
use crate::model::{Approval, Autonomy, Card, CardKind, CardState, Event, OWN_SOURCE, WorkItem};

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Default, PartialEq)]
pub struct MergeReport {
    pub added: usize,
    pub updated: usize,
    pub dropped: usize,
    pub skipped: usize,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS cards (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    title TEXT NOT NULL,
    url TEXT NOT NULL DEFAULT '',
    rank INTEGER NOT NULL DEFAULT 0,
    reason TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL DEFAULT 'admin',
    repo TEXT,
    brief TEXT NOT NULL DEFAULT '',
    brief_edited INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'inbox',
    autonomy TEXT,
    worktree TEXT,
    window TEXT,
    session_id TEXT,
    step TEXT,
    queued_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    card_id TEXT NOT NULL,
    at TEXT NOT NULL,
    kind TEXT NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS events_card ON events(card_id, id);
CREATE TABLE IF NOT EXISTS approvals (
    id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL,
    tool TEXT NOT NULL,
    input TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    note TEXT,
    created_at TEXT NOT NULL,
    decided_at TEXT
);
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

const CARD_COLUMNS: &str = "id, source, title, url, rank, reason, kind, repo, brief, brief_edited, state, autonomy, worktree, window, session_id, step, updated_at, outside_status, moved_at, account, board";

fn now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn card_from_row(row: &Row) -> rusqlite::Result<Card> {
    let kind: String = row.get(6)?;
    let state: String = row.get(10)?;
    let autonomy: Option<String> = row.get(11)?;
    Ok(Card {
        id: row.get(0)?,
        source: row.get(1)?,
        title: row.get(2)?,
        url: row.get(3)?,
        rank: row.get(4)?,
        reason: row.get(5)?,
        kind: CardKind::parse(&kind),
        repo: row.get(7)?,
        brief: row.get(8)?,
        brief_edited: row.get::<_, i64>(9)? != 0,
        state: CardState::parse(&state).unwrap_or(CardState::Inbox),
        autonomy: autonomy.as_deref().and_then(Autonomy::parse),
        worktree: row.get(12)?,
        window: row.get(13)?,
        session_id: row.get(14)?,
        step: row.get(15)?,
        updated_at: row.get(16)?,
        outside_status: row.get(17)?,
        moved_at: row.get(18)?,
        account: row.get(19)?,
        board: row.get(20)?,
    })
}

fn migrate(conn: &Connection) -> Result<()> {
    let has_outside_status: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('cards') WHERE name = 'outside_status'")?
        .exists([])?;
    if !has_outside_status {
        conn.execute_batch("ALTER TABLE cards ADD COLUMN outside_status TEXT NOT NULL DEFAULT ''")?;
    }
    let has_moved_at: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('cards') WHERE name = 'moved_at'")?
        .exists([])?;
    if !has_moved_at {
        conn.execute_batch("ALTER TABLE cards ADD COLUMN moved_at TEXT")?;
    }
    let has_account: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('cards') WHERE name = 'account'")?
        .exists([])?;
    if !has_account {
        conn.execute_batch("ALTER TABLE cards ADD COLUMN account TEXT")?;
    }
    let has_board: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('cards') WHERE name = 'board'")?
        .exists([])?;
    if !has_board {
        conn.execute_batch(&format!(
            "ALTER TABLE cards ADD COLUMN board TEXT NOT NULL DEFAULT '{MAIN_BOARD}'"
        ))?;
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS cards_board ON cards(board, state)")?;
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self { conn })
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self { conn })
    }

    pub fn cards(&self) -> Result<Vec<Card>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {CARD_COLUMNS} FROM cards ORDER BY rank ASC, created_at ASC"
        ))?;
        let rows = stmt.query_map([], card_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn card(&self, id: &str) -> Result<Option<Card>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {CARD_COLUMNS} FROM cards WHERE id = ?1"),
                [id],
                card_from_row,
            )
            .optional()?)
    }

    #[cfg(test)]
    pub fn merge_collected(&mut self, items: &[WorkItem]) -> Result<MergeReport> {
        self.merge_collected_keeping(MAIN_BOARD, items, &HashSet::new())
    }

    pub fn merge_collected_keeping(
        &mut self,
        board: &str,
        items: &[WorkItem],
        still_open: &HashSet<String>,
    ) -> Result<MergeReport> {
        let stamp = now();
        let tx = self.conn.transaction()?;
        let mut report = MergeReport::default();
        let seen: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
        for item in items {
            let existing: Option<(i64, bool, String)> = tx
                .query_row(
                    "SELECT brief_edited, window IS NOT NULL, board FROM cards WHERE id = ?1",
                    [&item.id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            match existing {
                None => {
                    tx.execute(
                        "INSERT INTO cards (id, source, title, url, rank, reason, kind, repo, brief, state, created_at, updated_at, board)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'inbox', ?10, ?10, ?11)",
                        params![item.id, item.source, item.title, item.url, item.rank, item.reason, item.kind.as_str(), item.repo, item.brief, stamp, board],
                    )?;
                    report.added += 1;
                }
                Some((_, _, owner)) if owner != board => {
                    report.skipped += 1;
                }
                Some((brief_edited, started, _)) => {
                    let keep_brief = brief_edited != 0 || started;
                    tx.execute(
                        "UPDATE cards SET source = ?2, title = ?3, url = ?4, rank = ?5, reason = ?6, kind = ?7, repo = ?8,
                         brief = CASE WHEN ?9 THEN brief ELSE ?10 END, updated_at = ?11 WHERE id = ?1",
                        params![item.id, item.source, item.title, item.url, item.rank, item.reason, item.kind.as_str(), item.repo, keep_brief, item.brief, stamp],
                    )?;
                    report.updated += 1;
                }
            }
        }
        let inbox_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM cards WHERE state = 'inbox' AND brief_edited = 0 AND source != ?1 AND board = ?2",
            )?;
            stmt.query_map([OWN_SOURCE, board], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?
        };
        for id in inbox_ids
            .iter()
            .filter(|id| !seen.contains(id.as_str()) && !still_open.contains(*id))
        {
            tx.execute("DELETE FROM cards WHERE id = ?1", [id])?;
            report.dropped += 1;
        }
        tx.commit()?;
        Ok(report)
    }

    pub fn insert_card(&self, card: &Card) -> Result<()> {
        let stamp = now();
        self.conn.execute(
            "INSERT OR REPLACE INTO cards (id, source, title, url, rank, reason, kind, repo, brief, brief_edited, state, autonomy, created_at, updated_at, board)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, ?14)",
            params![card.id, card.source, card.title, card.url, card.rank, card.reason, card.kind.as_str(), card.repo, card.brief, card.brief_edited, card.state.as_str(), card.autonomy.map(Autonomy::as_str), stamp, card.board_key()],
        )?;
        Ok(())
    }

    pub fn set_state(&self, id: &str, state: CardState) -> Result<()> {
        let previous = self.card(id)?.map(|card| Column::of(card.state));
        let column = Column::of(state);
        let changed_column = previous.is_some_and(|before| before != column);
        let flag_move = changed_column && column.flags_moves();
        let clear_move = changed_column && !column.flags_moves();
        let at = now();
        self.conn.execute(
            "UPDATE cards SET state = ?2, updated_at = ?3,
             queued_at = CASE WHEN ?2 = 'queued' THEN ?3 ELSE queued_at END,
             moved_at = CASE WHEN ?4 THEN ?3 WHEN ?5 THEN NULL ELSE moved_at END
             WHERE id = ?1",
            params![id, state.as_str(), at, flag_move, clear_move],
        )?;
        Ok(())
    }

    pub fn mark_seen(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET moved_at = NULL WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn set_step(&self, id: &str, step: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET step = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, step, now()],
        )?;
        Ok(())
    }

    pub fn set_outside_status(&self, id: &str, status: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET outside_status = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, status, now()],
        )?;
        Ok(())
    }

    pub fn append_to_brief(&self, id: &str, note: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET brief = brief || ?2, updated_at = ?3 WHERE id = ?1",
            params![id, note, now()],
        )?;
        Ok(())
    }

    pub fn set_brief(&self, id: &str, brief: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET brief = ?2, brief_edited = 1, updated_at = ?3 WHERE id = ?1",
            params![id, brief, now()],
        )?;
        Ok(())
    }

    pub fn set_draft(
        &self,
        id: &str,
        title: &str,
        kind: CardKind,
        repo: Option<&str>,
        brief: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET title = ?2, kind = ?3, repo = ?4, brief = ?5, brief_edited = 1, updated_at = ?6 WHERE id = ?1",
            params![id, title, kind.as_str(), repo, brief, now()],
        )?;
        Ok(())
    }

    pub fn set_autonomy(&self, id: &str, autonomy: Option<Autonomy>) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET autonomy = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, autonomy.map(Autonomy::as_str), now()],
        )?;
        Ok(())
    }

    pub fn set_runtime(
        &self,
        id: &str,
        worktree: &str,
        window: &str,
        session_id: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET worktree = ?2, window = ?3, session_id = ?4, updated_at = ?5 WHERE id = ?1",
            params![id, worktree, window, session_id, now()],
        )?;
        Ok(())
    }

    pub fn set_window(&self, id: &str, window: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET window = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, window, now()],
        )?;
        Ok(())
    }

    pub fn set_account(&self, id: &str, account: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET account = ?2 WHERE id = ?1",
            params![id, account],
        )?;
        Ok(())
    }

    pub fn queued_ids(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, board FROM cards WHERE state = 'queued' ORDER BY queued_at ASC, rank ASC",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn live_workers_on(&self, board: &str) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM cards WHERE state IN ('running', 'needs_you') AND board = ?1",
            [board],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    pub fn move_to_board(&self, id: &str, board: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE cards SET board = ?2 WHERE id = ?1",
            params![id, board],
        )?;
        Ok(())
    }

    pub fn delete_card(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM cards WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn delete_settings_with_prefix(&self, prefix: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM settings WHERE substr(key, 1, length(?1)) = ?1",
            [prefix],
        )?;
        Ok(())
    }

    pub fn live_worker_count(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM cards WHERE state IN ('running', 'needs_you')",
            [],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    pub fn add_event(&self, card_id: &str, kind: &str, text: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO events (card_id, at, kind, text) VALUES (?1, ?2, ?3, ?4)",
            params![card_id, now(), kind, text],
        )?;
        Ok(())
    }

    pub fn last_start_at(&self, card_id: &str) -> Result<Option<DateTime<Utc>>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT at FROM events WHERE card_id = ?1 AND kind = 'start' ORDER BY id DESC LIMIT 1",
                params![card_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
            .map(|at| at.with_timezone(&Utc)))
    }

    pub fn interrupted_cards(&self, restart_event: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id FROM cards c
             WHERE c.state = 'stopped'
               AND (SELECT e.kind FROM events e
                    WHERE e.card_id = c.id AND e.kind IN ('start', 'stop', ?1)
                    ORDER BY e.id DESC LIMIT 1) = ?1
             ORDER BY c.rank, c.id",
        )?;
        let ids = stmt
            .query_map(params![restart_event], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(ids)
    }

    pub fn events(&self, card_id: &str, limit: usize) -> Result<Vec<Event>> {
        let mut stmt = self.conn.prepare(
            "SELECT at, kind, text FROM events WHERE card_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![card_id, limit as i64], |r| {
            Ok(Event {
                at: r.get(0)?,
                kind: r.get(1)?,
                text: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn insert_approval(&self, approval: &Approval) -> Result<()> {
        self.conn.execute(
            "INSERT INTO approvals (id, card_id, tool, input, state, created_at) VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
            params![approval.id, approval.card_id, approval.tool, approval.input, approval.created_at],
        )?;
        Ok(())
    }

    pub fn decide_approval(&self, id: &str, allowed: bool, note: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE approvals SET state = ?2, note = ?3, decided_at = ?4 WHERE id = ?1 AND state = 'pending'",
            params![id, if allowed { "allowed" } else { "denied" }, note, now()],
        )?;
        Ok(())
    }

    pub fn expire_pending_approvals(&self) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE approvals SET state = 'expired', decided_at = ?1 WHERE state = 'pending'",
            [now()],
        )?)
    }

    pub fn pending_approvals(&self) -> Result<Vec<Approval>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, card_id, tool, input, created_at FROM approvals WHERE state = 'pending' ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Approval {
                id: r.get(0)?,
                card_id: r.get(1)?,
                tool: r.get(2)?,
                input: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn pending_approval_count(&self, card_id: &str) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM approvals WHERE state = 'pending' AND card_id = ?1",
            [card_id],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, rank: i64, brief: &str) -> WorkItem {
        WorkItem {
            status: String::new(),
            id: id.into(),
            source: "github".into(),
            title: format!("title {id}"),
            url: String::new(),
            rank,
            reason: "because".into(),
            kind: CardKind::Review,
            repo: None,
            brief: brief.into(),
        }
    }

    fn moved(store: &Store, id: &str) -> bool {
        store.card(id).unwrap().unwrap().moved_at.is_some()
    }

    #[test]
    fn moving_into_running_needs_you_or_review_marks_the_card_new() {
        let mut store = Store::open_in_memory().unwrap();
        store.merge_collected(&[item("a", 1, "x")]).unwrap();
        assert!(!moved(&store, "a"));
        for state in [CardState::Running, CardState::NeedsYou, CardState::Review] {
            store.mark_seen("a").unwrap();
            store.set_state("a", state).unwrap();
            assert!(moved(&store, "a"), "{state:?}");
        }
    }

    #[test]
    fn staying_in_the_same_column_keeps_the_mark_as_it_was() {
        let mut store = Store::open_in_memory().unwrap();
        store.merge_collected(&[item("a", 1, "x")]).unwrap();
        store.set_state("a", CardState::Running).unwrap();
        store.mark_seen("a").unwrap();
        store.set_state("a", CardState::Running).unwrap();
        assert!(!moved(&store, "a"));
    }

    #[test]
    fn moving_to_to_do_or_done_clears_the_mark() {
        let mut store = Store::open_in_memory().unwrap();
        store.merge_collected(&[item("a", 1, "x")]).unwrap();
        for state in [CardState::Done, CardState::Stopped] {
            store.set_state("a", CardState::Review).unwrap();
            assert!(moved(&store, "a"));
            store.set_state("a", state).unwrap();
            assert!(!moved(&store, "a"), "{state:?}");
        }
    }

    #[test]
    fn refresh_never_drops_own_cards() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .insert_card(&Card {
                id: "own:1".into(),
                source: OWN_SOURCE.into(),
                title: "mine".into(),
                state: CardState::Inbox,
                ..Card::default()
            })
            .unwrap();
        store
            .merge_collected(&[item("github:a#1", 1, "b")])
            .unwrap();
        assert!(store.card("own:1").unwrap().is_some());
    }

    #[test]
    fn merge_adds_then_updates_without_duplicates() {
        let mut store = Store::open_in_memory().unwrap();
        let first = store
            .merge_collected(&[item("a", 1, "b1"), item("b", 2, "b2")])
            .unwrap();
        assert_eq!(
            first,
            MergeReport {
                added: 2,
                updated: 0,
                dropped: 0,
                skipped: 0
            }
        );
        let second = store
            .merge_collected(&[item("a", 5, "b1 new"), item("b", 2, "b2")])
            .unwrap();
        assert_eq!(
            second,
            MergeReport {
                added: 0,
                updated: 2,
                dropped: 0,
                skipped: 0
            }
        );
        let cards = store.cards().unwrap();
        assert_eq!(cards.len(), 2);
        let a = store.card("a").unwrap().unwrap();
        assert_eq!(a.rank, 5);
        assert_eq!(a.brief, "b1 new");
    }

    #[test]
    fn merge_keeps_edited_and_started_briefs_and_redrafts_queued_ones() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .merge_collected(&[
                item("a", 1, "draft"),
                item("b", 2, "draft"),
                item("q", 3, "draft"),
            ])
            .unwrap();
        store.set_brief("a", "mine").unwrap();
        store
            .set_runtime("b", "/tmp", "pushpak-b-0000", "session")
            .unwrap();
        store.set_state("b", CardState::Stopped).unwrap();
        store.set_state("q", CardState::Queued).unwrap();
        store
            .merge_collected(&[
                item("a", 1, "redraft"),
                item("b", 2, "redraft"),
                item("q", 3, "redraft"),
            ])
            .unwrap();
        assert_eq!(store.card("a").unwrap().unwrap().brief, "mine");
        assert_eq!(store.card("b").unwrap().unwrap().brief, "draft");
        assert_eq!(store.card("q").unwrap().unwrap().brief, "redraft");
    }

    #[test]
    fn merge_drops_only_untouched_inbox_cards_that_vanished() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .merge_collected(&[
                item("gone", 1, ""),
                item("edited", 2, ""),
                item("running", 3, ""),
            ])
            .unwrap();
        store.set_brief("edited", "keep me").unwrap();
        store.set_state("running", CardState::Running).unwrap();
        let report = store.merge_collected(&[]).unwrap();
        assert_eq!(report.dropped, 1);
        let ids: Vec<String> = store.cards().unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, vec!["edited".to_string(), "running".to_string()]);
    }

    #[test]
    fn queue_is_first_in_first_out_and_counts_live_workers() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .merge_collected(&[item("a", 1, ""), item("b", 2, ""), item("c", 3, "")])
            .unwrap();
        store.set_state("b", CardState::Queued).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        store.set_state("a", CardState::Queued).unwrap();
        store.set_state("c", CardState::NeedsYou).unwrap();
        let queued: Vec<String> = store
            .queued_ids()
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(queued, vec!["b".to_string(), "a".to_string()]);
        assert_eq!(store.live_worker_count().unwrap(), 1);
        assert_eq!(store.live_workers_on(MAIN_BOARD).unwrap(), 1);
        assert_eq!(store.live_workers_on("work").unwrap(), 0);
    }

    #[test]
    fn a_refresh_on_one_board_never_drops_or_changes_another_boards_cards() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .merge_collected_keeping("work", &[item("w", 1, "work brief")], &HashSet::new())
            .unwrap();
        store
            .merge_collected_keeping(MAIN_BOARD, &[item("m", 1, "main brief")], &HashSet::new())
            .unwrap();
        let report = store
            .merge_collected_keeping(MAIN_BOARD, &[item("w", 9, "stolen")], &HashSet::new())
            .unwrap();
        assert_eq!(report.skipped, 1);
        assert_eq!(report.dropped, 1);
        let work = store.card("w").unwrap().unwrap();
        assert_eq!(work.board, "work");
        assert_eq!(work.rank, 1);
        assert_eq!(work.brief, "work brief");
        assert!(store.card("m").unwrap().is_none());
    }

    #[test]
    fn inserting_a_card_keeps_its_board_and_moving_changes_it() {
        let store = Store::open_in_memory().unwrap();
        store
            .insert_card(&Card {
                id: "own:1".into(),
                source: OWN_SOURCE.into(),
                title: "idea".into(),
                board: "work".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(store.card("own:1").unwrap().unwrap().board, "work");
        store.move_to_board("own:1", MAIN_BOARD).unwrap();
        assert_eq!(store.card("own:1").unwrap().unwrap().board, MAIN_BOARD);
    }

    #[test]
    fn an_old_database_gets_the_board_column_with_main_for_every_card() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            conn.execute(
                "INSERT INTO cards (id, source, title, created_at, updated_at) VALUES ('old', 'github', 't', 'x', 'x')",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.card("old").unwrap().unwrap().board, MAIN_BOARD);
    }

    #[test]
    fn deleting_settings_by_prefix_leaves_the_rest() {
        let store = Store::open_in_memory().unwrap();
        store.set_setting("board:work:autonomy", "ask").unwrap();
        store.set_setting("board:work:last_refresh", "x").unwrap();
        store.set_setting("board:workshop:autonomy", "ask").unwrap();
        store.delete_settings_with_prefix("board:work:").unwrap();
        assert!(store.setting("board:work:autonomy").unwrap().is_none());
        assert!(store.setting("board:workshop:autonomy").unwrap().is_some());
    }

    #[test]
    fn approvals_lifecycle() {
        let store = Store::open_in_memory().unwrap();
        let approval = Approval {
            id: "ap1".into(),
            card_id: "a".into(),
            tool: "Bash".into(),
            input: "{}".into(),
            created_at: now(),
        };
        store.insert_approval(&approval).unwrap();
        assert_eq!(store.pending_approvals().unwrap(), vec![approval]);
        assert_eq!(store.pending_approval_count("a").unwrap(), 1);
        store.decide_approval("ap1", false, "no").unwrap();
        assert!(store.pending_approvals().unwrap().is_empty());
    }

    #[test]
    fn events_return_latest_first() {
        let store = Store::open_in_memory().unwrap();
        for n in 0..5 {
            store.add_event("a", "status", &format!("e{n}")).unwrap();
        }
        let texts: Vec<String> = store
            .events("a", 3)
            .unwrap()
            .into_iter()
            .map(|e| e.text)
            .collect();
        assert_eq!(texts, vec!["e4", "e3", "e2"]);
    }
}
