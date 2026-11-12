use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

pub trait ExternalApp: Sync {
    fn key(&self) -> &'static str;
    fn title(&self) -> &'static str;
    fn about(&self) -> &'static str;
    fn binary(&self) -> &'static str;
    fn homepage(&self) -> &'static str;
    fn installer(&self) -> Installer;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installer {
    UvTool { package: &'static str },
}

const UV: &str = "uv";
const UV_INSTALL_HINT: &str = "curl -LsSf https://astral.sh/uv/install.sh | sh";

impl Installer {
    pub fn needs(self) -> &'static str {
        match self {
            Installer::UvTool { .. } => UV,
        }
    }

    pub fn needs_hint(self) -> &'static str {
        match self {
            Installer::UvTool { .. } => UV_INSTALL_HINT,
        }
    }

    fn args(self, update: bool) -> Vec<String> {
        match self {
            Installer::UvTool { package } => {
                let verb = if update { "upgrade" } else { "install" };
                vec!["tool".into(), verb.into(), package.into()]
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppState {
    Installed { path: PathBuf, version: String },
    Missing,
    NeedsTool(&'static str),
}

impl AppState {
    pub fn path(&self) -> Option<&Path> {
        match self {
            AppState::Installed { path, .. } => Some(path),
            _ => None,
        }
    }
}

pub struct ClaudeSwap;

impl ExternalApp for ClaudeSwap {
    fn key(&self) -> &'static str {
        "cswap"
    }

    fn title(&self) -> &'static str {
        "claude-swap"
    }

    fn about(&self) -> &'static str {
        "Keeps several Claude accounts signed in and reports how much of each account's 5-hour and 7-day limits is used. Pushpak uses it to run workers and refreshes on the account you pick, and to switch accounts before one runs out."
    }

    fn binary(&self) -> &'static str {
        "cswap"
    }

    fn homepage(&self) -> &'static str {
        "https://pypi.org/project/claude-swap/"
    }

    fn installer(&self) -> Installer {
        Installer::UvTool {
            package: "claude-swap",
        }
    }
}

pub static CLAUDE_SWAP: ClaudeSwap = ClaudeSwap;

pub static APPS: [&dyn ExternalApp; 1] = [&CLAUDE_SWAP];

pub fn by_key(key: &str) -> Option<&'static dyn ExternalApp> {
    APPS.iter().copied().find(|app| app.key() == key)
}

const USER_BIN: &str = ".local/bin";

pub fn locate(binary: &str) -> Option<PathBuf> {
    if binary.contains('/') {
        let path = crate::paths::expand_home(binary);
        return path.is_file().then_some(path);
    }
    let on_path = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
        .unwrap_or_default();
    let user_bin = dirs::home_dir().map(|home| home.join(USER_BIN));
    on_path
        .into_iter()
        .chain(user_bin)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

pub fn detect(app: &dyn ExternalApp, binary: Option<&str>) -> AppState {
    match locate(binary.unwrap_or(app.binary())) {
        Some(path) => {
            let version = version_of(&path).unwrap_or_default();
            AppState::Installed { path, version }
        }
        None if locate(app.installer().needs()).is_none() => {
            AppState::NeedsTool(app.installer().needs())
        }
        None => AppState::Missing,
    }
}

fn version_of(path: &Path) -> Option<String> {
    let output = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    parse_version(&String::from_utf8_lossy(&output.stdout))
}

pub fn parse_version(text: &str) -> Option<String> {
    text.lines()
        .next()?
        .split_whitespace()
        .last()
        .map(|word| word.trim_start_matches('v').to_string())
}

pub fn install_command(app: &dyn ExternalApp, update: bool) -> Result<(PathBuf, Vec<String>)> {
    let installer = app.installer();
    let Some(tool) = locate(installer.needs()) else {
        bail!(
            "{} needs {} to install. Install it with: {}",
            app.title(),
            installer.needs(),
            installer.needs_hint()
        );
    };
    Ok((tool, installer.args(update)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_the_last_word_of_the_first_line() {
        assert_eq!(parse_version("cswap 0.26.0\n").as_deref(), Some("0.26.0"));
        assert_eq!(parse_version("tool v1.2\nmore").as_deref(), Some("1.2"));
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn claude_swap_installs_and_updates_as_a_uv_tool() {
        let installer = CLAUDE_SWAP.installer();
        assert_eq!(installer.needs(), "uv");
        assert_eq!(installer.args(false), ["tool", "install", "claude-swap"]);
        assert_eq!(installer.args(true), ["tool", "upgrade", "claude-swap"]);
        assert_eq!(by_key("cswap").map(|a| a.title()), Some("claude-swap"));
    }

    #[test]
    fn a_missing_binary_is_not_installed() {
        let state = detect(&CLAUDE_SWAP, Some("/no/such/pushpak-test-binary"));
        assert!(matches!(state, AppState::Missing | AppState::NeedsTool(_)));
        assert_eq!(state.path(), None);
    }

    #[test]
    fn an_explicit_path_is_found_and_its_version_read() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fake-cswap");
        std::fs::write(&fake, "#!/bin/sh\necho 'cswap 9.9.9'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let state = detect(&CLAUDE_SWAP, Some(&fake.to_string_lossy()));
        assert_eq!(
            state,
            AppState::Installed {
                path: fake,
                version: "9.9.9".into()
            }
        );
    }
}
