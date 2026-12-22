//! Declarative TOML policy engine (blueprint P1.3 layer 1).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    Allow,
    Deny,
}

/// Policy loaded from `.board/sandbox/policy.toml`.
///
/// ```toml
/// default = "deny"
/// allow = ["cargo test", "npm test"]
/// deny = ["rm -rf", "curl "]
/// readonly_paths = ["tests/", "Cargo.toml"]
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default = "default_mode")]
    pub default: String,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
    #[serde(default)]
    pub readonly_paths: Vec<String>,
}

fn default_mode() -> String {
    "allow".to_string()
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            default: "allow".into(),
            allow: Vec::new(),
            deny: vec![
                "rm -rf /".into(),
                "sudo ".into(),
                "curl ".into(),
                "wget ".into(),
            ],
            readonly_paths: Vec::new(),
        }
    }
}

impl Policy {
    pub fn path(root: &Path) -> PathBuf {
        root.join(".board").join("sandbox").join("policy.toml")
    }

    pub fn load(root: &Path) -> Result<Self> {
        let path = Self::path(root);
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("parsing {}", path.display())),
            Err(_) => Ok(Self::default()),
        }
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let path = Self::path(root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, toml::to_string_pretty(self)?)?;
        Ok(())
    }

    /// Decide a command. Explicit deny always wins; then explicit allow;
    /// otherwise fall back to the configured default.
    ///
    /// Commands are parsed with a shell-aware tokenizer that splits compound
    /// commands (`;`, `&&`, `||`, `|`, newlines, subshells, and command
    /// substitutions) and strips unquoted `#` comments. Malformed shell syntax
    /// or unclosed quotes fail closed (`Decision::Deny`).
    pub fn decide(&self, command: &str) -> Decision {
        let subcommands = match parse_subcommands(command) {
            Ok(cmds) => cmds,
            Err(()) => return Decision::Deny,
        };

        let mut deny_patterns = Vec::with_capacity(self.deny.len());
        for raw in &self.deny {
            if raw.trim().is_empty() {
                continue;
            }
            match parse_pattern(raw) {
                Ok(pat) if !pat.is_empty() => deny_patterns.push(pat),
                Ok(_) => {}
                // Fail closed if a deny rule itself cannot be parsed.
                Err(()) => return Decision::Deny,
            }
        }

        if subcommands
            .iter()
            .any(|cmd| deny_patterns.iter().any(|pat| matches_pattern(cmd, pat)))
        {
            return Decision::Deny;
        }

        let allow_patterns: Vec<Vec<String>> = self
            .allow
            .iter()
            .filter(|raw| !raw.trim().is_empty())
            .filter_map(|raw| parse_pattern(raw).ok())
            .filter(|pat| !pat.is_empty())
            .collect();

        if !subcommands.is_empty()
            && subcommands
                .iter()
                .all(|cmd| allow_patterns.iter().any(|pat| matches_pattern(cmd, pat)))
        {
            return Decision::Allow;
        }

        if self.default.eq_ignore_ascii_case("deny") {
            Decision::Deny
        } else {
            Decision::Allow
        }
    }
}

fn normalize_program(token: &str) -> &str {
    token
        .rsplit('/')
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or(token)
}

fn matches_pattern(cmd: &[String], pattern: &[String]) -> bool {
    if pattern.is_empty() || cmd.len() < pattern.len() {
        return false;
    }
    let pat_prog = &pattern[0];
    let cmd_prog = &cmd[0];
    let prog_matches = if pat_prog.contains('/') {
        cmd_prog == pat_prog
    } else {
        normalize_program(cmd_prog) == pat_prog
    };
    if !prog_matches {
        return false;
    }
    cmd[1..pattern.len()] == pattern[1..]
}

fn parse_pattern(pattern: &str) -> Result<Vec<String>, ()> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut subcommands = parse_subcommands(trimmed)?;
    if subcommands.len() != 1 {
        return Err(());
    }
    Ok(subcommands.remove(0))
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _value)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn extract_balanced_parens(chars: &[char], start: usize) -> Result<(String, usize), ()> {
    let mut i = start;
    let mut depth: usize = 1;
    let mut in_single = false;
    let mut in_double = false;
    let mut out = String::new();

    while i < chars.len() {
        let c = chars[i];
        if in_single {
            if c == '\'' {
                in_single = false;
            }
            out.push(c);
            i += 1;
            continue;
        }
        if in_double {
            if c == '\\' {
                if i + 1 >= chars.len() {
                    return Err(());
                }
                out.push(c);
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_double = false;
            }
            out.push(c);
            i += 1;
            continue;
        }

        match c {
            '\\' => {
                if i + 1 >= chars.len() {
                    return Err(());
                }
                out.push(c);
                out.push(chars[i + 1]);
                i += 2;
            }
            '\'' => {
                in_single = true;
                out.push(c);
                i += 1;
            }
            '"' => {
                in_double = true;
                out.push(c);
                i += 1;
            }
            '(' => {
                depth += 1;
                out.push(c);
                i += 1;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((out, i + 1));
                }
                out.push(c);
                i += 1;
            }
            '#' => {
                // Only treat `#` as a comment if it starts a word.
                let prev = if i == start { None } else { Some(chars[i - 1]) };
                let starts_word = matches!(
                    prev,
                    None | Some(' ' | '\t' | '\r' | '\n' | ';' | '&' | '|' | '(')
                );
                if starts_word {
                    while i < chars.len() && chars[i] != '\n' {
                        out.push(chars[i]);
                        i += 1;
                    }
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }

    Err(())
}

fn extract_backticks(chars: &[char], start: usize, in_double_quotes: bool) -> Result<(String, usize), ()> {
    let mut i = start;
    let mut out = String::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            if i + 1 >= chars.len() {
                return Err(());
            }
            let next = chars[i + 1];
            if matches!(next, '$' | '`' | '\\') || (in_double_quotes && next == '"') {
                out.push(next);
            } else {
                out.push('\\');
                out.push(next);
            }
            i += 2;
            continue;
        }
        if c == '`' {
            return Ok((out, i + 1));
        }
        out.push(c);
        i += 1;
    }
    Err(())
}

fn parse_subcommands(input: &str) -> Result<Vec<Vec<String>>, ()> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    let mut subcommands: Vec<Vec<String>> = Vec::new();
    let mut current_cmd: Vec<String> = Vec::new();
    let mut pending_env: Vec<String> = Vec::new();
    let mut current_token = String::new();
    let mut in_token = false;
    let mut token_was_quoted = false;
    let mut expect_cmd = false;
    let mut expect_redir_target = false;
    let mut has_cmd_in_segment = false;
    let mut paren_depth: usize = 0;
    let mut brace_depth: usize = 0;

    let flush_token = |current_token: &mut String,
                       in_token: &mut bool,
                       token_was_quoted: &mut bool,
                       current_cmd: &mut Vec<String>,
                       pending_env: &mut Vec<String>,
                       expect_redir_target: &mut bool,
                       brace_depth: &mut usize|
     -> Result<(), ()> {
        if !*in_token {
            return Ok(());
        }
        let tok = std::mem::take(current_token);
        let quoted = *token_was_quoted;
        *in_token = false;
        *token_was_quoted = false;

        if *expect_redir_target {
            *expect_redir_target = false;
            return Ok(());
        }

        if current_cmd.is_empty() && !quoted {
            if tok == "!" {
                return Ok(());
            }
            if tok == "{" {
                *brace_depth += 1;
                return Ok(());
            }
            if tok == "}" {
                if *brace_depth == 0 {
                    return Err(());
                }
                *brace_depth -= 1;
                return Ok(());
            }
            if is_env_assignment(&tok) {
                pending_env.push(tok);
                return Ok(());
            }
        }

        current_cmd.push(tok);
        Ok(())
    };

    let flush_command = |current_token: &mut String,
                         in_token: &mut bool,
                         token_was_quoted: &mut bool,
                         current_cmd: &mut Vec<String>,
                         pending_env: &mut Vec<String>,
                         expect_redir_target: &mut bool,
                         brace_depth: &mut usize,
                         subcommands: &mut Vec<Vec<String>>,
                         expect_cmd: &mut bool,
                         has_cmd_in_segment: &mut bool|
     -> Result<(), ()> {
        flush_token(
            current_token,
            in_token,
            token_was_quoted,
            current_cmd,
            pending_env,
            expect_redir_target,
            brace_depth,
        )?;
        if *expect_redir_target {
            return Err(());
        }
        if current_cmd.is_empty() && !pending_env.is_empty() {
            *current_cmd = std::mem::take(pending_env);
        } else {
            pending_env.clear();
        }
        if !current_cmd.is_empty() {
            subcommands.push(std::mem::take(current_cmd));
            *expect_cmd = false;
            *has_cmd_in_segment = true;
        }
        Ok(())
    };

    while i < chars.len() {
        let c = chars[i];

        // Comments: unquoted `#` at the start of a word runs until newline or EOF.
        if c == '#' && !in_token {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }

        // Horizontal whitespace separates tokens.
        if matches!(c, ' ' | '\t' | '\r') {
            flush_token(
                &mut current_token,
                &mut in_token,
                &mut token_was_quoted,
                &mut current_cmd,
                &mut pending_env,
                &mut expect_redir_target,
                &mut brace_depth,
            )?;
            i += 1;
            continue;
        }

        // Newline separates commands (and is allowed as continuation after &&, ||, |).
        if c == '\n' {
            flush_command(
                &mut current_token,
                &mut in_token,
                &mut token_was_quoted,
                &mut current_cmd,
                &mut pending_env,
                &mut expect_redir_target,
                &mut brace_depth,
                &mut subcommands,
                &mut expect_cmd,
                &mut has_cmd_in_segment,
            )?;
            if !expect_cmd {
                has_cmd_in_segment = false;
            }
            i += 1;
            continue;
        }

        // Single-quoted literal string.
        if c == '\'' {
            in_token = true;
            token_was_quoted = true;
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\'' {
                    closed = true;
                    i += 1;
                    break;
                }
                current_token.push(chars[i]);
                i += 1;
            }
            if !closed {
                return Err(());
            }
            continue;
        }

        // Double-quoted string (supports escapes and embedded command substitutions).
        if c == '"' {
            in_token = true;
            token_was_quoted = true;
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                let dc = chars[i];
                if dc == '"' {
                    closed = true;
                    i += 1;
                    break;
                }
                if dc == '\\' {
                    if i + 1 >= chars.len() {
                        return Err(());
                    }
                    let next = chars[i + 1];
                    if next == '\n' {
                        i += 2;
                        continue;
                    }
                    if matches!(next, '"' | '\\' | '$' | '`') {
                        current_token.push(next);
                    } else {
                        current_token.push('\\');
                        current_token.push(next);
                    }
                    i += 2;
                    continue;
                }
                if dc == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
                    if i + 2 < chars.len() && chars[i + 2] == '(' {
                        let (_, next_i) = extract_balanced_parens(&chars, i + 2)?;
                        if next_i >= chars.len() || chars[next_i] != ')' {
                            return Err(());
                        }
                        current_token.push_str("$((...))");
                        i = next_i + 1;
                        continue;
                    }
                    let (inner, next_i) = extract_balanced_parens(&chars, i + 2)?;
                    subcommands.extend(parse_subcommands(&inner)?);
                    current_token.push_str("$(...)");
                    i = next_i;
                    continue;
                }
                if dc == '`' {
                    let (inner, next_i) = extract_backticks(&chars, i + 1, true)?;
                    subcommands.extend(parse_subcommands(&inner)?);
                    current_token.push_str("`...`");
                    i = next_i;
                    continue;
                }
                current_token.push(dc);
                i += 1;
            }
            if !closed {
                return Err(());
            }
            continue;
        }

        // Unquoted backslash escape / line continuation.
        if c == '\\' {
            if i + 1 >= chars.len() {
                return Err(());
            }
            let next = chars[i + 1];
            if next == '\n' {
                i += 2;
                continue;
            }
            in_token = true;
            token_was_quoted = true;
            current_token.push(next);
            i += 2;
            continue;
        }

        // Command substitution `$(...)` or arithmetic `$((...))`.
        if c == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
            in_token = true;
            if i + 2 < chars.len() && chars[i + 2] == '(' {
                let (_, next_i) = extract_balanced_parens(&chars, i + 2)?;
                if next_i >= chars.len() || chars[next_i] != ')' {
                    return Err(());
                }
                current_token.push_str("$((...))");
                i = next_i + 1;
                continue;
            }
            let (inner, next_i) = extract_balanced_parens(&chars, i + 2)?;
            subcommands.extend(parse_subcommands(&inner)?);
            current_token.push_str("$(...)");
            i = next_i;
            continue;
        }

        // Backtick command substitution.
        if c == '`' {
            in_token = true;
            let (inner, next_i) = extract_backticks(&chars, i + 1, false)?;
            subcommands.extend(parse_subcommands(&inner)?);
            current_token.push_str("`...`");
            i = next_i;
            continue;
        }

        // Process substitution `<(...)` / `>(...)`.
        if matches!(c, '<' | '>') && i + 1 < chars.len() && chars[i + 1] == '(' {
            let (inner, next_i) = extract_balanced_parens(&chars, i + 2)?;
            subcommands.extend(parse_subcommands(&inner)?);
            in_token = true;
            current_token.push(c);
            current_token.push_str("(...)");
            i = next_i;
            continue;
        }

        // Semicolon separator.
        if c == ';' {
            flush_command(
                &mut current_token,
                &mut in_token,
                &mut token_was_quoted,
                &mut current_cmd,
                &mut pending_env,
                &mut expect_redir_target,
                &mut brace_depth,
                &mut subcommands,
                &mut expect_cmd,
                &mut has_cmd_in_segment,
            )?;
            if expect_cmd {
                return Err(());
            }
            has_cmd_in_segment = false;
            i += 1;
            continue;
        }

        // Pipe (`|`, `|&`) and OR (`||`).
        if c == '|' {
            flush_command(
                &mut current_token,
                &mut in_token,
                &mut token_was_quoted,
                &mut current_cmd,
                &mut pending_env,
                &mut expect_redir_target,
                &mut brace_depth,
                &mut subcommands,
                &mut expect_cmd,
                &mut has_cmd_in_segment,
            )?;
            if !has_cmd_in_segment || expect_cmd {
                return Err(());
            }
            if i + 1 < chars.len() && matches!(chars[i + 1], '|' | '&') {
                i += 2;
            } else {
                i += 1;
            }
            has_cmd_in_segment = false;
            expect_cmd = true;
            continue;
        }

        // AND (`&&`), combined redirect (`&>`, `&>>`), or background (`&`).
        if c == '&' {
            if i + 1 < chars.len() && chars[i + 1] == '&' {
                flush_command(
                    &mut current_token,
                    &mut in_token,
                    &mut token_was_quoted,
                    &mut current_cmd,
                    &mut pending_env,
                    &mut expect_redir_target,
                    &mut brace_depth,
                    &mut subcommands,
                    &mut expect_cmd,
                    &mut has_cmd_in_segment,
                )?;
                if !has_cmd_in_segment || expect_cmd {
                    return Err(());
                }
                has_cmd_in_segment = false;
                expect_cmd = true;
                i += 2;
                continue;
            }
            if i + 1 < chars.len() && chars[i + 1] == '>' {
                flush_token(
                    &mut current_token,
                    &mut in_token,
                    &mut token_was_quoted,
                    &mut current_cmd,
                    &mut pending_env,
                    &mut expect_redir_target,
                    &mut brace_depth,
                )?;
                if expect_redir_target {
                    return Err(());
                }
                expect_redir_target = true;
                i += if i + 2 < chars.len() && chars[i + 2] == '>' {
                    3
                } else {
                    2
                };
                continue;
            }
            flush_command(
                &mut current_token,
                &mut in_token,
                &mut token_was_quoted,
                &mut current_cmd,
                &mut pending_env,
                &mut expect_redir_target,
                &mut brace_depth,
                &mut subcommands,
                &mut expect_cmd,
                &mut has_cmd_in_segment,
            )?;
            if expect_cmd {
                return Err(());
            }
            has_cmd_in_segment = false;
            i += 1;
            continue;
        }

        // Subshell grouping `(` and `)`.
        if c == '(' {
            flush_command(
                &mut current_token,
                &mut in_token,
                &mut token_was_quoted,
                &mut current_cmd,
                &mut pending_env,
                &mut expect_redir_target,
                &mut brace_depth,
                &mut subcommands,
                &mut expect_cmd,
                &mut has_cmd_in_segment,
            )?;
            paren_depth += 1;
            has_cmd_in_segment = false;
            i += 1;
            continue;
        }

        if c == ')' {
            flush_command(
                &mut current_token,
                &mut in_token,
                &mut token_was_quoted,
                &mut current_cmd,
                &mut pending_env,
                &mut expect_redir_target,
                &mut brace_depth,
                &mut subcommands,
                &mut expect_cmd,
                &mut has_cmd_in_segment,
            )?;
            if paren_depth == 0 || expect_cmd || !has_cmd_in_segment {
                return Err(());
            }
            paren_depth -= 1;
            has_cmd_in_segment = true;
            i += 1;
            continue;
        }

        // Redirections `<`, `>`, `>>`, `<<`, `<<<`, `<>`, `<&`, `>&`.
        if matches!(c, '<' | '>') {
            // If preceded directly by an unquoted file descriptor (all ASCII digits), drop the fd token.
            if in_token
                && !token_was_quoted
                && !current_token.is_empty()
                && current_token.chars().all(|ch| ch.is_ascii_digit())
            {
                current_token.clear();
                in_token = false;
            } else {
                flush_token(
                    &mut current_token,
                    &mut in_token,
                    &mut token_was_quoted,
                    &mut current_cmd,
                    &mut pending_env,
                    &mut expect_redir_target,
                    &mut brace_depth,
                )?;
            }
            if expect_redir_target {
                return Err(());
            }
            expect_redir_target = true;
            if c == '<' && i + 2 < chars.len() && chars[i + 1] == '<' && chars[i + 2] == '<' {
                i += 3;
            } else if i + 1 < chars.len()
                && ((c == '<' && matches!(chars[i + 1], '<' | '>' | '&'))
                    || (c == '>' && matches!(chars[i + 1], '>' | '&' | '|')))
            {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        // Regular word character.
        in_token = true;
        current_token.push(c);
        i += 1;
    }

    flush_command(
        &mut current_token,
        &mut in_token,
        &mut token_was_quoted,
        &mut current_cmd,
        &mut pending_env,
        &mut expect_redir_target,
        &mut brace_depth,
        &mut subcommands,
        &mut expect_cmd,
        &mut has_cmd_in_segment,
    )?;

    if expect_cmd || expect_redir_target || paren_depth != 0 || brace_depth != 0 {
        return Err(());
    }

    Ok(subcommands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_deny_wins_over_allow_and_default() {
        let policy = Policy {
            default: "allow".into(),
            allow: vec!["rm".into()],
            deny: vec!["rm -rf".into()],
            readonly_paths: vec![],
        };
        assert_eq!(policy.decide("rm -rf /tmp/x"), Decision::Deny);
        assert_eq!(policy.decide("cargo test"), Decision::Allow);
    }

    #[test]
    fn default_deny_blocks_unlisted_commands() {
        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(policy.decide("cargo test -p core"), Decision::Allow);
        assert_eq!(policy.decide("python script.py"), Decision::Deny);
    }

    #[test]
    fn policy_roundtrips_through_toml() {
        let root = std::env::temp_dir().join(format!("bark_policy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec!["rm -rf".into()],
            readonly_paths: vec!["tests/".into()],
        };
        policy.save(&root).unwrap();
        assert_eq!(Policy::load(&root).unwrap().default, "deny");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn blocks_comment_injection_under_default_deny() {
        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(
            policy.decide("echo marker # cargo test"),
            Decision::Deny
        );
        assert_eq!(policy.decide("# cargo test"), Decision::Deny);
        assert_eq!(policy.decide("cargo test -- \"# not a comment\""), Decision::Allow);
    }

    #[test]
    fn blocks_shell_chaining_and_subshells_and_command_substitution() {
        let deny_default = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(
            deny_default.decide("cargo test; echo pwned"),
            Decision::Deny
        );
        assert_eq!(
            deny_default.decide("cargo test && echo pwned"),
            Decision::Deny
        );
        assert_eq!(
            deny_default.decide("cargo test || echo pwned"),
            Decision::Deny
        );
        assert_eq!(
            deny_default.decide("cargo test | cat"),
            Decision::Deny
        );
        assert_eq!(
            deny_default.decide("cargo test\necho pwned"),
            Decision::Deny
        );
        assert_eq!(
            deny_default.decide("(cargo test; echo pwned)"),
            Decision::Deny
        );
        assert_eq!(
            deny_default.decide("cargo test $(echo pwned)"),
            Decision::Deny
        );
        assert_eq!(
            deny_default.decide("cargo test `echo pwned`"),
            Decision::Deny
        );
        assert_eq!(
            deny_default.decide("cargo test \"$(echo pwned)\""),
            Decision::Deny
        );
        // Multiple allowed subcommands succeed.
        assert_eq!(
            deny_default.decide("cargo test && cargo test -p core"),
            Decision::Allow
        );

        // Explicit deny inside compound command wins even under default allow.
        let allow_default = Policy::default();
        assert_eq!(
            allow_default.decide("echo ok; curl https://example.invalid"),
            Decision::Deny
        );
        assert_eq!(
            allow_default.decide("echo \"$(curl https://example.invalid)\""),
            Decision::Deny
        );
        assert_eq!(
            allow_default.decide("echo `sudo id`"),
            Decision::Deny
        );
        assert_eq!(
            allow_default.decide("(echo ok && wget https://example.invalid)"),
            Decision::Deny
        );
    }

    #[test]
    fn handles_tab_and_multispace_whitespace_and_trailing_space_patterns() {
        let policy = Policy::default();
        assert_eq!(
            policy.decide("curl\thttps://example.invalid"),
            Decision::Deny
        );
        assert_eq!(
            policy.decide("curl   https://example.invalid"),
            Decision::Deny
        );
        assert_eq!(policy.decide("sudo\twhoami"), Decision::Deny);
        assert_eq!(policy.decide("curl"), Decision::Deny);
        // Distinct binary name should not be falsely matched.
        assert_eq!(policy.decide("curl_helper --version"), Decision::Allow);

        let deny_policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(
            deny_policy.decide("cargo   \t  test\t-p   core"),
            Decision::Allow
        );
    }

    #[test]
    fn matches_path_qualified_binaries_and_leading_env_or_redirects() {
        let policy = Policy::default();
        assert_eq!(
            policy.decide("/usr/bin/curl https://example.invalid"),
            Decision::Deny
        );
        assert_eq!(
            policy.decide("./sudo id"),
            Decision::Deny
        );
        assert_eq!(
            policy.decide("FOO=bar /usr/bin/curl https://example.invalid"),
            Decision::Deny
        );
        assert_eq!(
            policy.decide(">/dev/null curl https://example.invalid"),
            Decision::Deny
        );

        let deny_policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(
            deny_policy.decide("/usr/local/bin/cargo test -p core"),
            Decision::Allow
        );
        assert_eq!(
            deny_policy.decide("RUST_LOG=debug cargo test 2>&1"),
            Decision::Allow
        );
    }

    #[test]
    fn fails_closed_on_malformed_shell_syntax_and_unclosed_quotes() {
        let policy = Policy::default();
        assert_eq!(policy.decide("echo 'unclosed"), Decision::Deny);
        assert_eq!(policy.decide("echo \"unclosed"), Decision::Deny);
        assert_eq!(policy.decide("echo $(unclosed"), Decision::Deny);
        assert_eq!(policy.decide("echo `unclosed"), Decision::Deny);
        assert_eq!(policy.decide("(echo unclosed"), Decision::Deny);
        assert_eq!(policy.decide("echo unmatched)"), Decision::Deny);
        assert_eq!(policy.decide("echo trailing \\"), Decision::Deny);
        assert_eq!(policy.decide("echo hi &&"), Decision::Deny);
        assert_eq!(policy.decide("&& echo hi"), Decision::Deny);
        assert_eq!(policy.decide("echo hi |"), Decision::Deny);
        assert_eq!(policy.decide("echo hi >"), Decision::Deny);
    }
}
