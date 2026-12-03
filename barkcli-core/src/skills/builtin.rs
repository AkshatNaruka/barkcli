pub fn builtin_skills() -> Vec<crate::skills::Skill> {
    vec![
        load_builtin(include_str!("builtin/mvp.md"), "mvp.md"),
        load_builtin(include_str!("builtin/planning.md"), "planning.md"),
        load_builtin(include_str!("builtin/scrum-master.md"), "scrum-master.md"),
        load_builtin(include_str!("builtin/test.md"), "test.md"),
        load_builtin(include_str!("builtin/tdd.md"), "tdd.md"),
        load_builtin(include_str!("builtin/code-review.md"), "code-review.md"),
        load_builtin(include_str!("builtin/security-audit.md"), "security-audit.md"),
        load_builtin(include_str!("builtin/performance-engineer.md"), "performance-engineer.md"),
        load_builtin(include_str!("builtin/database-architect.md"), "database-architect.md"),
        load_builtin(include_str!("builtin/architecture-review.md"), "architecture-review.md"),
        load_builtin(include_str!("builtin/debugging.md"), "debugging.md"),
        load_builtin(include_str!("builtin/refactoring.md"), "refactoring.md"),
        load_builtin(include_str!("builtin/api-design.md"), "api-design.md"),
        load_builtin(include_str!("builtin/frontend-design.md"), "frontend-design.md"),
        load_builtin(include_str!("builtin/swe-bench.md"), "swe-bench.md"),
    ]
}

fn load_builtin(content: &str, filename: &str) -> crate::skills::Skill {
    crate::skills::loader::parse_skill(content, filename, crate::skills::SkillSource::Builtin)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ships_fifteen_builtin_skills() {
        let skills = super::builtin_skills();
        assert_eq!(skills.len(), 15);
        let mut ids: Vec<_> = skills.iter().map(|s| s.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 15, "ids are unique");
    }
}
