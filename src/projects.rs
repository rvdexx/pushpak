use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};

use crate::paths::expand_home;

const FALLBACK_BASE: &str = "main";
const WORKTREE_SUFFIX: &str = ".wt";

#[derive(Clone, Debug, PartialEq)]
pub struct Detected {
    pub name: String,
    pub path: String,
    pub base: String,
    pub worktrees: String,
}

pub fn detect(typed: &str) -> Result<Detected> {
    let folder = expand_home(typed.trim());
    if !folder.is_dir() {
        bail!("{} is not a folder.", with_tilde(&folder));
    }
    let top = git(&folder, &["rev-parse", "--show-toplevel"])
        .map_err(|_| anyhow!("{} is not inside a git repo.", with_tilde(&folder)))?;
    let top = PathBuf::from(top);
    let remote = git(&top, &["remote", "get-url", "origin"])
        .map_err(|_| anyhow!("The repo has no origin remote, so its GitHub name is unknown."))?;
    let name = github_name(&remote)
        .with_context(|| format!("Its origin ({remote}) is not a GitHub repo."))?;
    let base = git(
        &top,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .ok()
    .and_then(|reference| base_branch(&reference))
    .unwrap_or_else(|| FALLBACK_BASE.to_string());
    let worktrees = PathBuf::from(format!("{}{WORKTREE_SUFFIX}", top.display()));
    Ok(Detected {
        name,
        path: with_tilde(&top),
        base,
        worktrees: with_tilde(&worktrees),
    })
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("run git")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn github_name(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let after_host = remote
        .strip_prefix("git@github.com:")
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))
        .or_else(|| remote.strip_prefix("https://github.com/"))
        .or_else(|| remote.strip_prefix("http://github.com/"))?;
    let name = after_host.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = name.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(repo), None) if !owner.is_empty() && !repo.is_empty() => {
            Some(format!("{owner}/{repo}"))
        }
        _ => None,
    }
}

pub fn base_branch(origin_head: &str) -> Option<String> {
    let branch = origin_head.trim().strip_prefix("origin/")?;
    (!branch.is_empty()).then(|| branch.to_string())
}

pub fn with_tilde(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_names_come_from_every_common_remote_form() {
        for remote in [
            "git@github.com:acme/webapp.git",
            "git@github.com:acme/webapp",
            "https://github.com/acme/webapp.git",
            "https://github.com/acme/webapp/",
            "ssh://git@github.com/acme/webapp.git",
        ] {
            assert_eq!(
                github_name(remote).as_deref(),
                Some("acme/webapp"),
                "{remote}"
            );
        }
        assert_eq!(github_name("git@gitlab.com:acme/x.git"), None);
        assert_eq!(github_name("https://github.com/acme"), None);
    }

    #[test]
    fn the_base_branch_comes_from_origin_head() {
        assert_eq!(base_branch("origin/develop").as_deref(), Some("develop"));
        assert_eq!(base_branch("origin/"), None);
        assert_eq!(base_branch("develop"), None);
    }

    #[test]
    fn a_real_repo_is_detected_with_its_worktree_folder_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("demo");
        std::fs::create_dir(&repo).unwrap();
        let run = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(&repo)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        };
        run(&["init", "-q"]);
        run(&["remote", "add", "origin", "git@github.com:me/demo.git"]);
        run(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/develop",
        ]);
        let found = detect(&repo.join(".").to_string_lossy()).unwrap();
        assert_eq!(found.name, "me/demo");
        assert_eq!(found.base, "develop");
        assert!(found.worktrees.ends_with("demo.wt"));
    }

    #[test]
    fn a_folder_that_is_not_a_repo_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let err = detect(&dir.path().to_string_lossy()).unwrap_err();
        assert!(format!("{err:#}").contains("not inside a git repo"));
        assert!(detect("/no/such/folder").is_err());
    }
}
