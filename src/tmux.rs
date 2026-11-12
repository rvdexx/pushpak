use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

fn tmux(args: &[&str]) -> Result<String> {
    let output = Command::new("tmux")
        .args(args)
        .output()
        .context("run tmux")?;
    if !output.status.success() {
        bail!(
            "tmux {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string())
}

pub fn inside_tmux() -> bool {
    std::env::var_os("TMUX").is_some()
}

fn is_old_window(target: &str) -> bool {
    target.starts_with('@')
}

fn exact(target: &str) -> String {
    if is_old_window(target) {
        target.to_string()
    } else {
        format!("={target}")
    }
}

pub struct BackKey {
    original: String,
}

const BACK_KEY: &str = "b";

pub fn bind_back_key(session_prefix: &str, board_pane: Option<&str>) -> Result<BackKey> {
    let current = tmux(&["list-keys", "-T", "prefix", BACK_KEY]).unwrap_or_default();
    let original = if is_back_key(&current, session_prefix) {
        String::new()
    } else {
        current
    };
    let in_worker = format!(
        "#{{||:#{{m:{session_prefix}*,#{{session_name}}}},#{{m:{}*,#{{session_name}}}}}}",
        crate::migrate::OLD_SESSION_PREFIX
    );
    let back = match board_pane {
        Some(pane) => format!("select-window -t {pane} ; switch-client -t {pane}"),
        None => "detach-client".to_string(),
    };
    let fallback = bound_command(&original);
    let mut args = vec![
        "bind-key", "-T", "prefix", BACK_KEY, "if-shell", "-F", &in_worker, &back,
    ];
    if let Some(command) = &fallback {
        args.push(command);
    }
    tmux(&args)?;
    Ok(BackKey { original })
}

impl BackKey {
    pub fn restore(self) -> Result<()> {
        if self.original.trim().is_empty() {
            tmux(&["unbind-key", "-T", "prefix", BACK_KEY])?;
            return Ok(());
        }
        let file = std::env::temp_dir().join(format!("pushpak-key-{}.conf", std::process::id()));
        std::fs::write(&file, &self.original)?;
        let result = tmux(&["source-file", &file.to_string_lossy()]);
        let _ = std::fs::remove_file(&file);
        result.map(|_| ())
    }
}

fn is_back_key(binding: &str, session_prefix: &str) -> bool {
    binding.contains("if-shell") && binding.contains(&format!("#{{m:{session_prefix}*"))
}

fn bound_command(binding: &str) -> Option<String> {
    let tokens: Vec<&str> = binding.split_whitespace().collect();
    let key_at = tokens
        .windows(2)
        .position(|pair| pair == ["prefix", BACK_KEY])?
        + 2;
    let command = tokens[key_at..].join(" ");
    (!command.is_empty()).then_some(command)
}

pub fn new_session(
    name: &str,
    cwd: &Path,
    env: &[(&str, String)],
    command: &str,
) -> Result<String> {
    let cwd = cwd.to_string_lossy().to_string();
    let env_pairs: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let mut args = vec![
        "new-session",
        "-d",
        "-P",
        "-F",
        "#{session_name}",
        "-s",
        name,
        "-c",
        &cwd,
    ];
    for pair in &env_pairs {
        args.push("-e");
        args.push(pair);
    }
    args.push(command);
    tmux(&args)
}

pub fn switch_to(session: &str) -> Result<()> {
    tmux(&["switch-client", "-t", &exact(session)])?;
    Ok(())
}

pub fn kill_session(target: &str) -> Result<()> {
    let verb = if is_old_window(target) {
        "kill-window"
    } else {
        "kill-session"
    };
    tmux(&[verb, "-t", &exact(target)])?;
    Ok(())
}

pub fn attachable_session(target: &str) -> Result<String> {
    if !is_old_window(target) {
        return Ok(target.to_string());
    }
    tmux(&["select-window", "-t", target])?;
    tmux(&["display-message", "-p", "-t", target, "#{session_name}"])
}

pub fn live_sessions() -> Result<HashSet<String>> {
    let mut live = list("list-sessions", "#{session_name}")?;
    live.extend(list("list-windows", "#{window_id}")?);
    Ok(live)
}

fn list(verb: &str, format: &str) -> Result<HashSet<String>> {
    let mut args = vec![verb, "-F", format];
    if verb == "list-windows" {
        args.push("-a");
    }
    let output = Command::new("tmux")
        .args(&args)
        .output()
        .context("run tmux")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("no server running") || stderr.contains("error connecting") {
            return Ok(HashSet::new());
        }
        bail!("tmux {verb}: {}", stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

const CAPTURE_SLACK: usize = 4;

pub fn capture(session: &str, lines: usize) -> Result<String> {
    let start = format!("-{}", lines * CAPTURE_SLACK);
    let target = pane_target(session);
    let text = tmux(&["capture-pane", "-p", "-J", "-t", &target, "-S", &start])?;
    Ok(crate::screen::worker_view(&text, lines))
}

fn pane_target(session: &str) -> String {
    if is_old_window(session) {
        session.to_string()
    } else {
        format!("{}:", exact(session))
    }
}

pub fn type_line_args(session: &str, text: &str) -> [Vec<String>; 2] {
    let target = pane_target(session);
    let typed = ["send-keys", "-t", &target, "-l", "--", text]
        .map(String::from)
        .to_vec();
    let enter = ["send-keys", "-t", &target, "Enter"]
        .map(String::from)
        .to_vec();
    [typed, enter]
}

pub fn type_line(session: &str, text: &str) -> Result<()> {
    for args in type_line_args(session, text) {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        tmux(&args)?;
    }
    Ok(())
}

pub fn open_command(template: &[String], session: &str) -> Option<Command> {
    let (program, rest) = template.split_first()?;
    let mut command = Command::new(program);
    command.args(rest.iter().map(|arg| arg.replace("{session}", session)));
    Some(command)
}

pub fn shell_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_typed_literally_then_entered() {
        let [typed, enter] = type_line_args("pushpak-fix", "-t x; kill-server");
        assert_eq!(
            typed,
            [
                "send-keys",
                "-t",
                "=pushpak-fix:",
                "-l",
                "--",
                "-t x; kill-server"
            ]
        );
        assert_eq!(enter, ["send-keys", "-t", "=pushpak-fix:", "Enter"]);
        let [old_window, _] = type_line_args("@7", "hi");
        assert_eq!(old_window[2], "@7");
    }

    #[test]
    fn shell_quote_survives_single_quotes() {
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        let out = Command::new("sh")
            .arg("-c")
            .arg(format!("printf %s {}", shell_quote("a 'b' $c")))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "a 'b' $c");
    }

    #[test]
    fn back_key_keeps_the_original_b_binding_as_its_fallback() {
        assert_eq!(
            bound_command("bind-key -T prefix b send-prefix").as_deref(),
            Some("send-prefix")
        );
        assert_eq!(
            bound_command("bind-key -r -T prefix b choose-client -Z").as_deref(),
            Some("choose-client -Z")
        );
        assert_eq!(bound_command(""), None);
        let ours =
            "bind-key -T prefix b if-shell -F \"#{m:pushpak*,#{session_name}}\" detach-client";
        assert!(is_back_key(ours, "pushpak"));
        assert!(!is_back_key("bind-key -T prefix b send-prefix", "pushpak"));
    }

    #[test]
    fn open_command_puts_the_session_into_every_placeholder() {
        let template: Vec<String> = [
            "open",
            "-na",
            "Ghostty",
            "--args",
            "-e",
            "tmux",
            "attach-session",
            "-t",
            "={session}",
        ]
        .map(String::from)
        .to_vec();
        let command = open_command(&template, "pushpak-fix-ab12").unwrap();
        assert_eq!(command.get_program(), "open");
        let args: Vec<_> = command
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert_eq!(args.last().unwrap(), "=pushpak-fix-ab12");
        assert!(open_command(&[], "x").is_none());
    }
}
