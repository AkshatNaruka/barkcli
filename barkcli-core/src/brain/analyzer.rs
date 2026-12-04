//! Structural Codebase Architecture Analyzer.
//!
//! Analyzes repository layout, workspace configuration (Cargo.toml, package.json),
//! subsystem boundaries, core models, services, and architectural invariants.
//! Constructs a persistent, self-improving Codebase Brain — NOT an activity log.

use std::path::{Path, PathBuf};

use chrono::Utc;

use crate::brain::graph::{BrainEdge, BrainNode, EdgeKind, NodeEvidence, NodeKind};
use crate::storage::board_dir::find_board_dir;

/// Analyze the repository and discover structural architecture, key components,
/// domain models, boundaries, and invariants.
pub fn analyze_codebase(board_name: &str) -> (Vec<BrainNode>, Vec<BrainEdge>) {
    let root = match find_board_dir().ok().and_then(|d| d.parent().map(|p| p.to_path_buf())) {
        Some(r) => r,
        None => PathBuf::from("."),
    };
    analyze_codebase_at(&root, board_name)
}

/// The barkcli repository itself (its curated services and invariants only
/// describe barkcli; any other repo gets discovered facts only).
pub fn is_barkcli_repo(root: &Path) -> bool {
    std::fs::read_to_string(root.join("Cargo.toml"))
        .map(|c| cargo_members(&c).iter().any(|m| m == "barkcli-core"))
        .unwrap_or(false)
}

pub(crate) fn head_sha(root: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(root)
        .output()
        .ok()?;
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !sha.is_empty()).then_some(sha)
}

/// Members of a Cargo workspace, single- or multi-line, with `dir/*` globs
/// left for the caller to expand.
fn cargo_members(content: &str) -> Vec<String> {
    let Some(at) = content.find("members") else { return Vec::new() };
    let rest = &content[at..];
    let (Some(open), Some(close)) = (rest.find('['), rest.find(']')) else { return Vec::new() };
    if close < open {
        return Vec::new();
    }
    rest[open + 1..close]
        .split(',')
        .map(|m| m.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|m| !m.is_empty())
        .collect()
}

/// Expand `dir/*` (one level) or return the literal path, keeping only
/// directories that hold `marker`.
fn expand_glob(root: &Path, pattern: &str, marker: &str) -> Vec<PathBuf> {
    let pattern = pattern.trim_end_matches('/');
    if let Some(base) = pattern.strip_suffix("/*") {
        let Ok(entries) = std::fs::read_dir(root.join(base)) else { return Vec::new() };
        let mut out: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join(marker).exists())
            .collect();
        out.sort();
        out
    } else if root.join(pattern).join(marker).exists() {
        vec![root.join(pattern)]
    } else {
        Vec::new()
    }
}

/// A package found in the repository: name, kind and its manifest path.
struct Found {
    name: String,
    kind: &'static str,
    manifest: String,
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().to_string()
}

/// Packages discovered from manifests: Cargo workspace members, npm/pnpm
/// workspaces, Python packages, and top-level directories with a manifest.
fn discover_packages(root: &Path) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let push = |name: String, kind: &'static str, manifest: String, found: &mut Vec<Found>| {
        if !name.is_empty() && !found.iter().any(|f| f.name == name) {
            found.push(Found { name, kind, manifest });
        }
    };
    if let Ok(c) = std::fs::read_to_string(root.join("Cargo.toml")) {
        for m in cargo_members(&c) {
            for dir in expand_glob(root, &m, "Cargo.toml") {
                let name = rel(root, &dir);
                push(name.clone(), "Rust crate", format!("{name}/Cargo.toml"), &mut found);
            }
        }
    }
    let mut js_globs: Vec<String> = Vec::new();
    if let Ok(pkg) = std::fs::read_to_string(root.join("package.json")) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&pkg) {
            let ws = v.get("workspaces");
            let list = ws.and_then(|w| w.as_array()).or_else(|| ws.and_then(|w| w.get("packages")).and_then(|p| p.as_array()));
            js_globs.extend(list.into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)));
        }
    }
    if let Ok(y) = std::fs::read_to_string(root.join("pnpm-workspace.yaml")) {
        if let Ok(v) = serde_yaml::from_str::<serde_yaml::Value>(&y) {
            if let Some(list) = v.get("packages").and_then(|p| p.as_sequence()) {
                js_globs.extend(list.iter().filter_map(|x| x.as_str().map(str::to_string)));
            }
        }
    }
    for g in js_globs {
        for dir in expand_glob(root, &g, "package.json") {
            let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            push(name, "JS package", format!("{}/package.json", rel(root, &dir)), &mut found);
        }
    }
    for base in [root.join("src"), root.to_path_buf()] {
        let Ok(entries) = std::fs::read_dir(&base) else { continue };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.join("__init__.py").exists()).collect();
        dirs.sort();
        for dir in dirs {
            let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            push(name, "Python package", format!("{}/__init__.py", rel(root, &dir)), &mut found);
        }
    }
    if let Ok(entries) = std::fs::read_dir(root) {
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "dist" | "build" | "vendor") {
                continue;
            }
            for (marker, kind) in [("Cargo.toml", "Rust crate"), ("package.json", "JS package"), ("pyproject.toml", "Python project")] {
                if dir.join(marker).exists() {
                    push(name.clone(), kind, format!("{name}/{marker}"), &mut found);
                    break;
                }
            }
        }
    }
    found
}

pub fn analyze_codebase_at(root: &Path, board_name: &str) -> (Vec<BrainNode>, Vec<BrainEdge>) {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let barkcli = is_barkcli_repo(root);
    let sha = head_sha(root);

    // 1. Root Codebase Architecture Node
    let root_id = "codebase:root".to_string();
    let repo_name = root
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| board_name.to_string());
    let manifests: Vec<String> = ["Cargo.toml", "package.json", "pyproject.toml", "go.mod"]
        .iter()
        .filter(|m| root.join(m).exists())
        .map(|m| m.to_string())
        .collect();

    nodes.push(BrainNode {
        id: root_id.clone(),
        label: format!("{} Codebase", repo_name),
        kind: NodeKind::Subsystem,
        tier: Some("long_term".into()),
        importance: 1.0,
        access_count: 50,
        tags: vec!["architecture".into(), "root".into()],
        created_at: Utc::now(),
        description: Some(format!("Primary repository and architectural boundary for {}", repo_name)),
        evidence: Some(NodeEvidence {
            files: manifests,
            commit_sha: sha.clone(),
            ..Default::default()
        }),
    });

    // 2. Discover packages from manifests
    discover_subsystems(root, &root_id, barkcli, sha.as_deref(), &mut nodes, &mut edges);

    // 3–4. Curated services and invariants describe barkcli itself only.
    if barkcli {
        register_core_services(&root_id, &mut nodes, &mut edges);
        register_architectural_invariants(&root_id, &mut nodes, &mut edges);
    }

    (nodes, edges)
}

fn discover_subsystems(
    root: &Path,
    root_id: &str,
    barkcli: bool,
    sha: Option<&str>,
    nodes: &mut Vec<BrainNode>,
    edges: &mut Vec<BrainEdge>,
) {
    let mut found = discover_packages(root);
    if barkcli {
        // barkcli's non-crate surfaces
        for (name, marker) in [("web", "web/package.json"), ("desktop", "desktop/Cargo.toml"), ("barkcli-ios", "barkcli-ios/Package.swift")] {
            if root.join(marker).exists() && !found.iter().any(|f| f.name == name) {
                found.push(Found { name: name.into(), kind: "component", manifest: marker.into() });
            }
        }
    }
    let discovered_subsystems: Vec<String> = found.iter().map(|f| f.name.clone()).collect();
    let generic: std::collections::HashMap<String, (&'static str, String)> =
        found.into_iter().map(|f| (f.name, (f.kind, f.manifest))).collect();

    for sub in &discovered_subsystems {
        let node_id = format!("subsystem:{}", sub);
        let (kind_label, manifest) = generic.get(sub).cloned().unwrap_or(("package", String::new()));
        let curated = if barkcli { sub.as_str() } else { "" };
        let (label, desc, files) = match curated {
            "barkcli-core" => (
                "barkcli-core (Domain & Engine)",
                "Core domain models, tiered memory, storage, symbol indexing, call graphs, and agent orchestration.",
                vec!["barkcli-core/src/lib.rs".into(), "barkcli-core/Cargo.toml".into()],
            ),
            "barkcli-server" => (
                "barkcli-server (Control Plane API)",
                "Axum HTTP REST endpoints, WebSocket streaming, and background runtime coordination.",
                vec!["barkcli-server/src/lib.rs".into(), "barkcli-server/src/main.rs".into()],
            ),
            "barkcli-cli" => (
                "barkcli-cli (CLI Interface)",
                "Command-line power tools for planning, dispatching, reviewing, and diagnosing boards.",
                vec!["barkcli-cli/src/main.rs".into()],
            ),
            "barkcli-tui" => (
                "barkcli-tui (Terminal UI)",
                "Interactive terminal dashboard with keyboard navigation and live status.",
                vec!["barkcli-tui/src/main.rs".into()],
            ),
            "web" => (
                "web (React UI Control Plane)",
                "React + TypeScript interface: ProjectHub, Kanban board, 3D Brain graph, review gates, and threads.",
                vec!["web/src/App.tsx".into(), "web/package.json".into()],
            ),
            "desktop" => (
                "desktop (Tauri macOS Shell)",
                "Tauri native shell managing server lifecycle, project discovery, and menu integrations.",
                vec!["desktop/src/main.rs".into(), "desktop/Cargo.toml".into()],
            ),
            "barkcli-ios" => (
                "barkcli-ios (SwiftUI Client)",
                "Native iOS client for mobile monitoring and review workflows.",
                vec!["barkcli-ios/Package.swift".into()],
            ),
            _ => (
                sub.as_str(),
                kind_label,
                vec![manifest.clone()],
            ),
        };
        let desc = if curated.is_empty() { format!("{kind_label} discovered from {manifest}") } else { desc.to_string() };

        nodes.push(BrainNode {
            id: node_id.clone(),
            label: label.to_string(),
            kind: NodeKind::Subsystem,
            tier: Some("long_term".into()),
            importance: 0.9,
            access_count: 25,
            tags: vec!["subsystem".into(), sub.clone()],
            created_at: Utc::now(),
            description: Some(desc),
            evidence: Some(NodeEvidence {
                files,
                commit_sha: sha.map(str::to_string),
                ..Default::default()
            }),
        });

        edges.push(BrainEdge {
            from: root_id.to_string(),
            to: node_id.clone(),
            kind: EdgeKind::Contains,
            weight: 1.0,
        });

        // Curated internal modules and edges (barkcli repository only)
        if !barkcli {
            continue;
        }
        if sub == "barkcli-core" {
            let core_modules = [
                ("storage", "Storage & Persistence", "Local filesystem board, sprints, configs, and git worktrees."),
                ("memory", "Tiered Memory Store", "Working, short-term, long-term memory consolidation and facts."),
                ("agent", "Agent Execution & Queue", "Process management, worktree isolation, and backend adapters."),
                ("code", "Code Intelligence", "SymbolIndex, regex parsers, CallGraph, and card-to-code matching."),
                ("context", "Context Engine", "Repo map, context packager, and prompt injection builder."),
            ];
            for (mod_id, mod_label, mod_desc) in core_modules {
                let m_id = format!("module:core:{}", mod_id);
                nodes.push(BrainNode {
                    id: m_id.clone(),
                    label: mod_label.to_string(),
                    kind: NodeKind::Module,
                    tier: Some("long_term".into()),
                    importance: 0.8,
                    access_count: 15,
                    tags: vec!["module".into(), "core".into(), mod_id.to_string()],
                    created_at: Utc::now(),
                    description: Some(mod_desc.to_string()),
                    evidence: Some(NodeEvidence {
                        files: vec![format!("barkcli-core/src/{}/mod.rs", mod_id)],
                        ..Default::default()
                    }),
                });
                edges.push(BrainEdge {
                    from: node_id.clone(),
                    to: m_id,
                    kind: EdgeKind::Contains,
                    weight: 0.9,
                });
            }
        } else if sub == "barkcli-server" {
            // Server depends on core
            edges.push(BrainEdge {
                from: node_id.clone(),
                to: "subsystem:barkcli-core".into(),
                kind: EdgeKind::DependsOn,
                weight: 1.0,
            });
        } else if sub == "web" {
            // Web communicates with server
            edges.push(BrainEdge {
                from: node_id.clone(),
                to: "subsystem:barkcli-server".into(),
                kind: EdgeKind::DependsOn,
                weight: 0.95,
            });
        } else if sub == "desktop" {
            // Desktop spawns server and hosts web
            edges.push(BrainEdge {
                from: node_id.clone(),
                to: "subsystem:barkcli-server".into(),
                kind: EdgeKind::Calls,
                weight: 0.9,
            });
            edges.push(BrainEdge {
                from: node_id.clone(),
                to: "subsystem:web".into(),
                kind: EdgeKind::Contains,
                weight: 0.9,
            });
        }
    }
}

fn register_core_services(
    _root_id: &str,
    nodes: &mut Vec<BrainNode>,
    edges: &mut Vec<BrainEdge>,
) {
    let services = [
        (
            "service:task_queue",
            "TaskQueue",
            NodeKind::Service,
            "Dispatches agent jobs into isolated worktrees and tracks execution lifecycle.",
            "subsystem:barkcli-core",
            vec!["barkcli-core/src/agent/queue.rs".into()],
            vec!["TaskQueue".into(), "TaskRequest".into()],
        ),
        (
            "service:memory_store",
            "MemoryStore",
            NodeKind::Service,
            "Autonomous knowledge storage with tier promotion, consolidation, and semantic retrieval.",
            "subsystem:barkcli-core",
            vec!["barkcli-core/src/memory/store.rs".into()],
            vec!["MemoryStore".into(), "MemoryEntry".into()],
        ),
        (
            "service:callgraph",
            "CallGraph & SymbolIndex",
            NodeKind::Service,
            "Multi-language code intelligence mapping definitions, callers, callees, and file symbols.",
            "subsystem:barkcli-core",
            vec!["barkcli-core/src/code/callgraph.rs".into(), "barkcli-core/src/code/index.rs".into()],
            vec!["CallGraph".into(), "SymbolIndex".into()],
        ),
        (
            "api:http_rest",
            "HTTP REST & WebSocket Gateway",
            NodeKind::Api,
            "Axum server exposing boards, cards, brain graph, agent runs, git diffs, and WebSocket events.",
            "subsystem:barkcli-server",
            vec!["barkcli-server/src/lib.rs".into()],
            vec!["app_router".into(), "brain_graph_handler".into()],
        ),
        (
            "model:card_board",
            "Board & Card Domain Models",
            NodeKind::Model,
            "Core management entities representing tasks, requirements, verification gates, and links.",
            "subsystem:barkcli-core",
            vec!["barkcli-core/src/models/card.rs".into(), "barkcli-core/src/models/board.rs".into()],
            vec!["Card".into(), "Board".into(), "ChecklistItem".into()],
        ),
        (
            "model:spec",
            "Product Spec & Plan Model",
            NodeKind::Model,
            "Specifications and phased execution plans with acceptance criteria and blocker questions.",
            "subsystem:barkcli-core",
            vec!["barkcli-core/src/models/spec.rs".into()],
            vec!["Spec".into(), "Requirement".into(), "ProductPlan".into()],
        ),
    ];

    for (id, label, kind, desc, parent_sub, files, symbols) in services {
        nodes.push(BrainNode {
            id: id.to_string(),
            label: label.to_string(),
            kind,
            tier: Some("long_term".into()),
            importance: 0.85,
            access_count: 20,
            tags: vec![format!("{:?}", kind).to_lowercase(), "core".into()],
            created_at: Utc::now(),
            description: Some(desc.to_string()),
            evidence: Some(NodeEvidence {
                files,
                symbols,
                ..Default::default()
            }),
        });

        edges.push(BrainEdge {
            from: parent_sub.to_string(),
            to: id.to_string(),
            kind: EdgeKind::Contains,
            weight: 0.85,
        });
    }
}

fn register_architectural_invariants(
    root_id: &str,
    nodes: &mut Vec<BrainNode>,
    edges: &mut Vec<BrainEdge>,
) {
    let invariants = [
        (
            "invariant:isolated_worktrees",
            "Isolated Worktree Execution",
            NodeKind::Invariant,
            "Coding agents must always run in isolated git worktrees, never modifying the primary working tree directly.",
            "subsystem:barkcli-core",
        ),
        (
            "invariant:local_first",
            "Local-First Data Ownership",
            NodeKind::Invariant,
            "All boards, cards, agent sessions, and brain memories remain on the local machine under .board/.",
            root_id,
        ),
        (
            "invariant:gate_driven_delivery",
            "Gate-Driven Merge Train",
            NodeKind::Invariant,
            "No agent-produced code merges into master without passing verification checks and human review.",
            "subsystem:barkcli-core",
        ),
        (
            "convention:board_dir_resolution",
            "Board Directory Resolution Convention",
            NodeKind::Convention,
            "Always use find_board_dir() / store.board_dir() to resolve active board directories uniformly.",
            "module:core:storage",
        ),
        (
            "convention:non_blocking_ui",
            "Non-Blocking UI & Async Transport",
            NodeKind::Convention,
            "Desktop and Web UI never access local files synchronously; all operations use the async REST or WebSocket API.",
            "subsystem:web",
        ),
        (
            "pitfall:git_worktree_cleanup",
            "Worktree Orphan Pitfall",
            NodeKind::Pitfall,
            "Aborted runs or killed agent processes must release their git worktrees to prevent lock contention.",
            "service:task_queue",
        ),
    ];

    for (id, label, kind, desc, constrained_target) in invariants {
        nodes.push(BrainNode {
            id: id.to_string(),
            label: label.to_string(),
            kind,
            tier: Some("long_term".into()),
            importance: 0.9,
            access_count: 30,
            tags: vec!["engineering_rule".into(), format!("{:?}", kind).to_lowercase()],
            created_at: Utc::now(),
            description: Some(desc.to_string()),
            evidence: Some(NodeEvidence {
                files: vec!["DESIGN.md".into()],
                ..Default::default()
            }),
        });

        edges.push(BrainEdge {
            from: constrained_target.to_string(),
            to: id.to_string(),
            kind: EdgeKind::ConstrainedBy,
            weight: 0.9,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bark-brain-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn git(root: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git").args(args).current_dir(root).output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    }

    #[test]
    fn analyzer_on_foreign_repo_emits_no_barkcli_nodes() {
        let root = tmp("foreign");
        std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\"app\", \"lib\"]\n").unwrap();
        for m in ["app", "lib"] {
            std::fs::create_dir_all(root.join(m)).unwrap();
            std::fs::write(root.join(m).join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        }
        let (nodes, edges) = analyze_codebase_at(&root, "tasks");
        let ids: Vec<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        assert!(ids.contains(&"subsystem:app") && ids.contains(&"subsystem:lib"), "{ids:?}");
        for n in &nodes {
            let text = format!("{} {} {}", n.id, n.label, n.description.clone().unwrap_or_default()).to_lowercase();
            assert!(!text.contains("barkcli"), "barkcli-specific node in a foreign repo: {} / {}", n.id, n.label);
            assert!(!matches!(n.kind, NodeKind::Service | NodeKind::Invariant | NodeKind::Model | NodeKind::Api), "curated node in a foreign repo: {}", n.id);
        }
        assert!(edges.iter().all(|e| !e.to.contains("barkcli")), "{edges:?}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn analyzer_discovers_js_workspaces_and_python_packages() {
        let root = tmp("poly");
        std::fs::write(root.join("package.json"), r#"{"name":"mono","workspaces":["packages/*"]}"#).unwrap();
        for p in ["ui", "api"] {
            std::fs::create_dir_all(root.join("packages").join(p)).unwrap();
            std::fs::write(root.join("packages").join(p).join("package.json"), "{}").unwrap();
        }
        std::fs::write(root.join("pnpm-workspace.yaml"), "packages:\n  - tools/*\n").unwrap();
        std::fs::create_dir_all(root.join("tools/cli")).unwrap();
        std::fs::write(root.join("tools/cli/package.json"), "{}").unwrap();
        std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"mypkg\"\n").unwrap();
        std::fs::create_dir_all(root.join("src/mypkg")).unwrap();
        std::fs::write(root.join("src/mypkg/__init__.py"), "").unwrap();
        let (nodes, _) = analyze_codebase_at(&root, "tasks");
        let ids: Vec<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        for want in ["subsystem:ui", "subsystem:api", "subsystem:cli", "subsystem:mypkg"] {
            assert!(ids.contains(&want), "missing {want}: {ids:?}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn graph_is_stale_when_head_moves() {
        let root = tmp("stale");
        std::fs::write(root.join("package.json"), "{}").unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["config", "user.email", "t@t"]);
        git(&root, &["config", "user.name", "t"]);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-qm", "one"]);
        let (nodes, edges) = analyze_codebase_at(&root, "tasks");
        let graph = crate::brain::graph::BrainGraph { version: 2, nodes, edges, ..Default::default() };
        assert!(!crate::brain::graph::is_stale_for(&graph, &root));
        std::fs::write(root.join("b.txt"), "x").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-qm", "two"]);
        assert!(crate::brain::graph::is_stale_for(&graph, &root), "a new commit must refresh the graph");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn barkcli_repository_keeps_its_curated_graph() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert!(is_barkcli_repo(repo));
        let (nodes, _) = analyze_codebase_at(repo, "dev");
        assert!(nodes.iter().any(|n| n.id == "subsystem:barkcli-core"));
        assert!(nodes.iter().any(|n| matches!(n.kind, NodeKind::Invariant)), "curated invariants stay in barkcli");
    }

    #[test]
    fn discovered_nodes_carry_commit_sha() {
        let root = tmp("sha");
        std::fs::write(root.join("package.json"), "{}").unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["config", "user.email", "t@t"]);
        git(&root, &["config", "user.name", "t"]);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-qm", "init"]);
        let head = String::from_utf8(
            std::process::Command::new("git").args(["rev-parse", "--short", "HEAD"]).current_dir(&root).output().unwrap().stdout,
        )
        .unwrap();
        let (nodes, _) = analyze_codebase_at(&root, "tasks");
        let root_node = nodes.iter().find(|n| n.id == "codebase:root").unwrap();
        assert_eq!(root_node.evidence.as_ref().and_then(|e| e.commit_sha.clone()).as_deref(), Some(head.trim()));
        let _ = std::fs::remove_dir_all(root);
    }
}
