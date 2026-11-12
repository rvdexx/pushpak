use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::config::Config;
use crate::config_edit::{self, Value as Setting};
use crate::paths::Paths;

const RUNNING: &str = "Running";

#[derive(Debug, PartialEq)]
pub struct Tailnet {
    pub host: String,
    pub login: String,
}

pub fn parse_status(raw: &str) -> Result<Tailnet> {
    let status: Value = serde_json::from_str(raw).context("tailscale status is not JSON")?;
    let state = status["BackendState"].as_str().unwrap_or_default();
    if state != RUNNING {
        bail!("Tailscale is not connected (state: {state}). Open Tailscale and sign in first.");
    }
    let me = &status["Self"];
    let host = me["DNSName"]
        .as_str()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_string();
    if host.is_empty() {
        bail!(
            "Tailscale did not report a name for this Mac. Turn on MagicDNS in the admin console."
        );
    }
    let user_id = me["UserID"].to_string();
    let login = status["User"][&user_id]["LoginName"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if login.is_empty() {
        bail!("Tailscale did not report who is signed in on this Mac.");
    }
    Ok(Tailnet { host, login })
}

fn read_tailnet() -> Result<Tailnet> {
    let output = Command::new("tailscale")
        .args(["status", "--json"])
        .output()
        .context("run tailscale; install it with brew install tailscale or the Mac app")?;
    if !output.status.success() {
        bail!(
            "tailscale status failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    parse_status(&String::from_utf8_lossy(&output.stdout))
}

pub fn serve_command(port: u16) -> String {
    format!("tailscale serve --bg --https=443 http://127.0.0.1:{port}")
}

pub fn url(host: &str) -> String {
    format!("https://{host}/")
}

pub fn run(paths: &Paths) -> Result<()> {
    paths.ensure()?;
    let tailnet = read_tailnet()?;
    let file = &paths.config_file;
    let current = Config::load(file)?.web;
    config_edit::set(file, &["web", "host"], Setting::Text(tailnet.host.clone()))?;
    let login = if current.allowed_login.trim().is_empty() {
        config_edit::set(
            file,
            &["web", "allowed_login"],
            Setting::Text(tailnet.login.clone()),
        )?;
        tailnet.login.clone()
    } else {
        current.allowed_login.clone()
    };
    let cfg = config_edit::set(file, &["web", "enabled"], Setting::Bool(true))?;
    let port = cfg.web.port;
    println!("Phone app turned on in {}.", file.display());
    println!("  Mac name:      {}", tailnet.host);
    println!("  Allowed login: {login}");
    if login != tailnet.login {
        println!(
            "  Note: this Mac is signed in to Tailscale as {}, but the config allows {login}.",
            tailnet.login
        );
    }
    println!();
    println!("1. Publish the board on your tailnet (once; it stays after a restart):");
    println!("     {}", serve_command(port));
    println!("2. Start or restart pushpak. It listens on 127.0.0.1:{port} only.");
    println!("3. On the iPhone, open {} in Safari.", url(&tailnet.host));
    println!("   Tap Share, then Add to Home Screen. Open Pushpak from the home screen.");
    println!("4. To get notifications, tap Settings in the app, then Turn on notifications.");
    println!();
    println!("To stop publishing later: tailscale serve --https=443 off");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_mac_name_and_the_signed_in_login() {
        let raw = r#"{
            "BackendState": "Running",
            "Self": {"DNSName": "mac.tail.ts.net.", "UserID": 42},
            "User": {"42": {"LoginName": "dex@example.com"}}
        }"#;
        assert_eq!(
            parse_status(raw).unwrap(),
            Tailnet {
                host: "mac.tail.ts.net".into(),
                login: "dex@example.com".into()
            }
        );
    }

    #[test]
    fn a_stopped_tailscale_is_explained() {
        let raw = r#"{"BackendState": "Stopped", "Self": {}}"#;
        let err = parse_status(raw).unwrap_err().to_string();
        assert!(err.contains("not connected"), "{err}");
    }

    #[test]
    fn the_serve_command_points_at_the_local_port() {
        assert_eq!(
            serve_command(7878),
            "tailscale serve --bg --https=443 http://127.0.0.1:7878"
        );
    }
}
