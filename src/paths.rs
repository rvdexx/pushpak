use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;

use anyhow::{Context, Result};

#[derive(Clone, Debug)]
pub struct Paths {
    pub config_file: PathBuf,
    pub db_file: PathBuf,
    pub state_dir: PathBuf,
    pub socket: PathBuf,
    pub outbox: PathBuf,
    pub cards_dir: PathBuf,
    pub log_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> Result<Self> {
        if let Ok(root) = std::env::var("PUSHPAK_HOME") {
            return Ok(Self::under(PathBuf::from(root)));
        }
        let home = dirs::home_dir().context("no home directory")?;
        let state_dir = home.join(".local/state/pushpak");
        Ok(Self {
            config_file: home.join(".config/pushpak/config.toml"),
            db_file: home.join(".local/share/pushpak/pushpak.db"),
            socket: state_dir.join("pushpak.sock"),
            outbox: state_dir.join("outbox.jsonl"),
            cards_dir: state_dir.join("cards"),
            log_dir: state_dir.join("logs"),
            state_dir,
        })
    }

    pub fn under(root: PathBuf) -> Self {
        let state_dir = root.join("state");
        Self {
            config_file: root.join("config.toml"),
            db_file: root.join("pushpak.db"),
            socket: short_socket_path(state_dir.join("pushpak.sock")),
            outbox: state_dir.join("outbox.jsonl"),
            cards_dir: state_dir.join("cards"),
            log_dir: state_dir.join("logs"),
            state_dir,
        }
    }

    pub fn ensure(&self) -> Result<()> {
        for dir in [
            self.config_file.parent(),
            self.db_file.parent(),
            Some(self.state_dir.as_path()),
            Some(self.cards_dir.as_path()),
            Some(self.log_dir.as_path()),
        ]
        .into_iter()
        .flatten()
        {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        Ok(())
    }

    pub fn card_dir(&self, card_id: &str) -> PathBuf {
        self.cards_dir.join(safe_file_name(card_id))
    }
}

const SOCKET_PATH_LIMIT: usize = 100;

fn short_socket_path(preferred: PathBuf) -> PathBuf {
    if preferred.as_os_str().len() < SOCKET_PATH_LIMIT {
        return preferred;
    }
    let mut hasher = DefaultHasher::new();
    preferred.hash(&mut hasher);
    PathBuf::from(format!("/tmp/pushpak-{:016x}.sock", hasher.finish()))
}

pub fn safe_file_name(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn expand_home(raw: &str) -> PathBuf {
    match (raw.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_roots_get_a_short_socket_path() {
        let long = Paths::under(PathBuf::from(format!("/{}", "x".repeat(120))));
        assert!(long.socket.as_os_str().len() < SOCKET_PATH_LIMIT);
        assert!(long.socket.starts_with("/tmp"));
        let short = Paths::under(PathBuf::from("/r"));
        assert_eq!(short.socket, PathBuf::from("/r/state/pushpak.sock"));
    }
}
