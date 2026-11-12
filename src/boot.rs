use std::process::Command;

use chrono::{DateTime, Utc};

pub fn boot_time() -> Option<DateTime<Utc>> {
    let seconds = if cfg!(target_os = "macos") {
        let output = Command::new("sysctl")
            .args(["-n", "kern.boottime"])
            .output()
            .ok()?;
        parse_kern_boottime(&String::from_utf8_lossy(&output.stdout))?
    } else {
        parse_proc_stat(&std::fs::read_to_string("/proc/stat").ok()?)?
    };
    DateTime::from_timestamp(seconds, 0)
}

fn parse_kern_boottime(raw: &str) -> Option<i64> {
    let after_sec = raw.split("sec =").nth(1)?;
    after_sec
        .trim_start()
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

fn parse_proc_stat(raw: &str) -> Option<i64> {
    raw.lines()
        .find_map(|line| line.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_seconds_from_the_macos_sysctl_line() {
        let raw = "{ sec = 1762921800, usec = 482113 } Wed Nov 12 09:30:00 2026\n";
        assert_eq!(parse_kern_boottime(raw), Some(1_762_921_800));
    }

    #[test]
    fn reads_btime_from_linux_proc_stat() {
        let raw = "cpu  1 2 3\nintr 5\nbtime 1762921800\nprocesses 9\n";
        assert_eq!(parse_proc_stat(raw), Some(1_762_921_800));
    }

    #[test]
    fn unknown_text_gives_no_boot_time() {
        assert_eq!(parse_kern_boottime("nothing here"), None);
        assert_eq!(parse_proc_stat("cpu 1 2 3"), None);
    }

    #[test]
    fn this_machine_reports_a_boot_time_in_the_past() {
        let booted = boot_time().expect("boot time");
        assert!(booted < Utc::now());
    }
}
