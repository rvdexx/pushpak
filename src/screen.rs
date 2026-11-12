const RULE: char = '─';
const RULE_MIN_WIDTH: usize = 20;
const PROMPT_MARKS: [char; 2] = ['❯', '>'];
const TOOL_DETAIL_MARK: char = '⎿';
const TOOL_DETAIL_INDENT: usize = 5;

pub fn worker_view(screen: &str, lines: usize) -> String {
    let all: Vec<&str> = screen.lines().collect();
    let above_input = &all[..input_box_start(&all).unwrap_or(all.len())];
    let kept = without_tool_details(above_input);
    let trimmed = trim_blank_edges(&kept);
    let keep_from = trimmed.len().saturating_sub(lines);
    trimmed[keep_from..].join("\n")
}

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    let starts_as_rule = line.starts_with(RULE) && line.ends_with(RULE);
    starts_as_rule && line.chars().filter(|c| *c == RULE).count() >= RULE_MIN_WIDTH
}

fn is_prompt(line: &str) -> bool {
    line.trim_start().starts_with(PROMPT_MARKS)
}

fn input_box_start(lines: &[&str]) -> Option<usize> {
    (0..lines.len().saturating_sub(1))
        .rev()
        .find(|&at| is_rule(lines[at]) && is_prompt(lines[at + 1]))
}

fn indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

fn without_tool_details<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let mut kept = Vec::with_capacity(lines.len());
    let mut in_detail = false;
    for line in lines {
        let starts_detail = line.trim_start().starts_with(TOOL_DETAIL_MARK);
        let continues_detail =
            in_detail && !line.trim().is_empty() && indent(line) >= TOOL_DETAIL_INDENT;
        in_detail = starts_detail || continues_detail;
        if !in_detail {
            kept.push(*line);
        }
    }
    kept
}

fn trim_blank_edges<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let first = lines.iter().position(|l| !l.trim().is_empty());
    let last = lines.iter().rposition(|l| !l.trim().is_empty());
    match (first, last) {
        (Some(first), Some(last)) => lines[first..=last].iter().map(|l| l.trim_end()).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: &str = "\
⏺ Bash(pnpm generate)
  ⎿  Updated spikes/mapi-a3/SNAPSHOT.md (+1 -7)
     > tsx scripts/generate.ts --check
     … +30 lines
  ⎿  Allowed by auto mode
  Ran 1 shell command
⏺ Develop moved again, so I merged it.
  The write count holds at 77.
⏺ The #2269 comment is posted.

✻ Crunched for 1m 3s · done 10:19 AM · 1 shell still running

────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────
   Opus 5.5 (medium) |  ~/acme/webapp.wt/pushpak | 22%
  ⏵⏵ auto mode on · 1 shell · ← 3 agents
";

    #[test]
    fn drops_the_input_box_and_footer_but_keeps_the_status_line() {
        let view = worker_view(SCREEN, 50);
        assert!(view.ends_with("✻ Crunched for 1m 3s · done 10:19 AM · 1 shell still running"));
        assert!(!view.contains('❯'));
        assert!(!view.contains("auto mode on"));
        assert!(!view.contains("Opus 5.5"));
    }

    #[test]
    fn drops_tool_output_details_but_keeps_messages() {
        let view = worker_view(SCREEN, 50);
        assert!(!view.contains("SNAPSHOT.md"));
        assert!(!view.contains("+30 lines"));
        assert!(!view.contains("Allowed by auto mode"));
        assert!(view.contains("⏺ Bash(pnpm generate)"));
        assert!(view.contains("  Ran 1 shell command"));
        assert!(view.contains("  The write count holds at 77."));
    }

    #[test]
    fn keeps_only_the_last_lines_asked_for() {
        let view = worker_view(SCREEN, 2);
        assert_eq!(
            view,
            "\n✻ Crunched for 1m 3s · done 10:19 AM · 1 shell still running"
        );
    }

    #[test]
    fn drops_an_input_box_whose_top_rule_carries_a_session_label() {
        let screen = "⏺ Rebased.\n\n──────────────────────── Webapp PR #2273 rebase ──\n❯\n────────────────────────────\n  ⏵⏵ auto mode on";
        assert_eq!(worker_view(screen, 50), "⏺ Rebased.");
    }

    #[test]
    fn leaves_a_screen_without_an_input_box_whole() {
        let dialog = "⏺ Bash(git push)\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. No";
        assert_eq!(worker_view(dialog, 50), dialog);
    }
}
