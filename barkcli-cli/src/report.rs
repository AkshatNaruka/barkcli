use anyhow::{bail, Result};

use barkcli_core::models::Board;
use barkcli_core::storage::board_file::read_board;

/// Board report for a time window (`barkcli report [since]`).
pub struct ReportSummary<'a> {
    /// Done cards last updated inside the window.
    pub completed: Vec<&'a barkcli_core::models::Card>,
    pub in_progress: Vec<&'a barkcli_core::models::Card>,
    pub blocked: Vec<&'a barkcli_core::models::Card>,
    pub todo: usize,
    pub done: usize,
    pub total: usize,
    /// Percent of all cards that are done.
    pub completion_rate: u32,
    /// Effort points of the cards completed in the window.
    pub delivered_effort: u32,
    pub total_effort: u32,
}

pub fn summarize(board: &Board, since: chrono::DateTime<chrono::Utc>) -> ReportSummary<'_> {
    let done_all = board.cards.iter().filter(|c| c.column == "done").count();
    let completed: Vec<_> = board.cards.iter().filter(|c| c.column == "done" && c.updated_at >= since).collect();
    let total = board.cards.len();
    ReportSummary {
        delivered_effort: completed.iter().filter_map(|c| c.effort).sum(),
        completed,
        in_progress: board.cards.iter().filter(|c| c.column == "doing" || c.column == "review").collect(),
        blocked: board
            .cards
            .iter()
            .filter(|c| c.blocked_by.is_some() || c.links.iter().any(|l| l.ty == barkcli_core::models::card::LinkType::BlockedBy))
            .collect(),
        todo: board.cards.iter().filter(|c| c.column == "todo").count(),
        done: done_all,
        total,
        completion_rate: if total > 0 { (done_all as f64 / total as f64 * 100.0).round() as u32 } else { 0 },
        total_effort: board.cards.iter().filter_map(|c| c.effort).sum(),
    }
}

pub fn render_text(name: &str, since: &str, s: &ReportSummary) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let _ = writeln!(o, "## Board Report — {name}");
    let _ = writeln!(o, "**{}** (since {since})\n", chrono::Utc::now().format("%b %d, %Y"));
    let _ = writeln!(o, "Completion rate: {}% ({} of {} cards done)", s.completion_rate, s.done, s.total);
    let _ = writeln!(o, "Delivered effort: {} pts (of {} pts on the board)\n", s.delivered_effort, s.total_effort);
    let _ = writeln!(o, "| Category     | Count |");
    let _ = writeln!(o, "|-------------|-------|");
    let _ = writeln!(o, "| ✅ Completed  | {} |", s.completed.len());
    let _ = writeln!(o, "| 🔄 In Progress | {} |", s.in_progress.len());
    let _ = writeln!(o, "| 🚫 Blocked    | {} |", s.blocked.len());
    let _ = writeln!(o, "| 📋 To Do      | {} |\n", s.todo);
    if !s.completed.is_empty() {
        let _ = writeln!(o, "### ✅ Completed ({})\n", s.completed.len());
        for c in &s.completed {
            let _ = writeln!(o, "- **{}** `[{}]`{}", c.title, c.priority, labels_suffix(c));
        }
        let _ = writeln!(o);
    }
    if !s.in_progress.is_empty() {
        let _ = writeln!(o, "### 🔄 In Progress ({})\n", s.in_progress.len());
        for c in &s.in_progress {
            let _ = writeln!(o, "- **{}** `[{}]` (`{}`){}", c.title, c.priority, c.column, labels_suffix(c));
        }
        let _ = writeln!(o);
    }
    if !s.blocked.is_empty() {
        let _ = writeln!(o, "### 🚫 Blocked ({})\n", s.blocked.len());
        for c in &s.blocked {
            let _ = writeln!(o, "- **{}** `[{}]` — blocked by `{}`", c.title, c.priority, c.blocked_by.as_deref().unwrap_or("?"));
        }
    }
    o
}

pub fn run(since: &str, json: bool) -> Result<()> {
    let name = barkcli_core::commands::boards::resolve_board(None)?;
    let board = read_board(&name)?;
    let s = summarize(&board, parse_since(since)?);

    if json {
        let output = serde_json::json!({
            "board": name,
            "date": chrono::Utc::now().to_rfc3339(),
            "since": since,
            "summary": {
                "completed": s.completed.len(),
                "in_progress": s.in_progress.len(),
                "blocked": s.blocked.len(),
                "todo": s.todo,
                "done": s.done,
                "total": s.total,
                "completion_rate": s.completion_rate,
                "delivered_effort": s.delivered_effort,
                "total_effort": s.total_effort
            },
            "completed_cards": s.completed.iter().map(|c| serde_json::json!({
                "id": c.id, "title": c.title, "priority": c.priority,
                "labels": c.labels, "assignee": c.assignee, "effort": c.effort
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }
    print!("{}", render_text(&name, since, &s));
    Ok(())
}

/// `report --sprint <name>` — effort burndown for a sprint's cards.
pub fn run_sprint_report(sprint_name: &str, json: bool) -> Result<()> {
    let name = barkcli_core::commands::boards::resolve_board(None)?;
    let board = read_board(&name)?;

    let tag = format!("sprint:{}", sprint_name);
    let cards: Vec<_> = board
        .cards
        .iter()
        .filter(|c| c.labels.iter().any(|l| l == &tag))
        .collect();

    if cards.is_empty() {
        // Fall back: cards whose parent chain leads to a sprint-tagged PBI
        println!("No cards tagged '{}' — tag cards with `-l {}` or link them to a tagged PBI.", tag, tag);
        return Ok(());
    }

    let total: u32 = cards.iter().filter_map(|c| c.effort).sum();
    let done: u32 = cards.iter().filter(|c| c.column == "done").filter_map(|c| c.effort).sum();
    let remaining: u32 = total - done;

    if json {
        let output = serde_json::json!({
            "sprint": sprint_name,
            "total_effort": total,
            "done_effort": done,
            "remaining_effort": remaining,
            "cards": cards.iter().map(|c| serde_json::json!({
                "id": c.id, "title": c.title, "column": c.column, "effort": c.effort
            })).collect::<Vec<_>>()
        });
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    let pct = if total > 0 { (done as f64 / total as f64 * 100.0).round() as u32 } else { 0 };
    let bar_width = 20usize;
    let filled = ((pct as usize) * bar_width / 100).min(bar_width);
    let bar: String = format!(
        "[{}{}] {}%",
        "█".repeat(filled),
        "░".repeat(bar_width - filled),
        pct
    );

    println!("## Sprint Burndown — {}", sprint_name);
    println!();
    println!("{}", bar);
    println!();
    println!("| Metric | Points |");
    println!("|--------|--------|");
    println!("| Total | {} |", total);
    println!("| Done | {} |", done);
    println!("| Remaining | {} |", remaining);
    println!();
    println!("### Cards");
    for c in &cards {
        let col = match c.column.as_str() {
            "done" => "✅",
            "doing" => "🔄",
            "review" => "👀",
            _ => "📋",
        };
        println!(
            "- {} **{}** `[{}]` ({}){}",
            col,
            c.title,
            c.id,
            c.column,
            c.effort.map(|e| format!(" — {} pts", e)).unwrap_or_default()
        );
    }
    Ok(())
}

fn labels_suffix(c: &barkcli_core::models::Card) -> String {
    if c.labels.is_empty() { String::new() } else { format!(" — {}", labels_str(c)) }
}

fn labels_str(c: &barkcli_core::models::Card) -> String {
    if c.labels.is_empty() {
        String::new()
    } else {
        c.labels.iter().map(|l| format!("`{}`", l)).collect::<Vec<_>>().join(" ")
    }
}

fn parse_since(s: &str) -> Result<chrono::DateTime<chrono::Utc>> {
    // Handle relative times
    if let Some(days) = s.strip_suffix(" days ago").and_then(|s| s.trim().parse::<i64>().ok()) {
        return Ok(chrono::Utc::now() - chrono::Duration::days(days));
    }
    if let Some(weeks) = s.strip_suffix(" weeks ago").and_then(|s| s.trim().parse::<i64>().ok()) {
        return Ok(chrono::Utc::now() - chrono::Duration::weeks(weeks));
    }
    if let Some(n) = s.strip_suffix('d').and_then(|n| n.parse::<i64>().ok()) {
        return Ok(chrono::Utc::now() - chrono::Duration::days(n));
    }
    if let Some(n) = s.strip_suffix('w').and_then(|n| n.parse::<i64>().ok()) {
        return Ok(chrono::Utc::now() - chrono::Duration::weeks(n));
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(d.and_hms_opt(0, 0, 0).unwrap_or_default().and_utc());
    }
    // Try parsing as ISO date
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&chrono::Utc));
    }
    bail!("Invalid time: {}. Use '7 days ago', 7d, 2w or a date (2026-11-01).", s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use barkcli_core::models::Card;

    fn card(id: &str, column: &str, effort: Option<u32>, days_ago: i64) -> Card {
        let mut c = Card::new(id, id, column);
        c.effort = effort;
        c.updated_at = chrono::Utc::now() - chrono::Duration::days(days_ago);
        c
    }

    #[test]
    fn report_since_filters_and_prints_rates() {
        let mut board = Board::new("dev");
        board.cards = vec![
            card("old-done", "done", Some(5), 10),
            card("new-done", "done", Some(3), 1),
            card("doing", "doing", Some(2), 0),
            card("todo", "todo", None, 0),
        ];
        let s = summarize(&board, parse_since("7 days ago").unwrap());
        assert_eq!(s.completed.len(), 1, "only cards completed in the window");
        assert_eq!(s.completed[0].id, "new-done");
        assert_eq!(s.delivered_effort, 3);
        assert_eq!(s.completion_rate, 50, "2 of 4 cards are done");
        let text = render_text("dev", "7 days ago", &s);
        assert!(text.contains("Completion rate: 50%"), "{text}");
        assert!(text.contains("Delivered effort: 3 pts"), "{text}");
        assert!(!text.contains("old-done"), "{text}");

        assert!(parse_since("7d").is_ok() && parse_since("2w").is_ok() && parse_since("2026-11-01").is_ok());
        assert!(parse_since("soon").is_err());
    }
}
