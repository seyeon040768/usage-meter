//! Labels each turn with an activity. Deterministic keyword and tool rules, no model calls.
//! Heuristic: a prompt that matches no keyword, or a tool mix the rules do not cover, falls
//! back to a generic label rather than guessing.

use serde::{Deserialize, Serialize};

use crate::record::ToolUse;

/// What the user prompt asked for, from its keywords.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Intent {
    Debugging,
    Testing,
    Git,
    Build,
    Refactor,
    Feature,
    Planning,
    Explore,
    #[default]
    Other,
}

/// What a turn was spent on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Activity {
    Debugging,
    Refactor,
    Feature,
    Coding,
    Testing,
    Git,
    BuildDeploy,
    Planning,
    Delegation,
    Explore,
    Conversation,
    General,
}

const EDIT_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit", "apply_patch"];
const SHELL_TOOLS: &[&str] = &["Bash", "exec", "shell"];
const DELEGATION_TOOLS: &[&str] = &["Task", "Agent"];

/// Keywords per intent. `words` match whole ASCII tokens; `phrases` match as substrings, which
/// suits Korean where word boundaries are not spaces.
struct Keywords {
    intent: Intent,
    words: &'static [&'static str],
    phrases: &'static [&'static str],
}

/// Checked in order: the first intent with a match wins.
const KEYWORDS: &[Keywords] = &[
    Keywords {
        intent: Intent::Debugging,
        words: &[
            "fix", "fixes", "bug", "bugs", "error", "errors", "crash", "broken", "debug",
        ],
        phrases: &[
            "오류", "버그", "에러", "실패", "고쳐", "안돼", "안 돼", "깨져",
        ],
    },
    Keywords {
        intent: Intent::Testing,
        words: &["test", "tests", "pytest", "spec", "coverage"],
        phrases: &["테스트"],
    },
    Keywords {
        intent: Intent::Git,
        words: &["commit", "push", "merge", "rebase", "branch", "pr"],
        phrases: &["커밋", "푸시", "브랜치", "머지"],
    },
    Keywords {
        intent: Intent::Build,
        words: &["build", "deploy", "release", "installer", "compile"],
        phrases: &["빌드", "배포", "설치 파일", "인스톨러"],
    },
    Keywords {
        intent: Intent::Refactor,
        words: &["refactor", "rename", "cleanup", "simplify"],
        phrases: &["리팩"],
    },
    Keywords {
        intent: Intent::Planning,
        words: &["plan", "design", "architecture", "brainstorm"],
        phrases: &["계획", "설계", "기획"],
    },
    Keywords {
        intent: Intent::Feature,
        words: &["add", "implement", "create", "new", "feature", "support"],
        phrases: &["추가", "구현", "만들", "생성"],
    },
    Keywords {
        intent: Intent::Explore,
        words: &[
            "explain", "why", "how", "what", "where", "show", "find", "analyze",
        ],
        phrases: &["설명", "왜", "어떻게", "찾아", "분석", "무엇"],
    },
];

/// Classifies a user prompt. Only the keywords matter; the text is not kept.
pub fn classify_prompt(text: &str) -> Intent {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    KEYWORDS
        .iter()
        .find(|rule| {
            rule.words.iter().any(|w| words.contains(w))
                || rule.phrases.iter().any(|p| lower.contains(p))
        })
        .map_or(Intent::Other, |rule| rule.intent)
}

fn is_edit(tool: &ToolUse) -> bool {
    EDIT_TOOLS.contains(&tool.name.as_str())
}

fn shell_commands(tools: &[ToolUse]) -> impl Iterator<Item = String> + '_ {
    tools
        .iter()
        .filter(|t| SHELL_TOOLS.contains(&t.name.as_str()))
        .map(|t| t.detail.to_lowercase())
}

/// Picks the activity of one turn from its prompt intent and the tools it used.
pub fn classify_turn(intent: Intent, tools: &[ToolUse]) -> Activity {
    let edited = tools.iter().any(is_edit);
    let shell_has = |needle: &str| shell_commands(tools).any(|command| command.contains(needle));

    if intent == Intent::Debugging {
        return Activity::Debugging;
    }
    if intent == Intent::Git {
        return Activity::Git;
    }
    if edited {
        return match intent {
            Intent::Refactor => Activity::Refactor,
            Intent::Feature => Activity::Feature,
            Intent::Testing => Activity::Testing,
            _ => Activity::Coding,
        };
    }
    if intent == Intent::Testing || shell_has("test") {
        return Activity::Testing;
    }
    if shell_has("git ") {
        return Activity::Git;
    }
    if intent == Intent::Build || shell_has("build") || shell_has("deploy") {
        return Activity::BuildDeploy;
    }
    if intent == Intent::Planning {
        return Activity::Planning;
    }
    if tools
        .iter()
        .any(|t| DELEGATION_TOOLS.contains(&t.name.as_str()))
    {
        return Activity::Delegation;
    }
    if tools.is_empty() {
        return Activity::Conversation;
    }
    if intent == Intent::Explore || intent == Intent::Other {
        return Activity::Explore;
    }
    Activity::General
}

/// A turn is one-shot when it edited files and finished without a failed tool call or editing
/// the same file again. Returns `None` when the turn edited nothing, so it is left out of the rate.
pub fn is_one_shot(tools: &[ToolUse]) -> Option<bool> {
    let edits: Vec<&str> = tools
        .iter()
        .filter(|t| is_edit(t))
        .map(|t| t.detail.as_str())
        .collect();
    if edits.is_empty() {
        return None;
    }
    let failed = tools.iter().any(|t| t.failed);
    let mut seen = std::collections::HashSet::new();
    let re_edited = edits.iter().any(|path| !seen.insert(*path));
    Some(!failed && !re_edited)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, detail: &str, failed: bool) -> ToolUse {
        ToolUse {
            id: format!("{name}-{detail}"),
            name: name.to_owned(),
            detail: detail.to_owned(),
            failed,
        }
    }

    #[test]
    fn prompt_keywords_english_and_korean() {
        assert_eq!(classify_prompt("fix the login bug"), Intent::Debugging);
        assert_eq!(classify_prompt("이 오류 고쳐줘"), Intent::Debugging);
        assert_eq!(classify_prompt("run the tests"), Intent::Testing);
        assert_eq!(classify_prompt("커밋하고 푸시해줘"), Intent::Git);
        assert_eq!(classify_prompt("설치 파일 빌드해줘"), Intent::Build);
        assert_eq!(classify_prompt("add a settings tab"), Intent::Feature);
        assert_eq!(classify_prompt("이건 왜 이래?"), Intent::Explore);
        assert_eq!(classify_prompt("thanks"), Intent::Other);
    }

    #[test]
    fn whole_word_match_avoids_substrings() {
        // "address" contains "add" and "renew" contains "new", but neither is a keyword.
        assert_eq!(classify_prompt("update the address"), Intent::Other);
        assert_eq!(classify_prompt("renew the token"), Intent::Other);
    }

    #[test]
    fn debugging_intent_wins_over_edits() {
        let tools = [tool("Edit", "a.rs", false)];
        assert_eq!(
            classify_turn(Intent::Debugging, &tools),
            Activity::Debugging
        );
    }

    #[test]
    fn edits_pick_coding_family() {
        let edit = [tool("Edit", "a.rs", false)];
        assert_eq!(classify_turn(Intent::Feature, &edit), Activity::Feature);
        assert_eq!(classify_turn(Intent::Refactor, &edit), Activity::Refactor);
        assert_eq!(classify_turn(Intent::Other, &edit), Activity::Coding);
    }

    #[test]
    fn shell_commands_pick_testing_git_build() {
        let test = [tool("Bash", "cargo test -p usage-meter-analytics", false)];
        assert_eq!(classify_turn(Intent::Other, &test), Activity::Testing);
        let git = [tool("Bash", "git status", false)];
        assert_eq!(classify_turn(Intent::Other, &git), Activity::Git);
        let build = [tool("Bash", "cargo build --release", false)];
        assert_eq!(classify_turn(Intent::Other, &build), Activity::BuildDeploy);
    }

    #[test]
    fn read_only_and_no_tools() {
        let read = [tool("Read", "a.rs", false), tool("Grep", "x", false)];
        assert_eq!(classify_turn(Intent::Other, &read), Activity::Explore);
        assert_eq!(classify_turn(Intent::Other, &[]), Activity::Conversation);
        assert_eq!(classify_turn(Intent::Planning, &[]), Activity::Planning);
    }

    #[test]
    fn delegation_when_agent_tool_used() {
        let agent = [tool("Agent", "research", false)];
        assert_eq!(classify_turn(Intent::Other, &agent), Activity::Delegation);
    }

    #[test]
    fn one_shot_requires_edit_no_failure_no_reedit() {
        assert_eq!(is_one_shot(&[tool("Read", "a.rs", false)]), None);
        let clean = [tool("Edit", "a.rs", false), tool("Edit", "b.rs", false)];
        assert_eq!(is_one_shot(&clean), Some(true));
        let failed = [
            tool("Edit", "a.rs", false),
            tool("Bash", "cargo test", true),
        ];
        assert_eq!(is_one_shot(&failed), Some(false));
        let reedit = [tool("Edit", "a.rs", false), tool("Edit", "a.rs", false)];
        assert_eq!(is_one_shot(&reedit), Some(false));
    }
}
