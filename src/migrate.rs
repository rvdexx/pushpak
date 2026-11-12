use std::os::unix::fs::{FileTypeExt, symlink};
use std::os::unix::net::UnixStream;
use std::path::Path;

use anyhow::{Context, Result, bail};

const OLD_NAME: &str = "cockpit";
const NEW_NAME: &str = "pushpak";
const MOVED_DIRS: [&str; 3] = [".config", ".local/share", ".local/state"];
const DB_SUFFIXES: [&str; 3] = ["db", "db-wal", "db-shm"];
const PREFIX_KEYS: [&str; 2] = ["tmux_session", "session_prefix"];

pub const OLD_SESSION_PREFIX: &str = OLD_NAME;

pub fn from_cockpit(home: &Path) -> Result<Vec<String>> {
    refuse_while_old_board_runs(home)?;
    let mut notes = Vec::new();
    for base in MOVED_DIRS {
        let old = home.join(base).join(OLD_NAME);
        let new = home.join(base).join(NEW_NAME);
        if !is_real_dir(&old) {
            continue;
        }
        if new.exists() {
            notes.push(format!(
                "Both {} and {} exist; using {} and leaving the old one alone.",
                old.display(),
                new.display(),
                new.display()
            ));
            continue;
        }
        std::fs::rename(&old, &new)
            .with_context(|| format!("move {} to {}", old.display(), new.display()))?;
        symlink(&new, &old).with_context(|| format!("link {}", old.display()))?;
        notes.push(format!("Moved {} to {}.", old.display(), new.display()));
    }
    rename_database(&home.join(".local/share").join(NEW_NAME))?;
    link_old_socket(&home.join(".local/state").join(NEW_NAME))?;
    rewrite_config(&home.join(".config").join(NEW_NAME).join("config.toml"))?;
    Ok(notes)
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn refuse_while_old_board_runs(home: &Path) -> Result<()> {
    let old_state = home.join(".local/state").join(OLD_NAME);
    let old_socket = old_state.join(format!("{OLD_NAME}.sock"));
    let socket_is_real =
        std::fs::symlink_metadata(&old_socket).is_ok_and(|m| m.file_type().is_socket());
    if is_real_dir(&old_state) && socket_is_real && UnixStream::connect(&old_socket).is_ok() {
        bail!(
            "The old {OLD_NAME} board is still running. Quit it with q, then start {NEW_NAME} again. \
Your workers keep running."
        );
    }
    Ok(())
}

fn rename_database(share: &Path) -> Result<()> {
    if share.join(format!("{NEW_NAME}.db")).exists() {
        return Ok(());
    }
    for suffix in DB_SUFFIXES {
        let old = share.join(format!("{OLD_NAME}.{suffix}"));
        if old.exists() {
            std::fs::rename(&old, share.join(format!("{NEW_NAME}.{suffix}")))
                .with_context(|| format!("rename {}", old.display()))?;
        }
    }
    Ok(())
}

fn link_old_socket(state: &Path) -> Result<()> {
    if !state.is_dir() {
        return Ok(());
    }
    let old_socket = state.join(format!("{OLD_NAME}.sock"));
    match std::fs::symlink_metadata(&old_socket) {
        Ok(meta) if meta.file_type().is_symlink() => return Ok(()),
        Ok(_) => std::fs::remove_file(&old_socket)
            .with_context(|| format!("remove stale {}", old_socket.display()))?,
        Err(_) => {}
    }
    symlink(format!("{NEW_NAME}.sock"), &old_socket)
        .with_context(|| format!("link {}", old_socket.display()))
}

fn rewrite_config(file: &Path) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Ok(());
    };
    let rewritten = renamed_config(&text);
    if rewritten != text {
        std::fs::write(file, rewritten).with_context(|| format!("write {}", file.display()))?;
    }
    Ok(())
}

fn renamed_config(text: &str) -> String {
    let mut out: String = text
        .lines()
        .map(|line| {
            let mut line = line.to_string();
            for base in MOVED_DIRS {
                line = line.replace(&format!("{base}/{OLD_NAME}"), &format!("{base}/{NEW_NAME}"));
            }
            let key = line.split('=').next().unwrap_or_default().trim();
            if PREFIX_KEYS.contains(&key) && line.contains(&format!("\"{OLD_NAME}\"")) {
                line = line.replace(&format!("\"{OLD_NAME}\""), &format!("\"{NEW_NAME}\""));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub fn adopt_keychain_secret(entry: &keyring::Entry, new_service: &str, account: &str) {
    if entry.get_password().is_ok() {
        return;
    }
    let old_service = new_service.replacen(NEW_NAME, OLD_NAME, 1);
    let Ok(old) = keyring::Entry::new(&old_service, account) else {
        return;
    };
    if let Ok(secret) = old.get_password()
        && entry.set_password(&secret).is_ok()
    {
        let _ = old.delete_credential();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old_layout(home: &Path) {
        let config = home.join(".config/cockpit");
        let share = home.join(".local/share/cockpit");
        let state = home.join(".local/state/cockpit/scratch");
        for dir in [&config, &share, &state] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(
            config.join("config.toml"),
            "tmux_session = \"cockpit\"\nscratch_dir = \"~/.local/state/cockpit/scratch\"\ntitle = \"cockpit notes\"\n",
        )
        .unwrap();
        std::fs::write(share.join("cockpit.db"), "db").unwrap();
        std::fs::write(share.join("cockpit.db-wal"), "wal").unwrap();
    }

    #[test]
    fn moves_every_folder_and_leaves_links_at_the_old_paths() {
        let home = tempfile::tempdir().unwrap();
        old_layout(home.path());
        let notes = from_cockpit(home.path()).unwrap();
        assert_eq!(notes.len(), 3);
        for base in MOVED_DIRS {
            let old = home.path().join(base).join("cockpit");
            assert!(std::fs::symlink_metadata(&old).unwrap().is_symlink());
            assert!(home.path().join(base).join("pushpak").is_dir());
        }
        assert!(home.path().join(".local/state/cockpit/scratch").is_dir());
    }

    #[test]
    fn renames_the_database_with_its_journal() {
        let home = tempfile::tempdir().unwrap();
        old_layout(home.path());
        from_cockpit(home.path()).unwrap();
        let share = home.path().join(".local/share/pushpak");
        assert_eq!(
            std::fs::read_to_string(share.join("pushpak.db")).unwrap(),
            "db"
        );
        assert_eq!(
            std::fs::read_to_string(share.join("pushpak.db-wal")).unwrap(),
            "wal"
        );
        assert!(!share.join("cockpit.db").exists());
    }

    #[test]
    fn old_socket_path_points_at_the_new_socket() {
        let home = tempfile::tempdir().unwrap();
        old_layout(home.path());
        from_cockpit(home.path()).unwrap();
        let link = home.path().join(".local/state/cockpit/cockpit.sock");
        assert_eq!(std::fs::read_link(link).unwrap(), Path::new("pushpak.sock"));
    }

    #[test]
    fn config_paths_and_session_prefix_follow_the_new_name() {
        let renamed = renamed_config(
            "tmux_session = \"cockpit\"\nscratch_dir = \"~/.local/state/cockpit/scratch\"\ntitle = \"cockpit notes\"\n",
        );
        assert_eq!(
            renamed,
            "tmux_session = \"pushpak\"\nscratch_dir = \"~/.local/state/pushpak/scratch\"\ntitle = \"cockpit notes\"\n"
        );
    }

    #[test]
    fn running_twice_changes_nothing_more() {
        let home = tempfile::tempdir().unwrap();
        old_layout(home.path());
        from_cockpit(home.path()).unwrap();
        assert!(from_cockpit(home.path()).unwrap().is_empty());
    }

    #[test]
    fn a_fresh_machine_has_nothing_to_move() {
        let home = tempfile::tempdir().unwrap();
        assert!(from_cockpit(home.path()).unwrap().is_empty());
    }

    #[test]
    fn refuses_while_the_old_board_listens() {
        let home = tempfile::tempdir().unwrap();
        old_layout(home.path());
        let socket = home.path().join(".local/state/cockpit/cockpit.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let err = from_cockpit(home.path()).unwrap_err().to_string();
        assert!(err.contains("still running"));
        assert!(is_real_dir(&home.path().join(".config/cockpit")));
    }
}
