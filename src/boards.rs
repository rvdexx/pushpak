use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::config::{Config, WorkHours};
use crate::model::{Autonomy, WorkItem};

pub const MAIN_BOARD: &str = "main";
const MAIN_BOARD_NAME: &str = "Main";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum BoardColor {
    #[default]
    Lotus,
    Blue,
    Teal,
    Violet,
    Rose,
    Amber,
    Lime,
    Coral,
    Slate,
}

impl BoardColor {
    pub const ALL: [BoardColor; 9] = [
        BoardColor::Lotus,
        BoardColor::Blue,
        BoardColor::Teal,
        BoardColor::Violet,
        BoardColor::Rose,
        BoardColor::Amber,
        BoardColor::Lime,
        BoardColor::Coral,
        BoardColor::Slate,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            BoardColor::Lotus => "lotus",
            BoardColor::Blue => "blue",
            BoardColor::Teal => "teal",
            BoardColor::Violet => "violet",
            BoardColor::Rose => "rose",
            BoardColor::Amber => "amber",
            BoardColor::Lime => "lime",
            BoardColor::Coral => "coral",
            BoardColor::Slate => "slate",
        }
    }

    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            BoardColor::Lotus => (0xff, 0x4d, 0x6d),
            BoardColor::Blue => (0x5b, 0x8d, 0xef),
            BoardColor::Teal => (0x2a, 0xb3, 0xa6),
            BoardColor::Violet => (0x9d, 0x7c, 0xf2),
            BoardColor::Rose => (0xe8, 0x6a, 0x9e),
            BoardColor::Amber => (0xe0, 0xa1, 0x2f),
            BoardColor::Lime => (0x8c, 0xc1, 0x3f),
            BoardColor::Coral => (0xf2, 0x7a, 0x5e),
            BoardColor::Slate => (0x8a, 0x94, 0xa8),
        }
    }

    pub fn hex(self) -> String {
        let (r, g, b) = self.rgb();
        format!("#{r:02x}{g:02x}{b:02x}")
    }

    pub fn next(self) -> Self {
        let index = Self::ALL.iter().position(|c| *c == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn previous(self) -> Self {
        let index = Self::ALL.iter().position(|c| *c == self).unwrap_or(0);
        Self::ALL[(index + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BoardConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<BoardColor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repos: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autonomy: Option<Autonomy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_minutes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_hours: Option<WorkHours>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_workers: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slack_queries: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gmail_query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jira_jql: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra_instructions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub key: String,
    pub name: String,
    pub color: BoardColor,
    pub repos: Vec<String>,
    pub sources: Vec<String>,
    pub autonomy: Option<Autonomy>,
    pub refresh_minutes: u64,
    pub work_hours: WorkHours,
    pub max_workers: Option<usize>,
    pub filter: String,
    pub settings: BoardConfig,
}

impl Board {
    pub fn is_main(&self) -> bool {
        self.key == MAIN_BOARD
    }

    pub fn reads(&self, source: &str) -> bool {
        self.sources.iter().any(|s| s == source)
    }

    pub fn accepts(&self, boards: &[Board], item: &WorkItem) -> bool {
        match item
            .repo
            .as_deref()
            .and_then(|repo| repo_owner(boards, repo))
        {
            Some(owner) => owner == self.key,
            None => true,
        }
    }

    pub fn effective_config(&self, cfg: &Config) -> Config {
        let mut out = cfg.clone();
        out.repos.retain(|key, _| self.repos.contains(key));
        out.collector.sources = self.sources.clone();
        out.refresh_minutes = self.refresh_minutes;
        out.work_hours = self.work_hours.clone();
        if let Some(queries) = &self.settings.slack_queries {
            out.slack.queries = queries.clone();
        }
        if let Some(query) = &self.settings.gmail_query {
            out.gmail.query = query.clone();
        }
        let mut extra = vec![cfg.collector.extra_instructions.trim().to_string()];
        if let Some(text) = &self.settings.extra_instructions {
            extra.push(text.trim().to_string());
        }
        if let Some(jql) = &self.settings.jira_jql {
            extra.push(format!(
                "For Jira, search with exactly this JQL: {}",
                jql.trim()
            ));
        }
        let has_other_boards = cfg.boards.keys().any(|key| key != MAIN_BOARD);
        if has_other_boards {
            extra.push(repo_scope_line(&self.repos));
        }
        out.collector.extra_instructions = extra
            .into_iter()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        out
    }
}

fn repo_scope_line(repos: &[String]) -> String {
    if repos.is_empty() {
        return "For GitHub, skip pull requests and issues that belong to a repository listed under another board; this board tracks no repositories of its own.".to_string();
    }
    format!(
        "For GitHub, report only pull requests and issues in these repositories: {}.",
        repos.join(", ")
    )
}

pub fn repo_owner<'a>(boards: &'a [Board], repo: &str) -> Option<&'a str> {
    boards
        .iter()
        .find(|board| board.repos.iter().any(|r| r == repo))
        .map(|board| board.key.as_str())
}

pub fn find<'a>(boards: &'a [Board], key: &str) -> &'a Board {
    boards
        .iter()
        .find(|board| board.key == key)
        .or_else(|| boards.iter().find(|board| board.is_main()))
        .unwrap_or(&boards[0])
}

pub fn exists(boards: &[Board], key: &str) -> bool {
    boards.iter().any(|board| board.key == key)
}

pub fn resolve(cfg: &Config) -> Vec<Board> {
    let mut keys: Vec<&str> = vec![MAIN_BOARD];
    keys.extend(
        cfg.boards
            .keys()
            .map(String::as_str)
            .filter(|k| *k != MAIN_BOARD),
    );
    let mut claimed: HashSet<String> = HashSet::new();
    let mut owned: Vec<Vec<String>> = Vec::new();
    for key in &keys {
        let listed = cfg
            .boards
            .get(*key)
            .and_then(|b| b.repos.clone())
            .unwrap_or_default();
        let mine: Vec<String> = listed
            .into_iter()
            .filter(|repo| cfg.repos.contains_key(repo) && claimed.insert(repo.clone()))
            .collect();
        owned.push(mine);
    }
    let main_lists_repos = cfg
        .boards
        .get(MAIN_BOARD)
        .and_then(|b| b.repos.as_ref())
        .is_some();
    if !main_lists_repos {
        owned[0].extend(
            cfg.repos
                .keys()
                .filter(|repo| !claimed.contains(*repo))
                .cloned(),
        );
    }
    keys.iter()
        .zip(owned)
        .map(|(key, repos)| build(cfg, key, repos))
        .collect()
}

fn build(cfg: &Config, key: &str, repos: Vec<String>) -> Board {
    let settings = cfg.boards.get(key).cloned().unwrap_or_default();
    let default_name = if key == MAIN_BOARD {
        MAIN_BOARD_NAME.to_string()
    } else {
        title_case(key)
    };
    Board {
        key: key.to_string(),
        name: settings
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(default_name),
        color: settings.color.unwrap_or_default(),
        repos,
        sources: settings
            .sources
            .clone()
            .unwrap_or_else(|| cfg.collector.sources.clone()),
        autonomy: settings.autonomy,
        refresh_minutes: settings.refresh_minutes.unwrap_or(cfg.refresh_minutes),
        work_hours: settings
            .work_hours
            .clone()
            .unwrap_or_else(|| cfg.work_hours.clone()),
        max_workers: settings.max_workers,
        filter: settings.filter.clone().unwrap_or_default(),
        settings,
    }
}

fn title_case(key: &str) -> String {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn key_from_name(name: &str) -> String {
    let slug: String = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    slug.split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RepoConfig;

    fn repo(path: &str) -> RepoConfig {
        RepoConfig {
            path: path.into(),
            base: "main".into(),
            worktrees: format!("{path}.wt"),
        }
    }

    fn two_repo_config() -> Config {
        let mut cfg = Config::default();
        cfg.repos.clear();
        cfg.repos.insert("acme/work".into(), repo("/tmp/work"));
        cfg.repos.insert("me/hobby".into(), repo("/tmp/hobby"));
        cfg
    }

    fn item(repo: Option<&str>) -> WorkItem {
        WorkItem {
            id: "github:x#1".into(),
            source: "github".into(),
            title: "t".into(),
            url: String::new(),
            rank: 1,
            reason: String::new(),
            kind: Default::default(),
            repo: repo.map(String::from),
            status: String::new(),
            brief: String::new(),
        }
    }

    #[test]
    fn a_config_without_boards_has_only_main_with_every_repo_and_source() {
        let cfg = two_repo_config();
        let boards = resolve(&cfg);
        assert_eq!(boards.len(), 1);
        let main = &boards[0];
        assert_eq!(main.key, MAIN_BOARD);
        assert_eq!(main.name, "Main");
        assert_eq!(
            main.repos,
            vec!["acme/work".to_string(), "me/hobby".to_string()]
        );
        assert_eq!(main.sources, cfg.collector.sources);
        assert_eq!(main.refresh_minutes, cfg.refresh_minutes);
    }

    #[test]
    fn a_board_that_lists_a_repo_takes_it_away_from_main() {
        let cfg = Config::parse(
            "[repos.\"acme/work\"]\npath = \"/tmp/w\"\nbase = \"main\"\nworktrees = \"/tmp/w.wt\"\n\
             [repos.\"me/hobby\"]\npath = \"/tmp/h\"\nbase = \"main\"\nworktrees = \"/tmp/h.wt\"\n\
             [boards.personal]\nname = \"Personal\"\ncolor = \"rose\"\nrepos = [\"me/hobby\", \"not/known\"]\nsources = [\"github\", \"gmail\"]\n",
        )
        .unwrap();
        let boards = resolve(&cfg);
        assert_eq!(
            boards.iter().map(|b| b.key.as_str()).collect::<Vec<_>>(),
            vec!["main", "personal"]
        );
        assert_eq!(boards[0].repos, vec!["acme/work".to_string()]);
        assert_eq!(boards[1].repos, vec!["me/hobby".to_string()]);
        assert_eq!(boards[1].color, BoardColor::Rose);
        assert_eq!(repo_owner(&boards, "me/hobby"), Some("personal"));
        assert_eq!(repo_owner(&boards, "other/repo"), None);
    }

    #[test]
    fn a_board_accepts_items_of_its_own_repos_and_items_nobody_owns() {
        let mut cfg = two_repo_config();
        cfg.boards.insert(
            "personal".into(),
            BoardConfig {
                repos: Some(vec!["me/hobby".into()]),
                ..Default::default()
            },
        );
        let boards = resolve(&cfg);
        let (main, personal) = (&boards[0], &boards[1]);
        assert!(personal.accepts(&boards, &item(Some("me/hobby"))));
        assert!(!main.accepts(&boards, &item(Some("me/hobby"))));
        assert!(main.accepts(&boards, &item(Some("acme/work"))));
        assert!(!personal.accepts(&boards, &item(Some("acme/work"))));
        assert!(personal.accepts(&boards, &item(None)));
        assert!(personal.accepts(&boards, &item(Some("someone/else"))));
    }

    #[test]
    fn the_effective_config_keeps_only_the_board_repos_sources_and_queries() {
        let mut cfg = two_repo_config();
        cfg.boards.insert(
            "personal".into(),
            BoardConfig {
                repos: Some(vec!["me/hobby".into()]),
                sources: Some(vec!["github".into(), "gmail".into()]),
                gmail_query: Some("label:home".into()),
                slack_queries: Some(vec!["from:me".into()]),
                jira_jql: Some("project = HOME".into()),
                refresh_minutes: Some(90),
                ..Default::default()
            },
        );
        let boards = resolve(&cfg);
        let effective = boards[1].effective_config(&cfg);
        assert_eq!(effective.repos.keys().collect::<Vec<_>>(), vec!["me/hobby"]);
        assert_eq!(
            effective.collector.sources,
            vec!["github".to_string(), "gmail".to_string()]
        );
        assert_eq!(effective.gmail.query, "label:home");
        assert_eq!(effective.slack.queries, vec!["from:me".to_string()]);
        assert_eq!(effective.refresh_minutes, 90);
        assert!(
            effective
                .collector
                .extra_instructions
                .contains("project = HOME")
        );
        assert!(effective.collector.extra_instructions.contains("me/hobby"));
        let main = boards[0].effective_config(&cfg);
        assert_eq!(main.repos.keys().collect::<Vec<_>>(), vec!["acme/work"]);
        assert_eq!(main.gmail.query, cfg.gmail.query);
    }

    #[test]
    fn main_without_boards_gets_no_extra_instructions() {
        let cfg = two_repo_config();
        let boards = resolve(&cfg);
        assert_eq!(boards[0].effective_config(&cfg), cfg);
    }

    #[test]
    fn an_unknown_board_key_falls_back_to_main() {
        let boards = resolve(&two_repo_config());
        assert_eq!(find(&boards, "gone").key, MAIN_BOARD);
    }

    #[test]
    fn colors_cycle_both_ways_and_names_become_keys() {
        assert_eq!(BoardColor::Slate.next(), BoardColor::Lotus);
        assert_eq!(BoardColor::Lotus.previous(), BoardColor::Slate);
        assert_eq!(BoardColor::default(), BoardColor::Lotus);
        assert_eq!(BoardColor::Blue.hex(), "#5b8def");
        assert_eq!(key_from_name("  Side Projects!! 2 "), "side-projects-2");
    }
}
