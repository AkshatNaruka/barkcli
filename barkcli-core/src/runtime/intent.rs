/// Lightweight prompt-intent classifier (Copilot-Fusion-style routing).
///
/// Decides whether a prompt should be answered as a read-only chat/question
/// or treated as actionable build work. This keeps simple prompts fast and
/// avoids expensive worktree/gate runs for "hi" / "tell me about ..." style
/// requests. Heuristic and conservative: when uncertain, actionable wins for
/// explicit Build requests, but callers can choose policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptIntent {
    /// Greeting/smalltalk/question/explanation request. Answer in chat.
    Question,
    /// Actionable engineering work (fix/add/implement/refactor/...).
    Build,
    /// Ambiguous.
    Unknown,
}

pub fn classify_prompt(text: &str) -> PromptIntent {
    let t = text.trim();
    if t.is_empty() {
        return PromptIntent::Unknown;
    }
    let lower = t.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '/')
        .filter(|w| !w.is_empty())
        .collect();

    let is_greeting = matches!(
        lower.as_str(),
        "hi" | "hello" | "hey" | "yo" | "sup" | "hola" | "thanks" | "thank you" | "ok" | "okay"
    ) || (words.len() <= 4
        && words
            .iter()
            .all(|w| matches!(*w, "hi" | "hello" | "hey" | "yo" | "there" | "good" | "morning" | "afternoon" | "evening" | "thanks" | "thank" | "you")));

    if is_greeting {
        return PromptIntent::Question;
    }

    let question_starts = [
        "what", "how", "why", "where", "who", "when", "which", "can you", "could you",
        "would you", "do you", "does", "is ", "are ", "am ", "tell me", "explain",
        "describe", "show me", "help me understand", "walk me through", "summarize",
        "summary", "give me an overview", "overview", "what's", "whats", "did we",
    ];
    let action_markers = [
        "fix", "add", "implement", "create", "build", "make", "refactor", "update",
        "change", "remove", "delete", "rename", "move", "migrate", "upgrade", "install",
        "configure", "setup", "set up", "wire", "integrate", "enable", "disable",
        "optimize", "improve", "rewrite", "ship", "deploy", "commit", "push", "merge",
        "write tests", "add test", "test", "debug", "solve", "patch", "support",
        "generate", "scaffold", "convert", "replace", "cleanup", "clean up",
    ];
    let has_question_mark = t.contains('?');
    let starts_like_question = question_starts.iter().any(|p| lower.starts_with(p));
    let has_question_phrase = ["tell me about", "what is", "what are", "how does", "how do", "can you explain", "explain ", "overview of", "status of"]
        .iter()
        .any(|p| lower.contains(p));
    let action_hits = action_markers.iter().filter(|p| lower.contains(**p)).count();
    let has_code_ref = lower.contains(".rs")
        || lower.contains(".ts")
        || lower.contains(".tsx")
        || lower.contains(".js")
        || lower.contains(".py")
        || lower.contains(".go")
        || lower.contains("src/")
        || lower.contains("api/")
        || lower.contains("error")
        || lower.contains("bug")
        || lower.contains("stack trace")
        || lower.contains("panic");

    // Explicit action request wins.
    let imperative_action = (lower.starts_with("please ") || lower.starts_with("pls "))
        && action_hits > 0;
    let direct_action = action_hits > 0
        && (lower.starts_with("fix ")
            || lower.starts_with("add ")
            || lower.starts_with("implement ")
            || lower.starts_with("create ")
            || lower.starts_with("build ")
            || lower.starts_with("make ")
            || lower.starts_with("refactor ")
            || lower.starts_with("update ")
            || lower.starts_with("remove ")
            || lower.starts_with("delete ")
            || lower.starts_with("rename ")
            || lower.starts_with("move ")
            || lower.starts_with("change ")
            || lower.starts_with("wire ")
            || lower.starts_with("integrate ")
            || lower.starts_with("set up ")
            || lower.starts_with("setup ")
            || lower.starts_with("optimize ")
            || lower.starts_with("improve "));

    let polite_action = (lower.starts_with("can you ") || lower.starts_with("could you ") || lower.starts_with("please ") || lower.starts_with("pls "))
        && action_hits > 0;
    if direct_action || imperative_action || polite_action {
        return PromptIntent::Build;
    }

    if (starts_like_question || has_question_phrase || has_question_mark) && action_hits == 0 {
        return PromptIntent::Question;
    }

    // "how do i fix..." is a question; "fix ..." is action. Mixed: use signals.
    if has_question_mark && action_hits <= 1 && !has_code_ref {
        return PromptIntent::Question;
    }

    if action_hits >= 2 {
        return PromptIntent::Build;
    }
    if action_hits == 1 && has_code_ref {
        return PromptIntent::Build;
    }

    // Short non-action prompts are usually conversational.
    if words.len() <= 12 && action_hits == 0 {
        return PromptIntent::Question;
    }

    PromptIntent::Unknown
}

pub fn is_simple_question(text: &str) -> bool {
    matches!(classify_prompt(text), PromptIntent::Question)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_greetings_and_questions() {
        assert_eq!(classify_prompt("hi"), PromptIntent::Question);
        assert_eq!(classify_prompt("Hi, tell me about this project"), PromptIntent::Question);
        assert_eq!(classify_prompt("what does this repo do?"), PromptIntent::Question);
        assert_eq!(classify_prompt("how does the thread system work"), PromptIntent::Question);
        assert_eq!(classify_prompt("explain the codebase"), PromptIntent::Question);
    }

    #[test]
    fn classifies_actionable_build_prompts() {
        assert_eq!(classify_prompt("fix the login bug"), PromptIntent::Build);
        assert_eq!(classify_prompt("add a dark mode toggle"), PromptIntent::Build);
        assert_eq!(classify_prompt("refactor ThreadPane.tsx to be faster"), PromptIntent::Build);
        assert_eq!(classify_prompt("please update the README"), PromptIntent::Build);
    }

    #[test]
    fn keeps_mixed_questions_safe() {
        assert_eq!(classify_prompt("how do I fix auth?"), PromptIntent::Question);
    }
}
