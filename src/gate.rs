use serde_json::Value;

use crate::config::OutwardRules;
use crate::model::Autonomy;
use crate::sources::connector_family;

const CONNECTOR_PREFIX: &str = "mcp__claude_ai_";

#[derive(Debug, PartialEq, Eq)]
pub enum GateDecision {
    Allow,
    AskUser,
}

pub fn decide(
    rules: &OutwardRules,
    autonomy: Autonomy,
    tool_name: &str,
    tool_input: &Value,
) -> GateDecision {
    let needs_user = match autonomy {
        Autonomy::Ask => is_outward(rules, tool_name, tool_input),
        Autonomy::Autopilot => autopilot_asks(rules, tool_name),
        Autonomy::Autonomous => false,
    };
    if needs_user {
        GateDecision::AskUser
    } else {
        GateDecision::Allow
    }
}

fn autopilot_asks(rules: &OutwardRules, tool_name: &str) -> bool {
    matches_any(&rules.autopilot_asks, tool_name)
}

fn family_name(tool_name: &str) -> Option<String> {
    let rest = tool_name.strip_prefix(CONNECTOR_PREFIX)?;
    let (server, tool) = rest.split_once("__")?;
    let family = connector_family(server);
    (family != server).then(|| format!("{CONNECTOR_PREFIX}{family}__{tool}"))
}

fn matches_any(patterns: &[String], tool_name: &str) -> bool {
    let family = family_name(tool_name);
    patterns.iter().any(|pattern| {
        glob_match(pattern, tool_name)
            || family
                .as_deref()
                .is_some_and(|name| glob_match(pattern, name))
    })
}

pub fn is_outward(rules: &OutwardRules, tool_name: &str, tool_input: &Value) -> bool {
    if matches_any(&rules.tools, tool_name) {
        return true;
    }
    if tool_name != "Bash" {
        return false;
    }
    let command = tool_input
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let normalized = command.split_whitespace().collect::<Vec<_>>().join(" ");
    rules
        .commands
        .iter()
        .any(|rule| contains_phrase(&normalized, rule))
}

fn contains_phrase(haystack: &str, phrase: &str) -> bool {
    let phrase = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
    if phrase.is_empty() {
        return false;
    }
    haystack.match_indices(&phrase).any(|(start, _)| {
        let before_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(is_command_boundary);
        let after_ok = haystack[start + phrase.len()..]
            .chars()
            .next()
            .is_none_or(is_command_boundary);
        before_ok && after_ok
    })
}

fn is_command_boundary(c: char) -> bool {
    c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '`' | '$' | '"' | '\'')
}

pub fn glob_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let first = parts[0];
    let last = parts[parts.len() - 1];
    if !text.starts_with(first) || text.len() < first.len() + last.len() || !text.ends_with(last) {
        return false;
    }
    let mut rest = &text[first.len()..text.len() - last.len()];
    for middle in &parts[1..parts.len() - 1] {
        match rest.find(middle) {
            Some(at) => rest = &rest[at + middle.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules() -> OutwardRules {
        OutwardRules::default()
    }

    #[test]
    fn glob_handles_prefix_suffix_and_middle() {
        assert!(glob_match("mcp__a__create*", "mcp__a__createPage"));
        assert!(glob_match("*mail*send*", "mcp__gmail__send_message"));
        assert!(glob_match("exact", "exact"));
        assert!(!glob_match("exact", "exactly"));
        assert!(!glob_match("a*b*c", "acb"));
        assert!(!glob_match("ab*ba", "aba"));
    }

    #[test]
    fn slack_send_is_outward_but_slack_read_is_not() {
        assert!(is_outward(
            &rules(),
            "mcp__claude_ai_Slack__slack_send_message",
            &json!({})
        ));
        assert!(!is_outward(
            &rules(),
            "mcp__claude_ai_Slack__slack_read_channel",
            &json!({})
        ));
    }

    #[test]
    fn bash_commands_match_on_phrase_boundaries() {
        let outward = |cmd: &str| is_outward(&rules(), "Bash", &json!({ "command": cmd }));
        assert!(outward("gh pr merge 12 --squash"));
        assert!(outward("cd x && git   push origin HEAD"));
        assert!(outward(
            "gh api -X POST repos/a/b/issues/1/comments -f body=hi"
        ));
        assert!(!outward("gh pr view 12"));
        assert!(!outward("gh api repos/a/b/pulls/1"));
        assert!(!outward("git pushd-like-tool"));
        assert!(!outward("echo nothing"));
    }

    #[test]
    fn non_bash_tool_input_command_is_ignored() {
        assert!(!is_outward(
            &rules(),
            "Read",
            &json!({ "command": "git push" })
        ));
    }

    #[test]
    fn autonomy_toggle_controls_the_decision() {
        let input = json!({ "command": "git push" });
        assert_eq!(
            decide(&rules(), Autonomy::Ask, "Bash", &input),
            GateDecision::AskUser
        );
        assert_eq!(
            decide(&rules(), Autonomy::Autonomous, "Bash", &input),
            GateDecision::Allow
        );
        assert_eq!(
            decide(&rules(), Autonomy::Ask, "Read", &json!({})),
            GateDecision::Allow
        );
    }

    #[test]
    fn autopilot_only_stops_for_slack_messages() {
        let send = "mcp__claude_ai_Slack__slack_send_message";
        let schedule = "mcp__claude_ai_Slack__slack_schedule_message";
        let draft = "mcp__claude_ai_Slack__slack_send_message_draft";
        let jira = "mcp__claude_ai_Atlassian__createJiraIssue";
        let push = json!({ "command": "git push" });
        assert_eq!(
            decide(&rules(), Autonomy::Autopilot, send, &json!({})),
            GateDecision::AskUser
        );
        assert_eq!(
            decide(&rules(), Autonomy::Autopilot, schedule, &json!({})),
            GateDecision::AskUser
        );
        assert_eq!(
            decide(&rules(), Autonomy::Autopilot, draft, &json!({})),
            GateDecision::Allow
        );
        assert_eq!(
            decide(&rules(), Autonomy::Autopilot, jira, &json!({})),
            GateDecision::Allow
        );
        assert_eq!(
            decide(&rules(), Autonomy::Autopilot, "Bash", &push),
            GateDecision::Allow
        );
        assert_eq!(
            decide(&rules(), Autonomy::Autonomous, send, &json!({})),
            GateDecision::Allow
        );
    }

    #[test]
    fn the_toggle_cycles_through_all_three_modes() {
        assert_eq!(Autonomy::Ask.next(), Autonomy::Autopilot);
        assert_eq!(Autonomy::Autopilot.next(), Autonomy::Autonomous);
        assert_eq!(Autonomy::Autonomous.next(), Autonomy::Ask);
        assert_eq!(Autonomy::parse("autopilot"), Some(Autonomy::Autopilot));
    }

    #[test]
    fn every_atlassian_connector_is_held_by_the_same_rules() {
        let rules = crate::config::Config::default().outward;
        for server in [
            "Atlassian",
            "Atlassian_Rovo",
            "Atlassian_MCP",
            "Atlassian_Rovo_2",
        ] {
            let tool = format!("mcp__claude_ai_{server}__createJiraIssue");
            assert_eq!(
                decide(&rules, Autonomy::Ask, &tool, &json!({})),
                GateDecision::AskUser,
                "{tool}"
            );
        }
        assert_eq!(
            decide(
                &rules,
                Autonomy::Ask,
                "mcp__claude_ai_Atlassian_Rovo__getJiraIssue",
                &json!({})
            ),
            GateDecision::Allow
        );
    }
}
