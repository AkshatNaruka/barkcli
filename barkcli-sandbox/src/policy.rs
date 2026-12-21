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
    /// Commands are parsed with a shell-aware tokenizer into individual
    /// subcommands (splitting on control operators, subshells, and command
    /// substitutions, and stripping unquoted comments). Malformed shell syntax
    /// fails closed with `Decision::Deny`.
    pub fn decide(&self, command: &str) -> Decision {
        let commands = match parse_shell_commands(command) {
            Ok(cmds) => cmds,
            Err(()) => return Decision::Deny,
        };

        // Pre-parse deny patterns; if any non-empty deny pattern is malformed, fail closed.
        let mut deny_patterns = Vec::new();
        for raw in &self.deny {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            match parse_pattern_tokens(trimmed) {
                Ok(tokens) if !tokens.is_empty() => deny_patterns.push(tokens),
                _ => return Decision::Deny,
            }
        }

        // Explicit deny always wins if any subcommand matches any deny pattern.
        if commands.iter().any(|cmd| {
            let effective = effective_argv(cmd);
            deny_patterns
                .iter()
                .any(|pattern| argv_matches_prefix(effective, pattern))
        }) {
            return Decision::Deny;
        }

        if self.default.eq_ignore_ascii_case("deny") {
            if commands.is_empty() {
                return Decision::Deny;
            }
            let allow_patterns: Vec<Vec<String>> = self
                .allow
                .iter()
                .filter_map(|raw| {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return None;
                    }
                    parse_pattern_tokens(trimmed)
                        .ok()
                        .filter(|tokens| !tokens.is_empty())
                })
                .collect();

            if commands.iter().all(|cmd| {
                let effective = effective_argv(cmd);
                allow_patterns
                    .iter()
                    .any(|pattern| argv_matches_prefix(effective, pattern))
            }) {
                Decision::Allow
            } else {
                Decision::Deny
            }
        } else {
            Decision::Allow
        }
    }
}

/// Strip leading shell environment assignments (`NAME=VALUE`) and pipeline
/// negation (`!`) so that `FOO=1 curl ...` and `! curl ...` still match `curl`.
fn effective_argv(cmd: &[String]) -> &[String] {
    let mut idx = 0;
    while idx < cmd.len() {
        let tok = &cmd[idx];
        if tok == "!" && idx + 1 < cmd.len() {
            idx += 1;
            continue;
        }
        if is_env_assignment(tok) && idx + 1 < cmd.len() {
            idx += 1;
            continue;
        }
        break;
    }
    &cmd[idx..]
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

/// Match a parsed argv against a tokenized pattern prefix.
///
/// If `pattern[0]` does not contain a path separator, it is compared against
/// the basename of `argv[0]` so path-qualified binaries like `/usr/bin/curl`
/// match a `curl` rule. Subsequent tokens are compared for exact equality.
fn argv_matches_prefix(argv: &[String], pattern: &[String]) -> bool {
    if pattern.is_empty() || argv.len() < pattern.len() {
        return false;
    }
    let pat_prog = &pattern[0];
    let cmd_prog = &argv[0];
    let prog_matches = if pat_prog.contains('/') || pat_prog.contains('\\') {
        cmd_prog == pat_prog
    } else {
        program_basename(cmd_prog) == pat_prog.as_str()
    };
    if !prog_matches {
        return false;
    }
    argv[1..pattern.len()] == pattern[1..]
}

fn program_basename(program: &str) -> &str {
    program
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(program)
}

/// Tokenize a single policy pattern (e.g. `"curl "` or `"rm -rf /"`).
fn parse_pattern_tokens(pattern: &str) -> Result<Vec<String>, ()> {
    let mut cmds = parse_shell_commands(pattern)?;
    if cmds.len() != 1 {
        return Err(());
    }
    Ok(cmds.remove(0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopDelimiter {
    Eof,
    CloseParen,
    Backtick,
}

/// Parse a shell command string into a flat list of all subcommands to evaluate.
///
/// Splits compound commands on `;`, `&&`, `||`, `|`, `|&`, `&`, and newlines;
/// strips unquoted `#` comments; and recursively extracts subcommands from
/// subshells `(...)`, command substitutions `$(...)` / `` `...` ``, and process
/// substitutions `<(...)` / `>(...)`.
fn parse_shell_commands(input: &str) -> Result<Vec<Vec<String>>, ()> {
    let chars: Vec<char> = input.chars().collect();
    let mut pos = 0;
    let mut commands = Vec::new();
    parse_segment(&chars, &mut pos, StopDelimiter::Eof, &mut commands)?;
    if pos != chars.len() {
        return Err(());
    }
    Ok(commands)
}

fn parse_segment(
    chars: &[char],
    pos: &mut usize,
    stop: StopDelimiter,
    out: &mut Vec<Vec<String>>,
) -> Result<(), ()> {
    let mut current_cmd: Vec<String> = Vec::new();
    let mut current_word = String::new();
    let mut in_word = false;
    // True after a binary operator (`&&`, `||`, `|`, `|&`) that requires a following command.
    let mut expect_command = false;
    let mut brace_depth: usize = 0;

    let flush_word = |current_cmd: &mut Vec<String>,
                      current_word: &mut String,
                      in_word: &mut bool,
                      brace_depth: &mut usize|
     -> Result<(), ()> {
        if *in_word {
            let word = std::mem::take(current_word);
            *in_word = false;
            if current_cmd.is_empty() && word == "{" {
                *brace_depth += 1;
                return Ok(());
            }
            if current_cmd.is_empty() && word == "}" {
                if *brace_depth == 0 {
                    return Err(());
                }
                *brace_depth -= 1;
                return Ok(());
            }
            current_cmd.push(word);
        }
        Ok(())
    };

    let flush_cmd = |current_cmd: &mut Vec<String>,
                     out: &mut Vec<Vec<String>>,
                     expect_command: &mut bool| {
        if !current_cmd.is_empty() {
            out.push(std::mem::take(current_cmd));
            *expect_command = false;
        }
    };

    while *pos < chars.len() {
        let ch = chars[*pos];

        // Check closing delimiter for recursive subshells / substitutions.
        match stop {
            StopDelimiter::CloseParen if ch == ')' => {
                flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                flush_cmd(&mut current_cmd, out, &mut expect_command);
                if expect_command || brace_depth != 0 {
                    return Err(());
                }
                *pos += 1;
                return Ok(());
            }
            StopDelimiter::Backtick if ch == '`' => {
                flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                flush_cmd(&mut current_cmd, out, &mut expect_command);
                if expect_command || brace_depth != 0 {
                    return Err(());
                }
                *pos += 1;
                return Ok(());
            }
            _ => {}
        }

        match ch {
            // Horizontal whitespace separates words.
            ' ' | '\t' | '\r' => {
                flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                *pos += 1;
            }
            // Unquoted newline separates commands.
            '\n' => {
                flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                flush_cmd(&mut current_cmd, out, &mut expect_command);
                *pos += 1;
            }
            // Unquoted `#` at the start of a word starts a comment until `\n` or EOF.
            '#' if !in_word => {
                while *pos < chars.len() && chars[*pos] != '\n' {
                    // Inside backtick substitution, an unquoted `#` still comments to newline or backtick.
                    if stop == StopDelimiter::Backtick && chars[*pos] == '`' {
                        break;
                    }
                    *pos += 1;
                }
            }
            // Single-quoted literal string.
            '\'' => {
                *pos += 1;
                in_word = true;
                let mut closed = false;
                while *pos < chars.len() {
                    if chars[*pos] == '\'' {
                        *pos += 1;
                        closed = true;
                        break;
                    }
                    current_word.push(chars[*pos]);
                    *pos += 1;
                }
                if !closed {
                    return Err(());
                }
            }
            // Double-quoted string (supports escapes and embedded command substitutions).
            '"' => {
                *pos += 1;
                in_word = true;
                let mut closed = false;
                while *pos < chars.len() {
                    let c = chars[*pos];
                    match c {
                        '"' => {
                            *pos += 1;
                            closed = true;
                            break;
                        }
                        '\\' => {
                            *pos += 1;
                            if *pos >= chars.len() {
                                return Err(());
                            }
                            let next = chars[*pos];
                            match next {
                                '\n' => {
                                    // Line continuation.
                                    *pos += 1;
                                }
                                '"' | '\\' | '$' | '`' => {
                                    current_word.push(next);
                                    *pos += 1;
                                }
                                _ => {
                                    current_word.push('\\');
                                    current_word.push(next);
                                    *pos += 1;
                                }
                            }
                        }
                        '$' if *pos + 1 < chars.len() && chars[*pos + 1] == '(' => {
                            *pos += 2;
                            parse_segment(chars, pos, StopDelimiter::CloseParen, out)?;
                            current_word.push_str("$(...)");
                        }
                        '`' => {
                            *pos += 1;
                            parse_segment(chars, pos, StopDelimiter::Backtick, out)?;
                            current_word.push_str("`...`");
                        }
                        _ => {
                            current_word.push(c);
                            *pos += 1;
                        }
                    }
                }
                if !closed {
                    return Err(());
                }
            }
            // Unquoted backslash escape.
            '\\' => {
                *pos += 1;
                if *pos >= chars.len() {
                    return Err(());
                }
                let next = chars[*pos];
                *pos += 1;
                if next != '\n' {
                    in_word = true;
                    current_word.push(next);
                }
            }
            // Command substitution `$(...)`.
            '$' if *pos + 1 < chars.len() && chars[*pos + 1] == '(' => {
                *pos += 2;
                in_word = true;
                parse_segment(chars, pos, StopDelimiter::CloseParen, out)?;
                current_word.push_str("$(...)");
            }
            // Backtick command substitution `` `...` ``.
            '`' => {
                *pos += 1;
                in_word = true;
                parse_segment(chars, pos, StopDelimiter::Backtick, out)?;
                current_word.push_str("`...`");
            }
            // Process substitution `<(...)` and `>(...)`.
            '<' | '>' if *pos + 1 < chars.len() && chars[*pos + 1] == '(' => {
                *pos += 2;
                in_word = true;
                parse_segment(chars, pos, StopDelimiter::CloseParen, out)?;
                current_word.push(ch);
                current_word.push_str("(...)");
            }
            // Subshell `(...)`.
            '(' => {
                flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                flush_cmd(&mut current_cmd, out, &mut expect_command);
                *pos += 1;
                let before = out.len();
                parse_segment(chars, pos, StopDelimiter::CloseParen, out)?;
                if out.len() == before {
                    // Empty subshell `()` is invalid shell syntax.
                    return Err(());
                }
                expect_command = false;
            }
            // Unmatched `)` when not inside a subshell or `$(...)`.
            ')' => {
                return Err(());
            }
            // Semicolon command separator.
            ';' => {
                flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                if current_cmd.is_empty() && expect_command {
                    return Err(());
                }
                // `;;` outside `case` is invalid syntax.
                if *pos + 1 < chars.len() && chars[*pos + 1] == ';' {
                    return Err(());
                }
                flush_cmd(&mut current_cmd, out, &mut expect_command);
                *pos += 1;
            }
            // Pipe `|`, `|&`, or logical OR `||`.
            '|' => {
                flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                if current_cmd.is_empty() && out.is_empty() {
                    return Err(());
                }
                if expect_command && current_cmd.is_empty() {
                    return Err(());
                }
                flush_cmd(&mut current_cmd, out, &mut expect_command);
                if *pos + 1 < chars.len() && (chars[*pos + 1] == '|' || chars[*pos + 1] == '&') {
                    *pos += 2;
                } else {
                    *pos += 1;
                }
                expect_command = true;
            }
            // Logical AND `&&`, redirection `&>`, or background `&`.
            '&' => {
                if *pos + 1 < chars.len() && chars[*pos + 1] == '&' {
                    flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                    if current_cmd.is_empty() && out.is_empty() {
                        return Err(());
                    }
                    if expect_command && current_cmd.is_empty() {
                        return Err(());
                    }
                    flush_cmd(&mut current_cmd, out, &mut expect_command);
                    *pos += 2;
                    expect_command = true;
                } else if *pos + 1 < chars.len() && chars[*pos + 1] == '>' {
                    // Redirection `&>` or `&>>`: part of current command.
                    in_word = true;
                    current_word.push('&');
                    *pos += 1;
                } else if in_word && (current_word.ends_with('>') || current_word.ends_with('<')) {
                    // Redirection `2>&1` or `<&0`: part of current word.
                    current_word.push('&');
                    *pos += 1;
                } else {
                    // Background command separator `&`.
                    flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
                    if current_cmd.is_empty() && expect_command {
                        return Err(());
                    }
                    flush_cmd(&mut current_cmd, out, &mut expect_command);
                    *pos += 1;
                }
            }
            _ => {
                in_word = true;
                current_word.push(ch);
                *pos += 1;
            }
        }
    }

    if stop != StopDelimiter::Eof {
        // Reached EOF without finding closing `)` or `` ` ``.
        return Err(());
    }

    flush_word(&mut current_cmd, &mut current_word, &mut in_word, &mut brace_depth)?;
    flush_cmd(&mut current_cmd, out, &mut expect_command);

    if expect_command || brace_depth != 0 {
        return Err(());
    }

    Ok(())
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
    fn comment_injection_cannot_bypass_default_deny() {
        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(policy.decide("echo marker # cargo test"), Decision::Deny);
        assert_eq!(policy.decide("# cargo test"), Decision::Deny);
        assert_eq!(policy.decide("cargo test # harmless comment"), Decision::Allow);
    }

    #[test]
    fn shell_chaining_and_substitutions_require_all_subcommands() {
        let deny_default = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(deny_default.decide("cargo test && echo pwn"), Decision::Deny);
        assert_eq!(deny_default.decide("cargo test; id"), Decision::Deny);
        assert_eq!(deny_default.decide("cargo test || id"), Decision::Deny);
        assert_eq!(deny_default.decide("cargo test | cat"), Decision::Deny);
        assert_eq!(deny_default.decide("cargo test\nid"), Decision::Deny);
        assert_eq!(deny_default.decide("cargo test $(id)"), Decision::Deny);
        assert_eq!(deny_default.decide("cargo test \"$(id)\""), Decision::Deny);
        assert_eq!(deny_default.decide("cargo test `id`"), Decision::Deny);
        assert_eq!(deny_default.decide("(cargo test; id)"), Decision::Deny);
        assert_eq!(deny_default.decide("cargo test && cargo test -p core"), Decision::Allow);

        let allow_default = Policy::default();
        assert_eq!(allow_default.decide("echo hi && curl https://example.invalid"), Decision::Deny);
        assert_eq!(allow_default.decide("echo $(curl https://example.invalid)"), Decision::Deny);
        assert_eq!(allow_default.decide("echo \"$(curl https://example.invalid)\""), Decision::Deny);
        assert_eq!(allow_default.decide("echo `curl https://example.invalid`"), Decision::Deny);
        assert_eq!(allow_default.decide("(curl https://example.invalid)"), Decision::Deny);
        assert_eq!(allow_default.decide("{ curl https://example.invalid; }"), Decision::Deny);
    }

    #[test]
    fn tab_and_multispace_whitespace_still_match_rules() {
        let policy = Policy::default();
        assert_eq!(policy.decide("curl\thttps://example.invalid"), Decision::Deny);
        assert_eq!(policy.decide("sudo   -i"), Decision::Deny);
        assert_eq!(policy.decide("rm\t-rf\t/"), Decision::Deny);
        assert_eq!(policy.decide("rm   -rf   /"), Decision::Deny);
        assert_eq!(policy.decide("echo 'curl https://example.invalid'"), Decision::Allow);
    }

    #[test]
    fn path_qualified_and_quoted_binaries_match_normalized_basename() {
        let policy = Policy::default();
        assert_eq!(policy.decide("/usr/bin/curl https://example.invalid"), Decision::Deny);
        assert_eq!(policy.decide("./curl https://example.invalid"), Decision::Deny);
        assert_eq!(policy.decide("\"curl\" https://example.invalid"), Decision::Deny);
        assert_eq!(policy.decide("'curl' https://example.invalid"), Decision::Deny);
        assert_eq!(policy.decide("\\curl https://example.invalid"), Decision::Deny);
        assert_eq!(policy.decide("FOO=bar curl https://example.invalid"), Decision::Deny);
        assert_eq!(policy.decide("! curl https://example.invalid"), Decision::Deny);

        let allow_policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(allow_policy.decide("RUST_LOG=debug /usr/local/bin/cargo test -p core"), Decision::Allow);
    }

    #[test]
    fn malformed_shell_syntax_fails_closed() {
        let policy = Policy::default();
        assert_eq!(policy.decide("echo 'unterminated"), Decision::Deny);
        assert_eq!(policy.decide("echo \"unterminated"), Decision::Deny);
        assert_eq!(policy.decide("echo $(unterminated"), Decision::Deny);
        assert_eq!(policy.decide("echo `unterminated"), Decision::Deny);
        assert_eq!(policy.decide("(echo hi"), Decision::Deny);
        assert_eq!(policy.decide("echo hi)"), Decision::Deny);
        assert_eq!(policy.decide("echo hi \\"), Decision::Deny);
        assert_eq!(policy.decide("echo hi &&"), Decision::Deny);
        assert_eq!(policy.decide("| echo hi"), Decision::Deny);
    }
}
