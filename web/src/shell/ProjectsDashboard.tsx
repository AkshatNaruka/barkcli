import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Board, ProjectSummary } from "../lib/types";
import {
  forgetProject,
  isDesktop,
  isScratchPath,
  openProjectDialog,
  openTerminal,
  projectSummaries,
  renameProject,
  revealProject,
  saveProject,
  switchProject,
} from "../lib/desktop";
import { navigate } from "../lib/hashnav";
import { Icon, type IconName } from "../components/Icon";
import { AccessibleDialog } from "../components/AccessibleDialog";
import { ActionMenu } from "../components/ActionMenu";

type ProjectFilter = "all" | "review" | "dirty" | "setup";

interface ProjectsDashboardProps {
  currentRoot?: string;
  currentName?: string;
  currentBoard?: Board | null;
  currentBoardName?: string | null;
  currentBoards?: string[];
  currentAgents?: number;
  onOpenFolder: () => void;
  onNotify: (message: string) => void;
}

const FILTERS: Array<{ id: ProjectFilter; label: string }> = [
  { id: "all", label: "All" },
  { id: "review", label: "Needs review" },
  { id: "dirty", label: "Uncommitted" },
  { id: "setup", label: "Setup" },
];

const TONES = ["copper", "moss", "sky", "iris", "rose", "amber"] as const;

function initials(name: string): string {
  return name
    .split(/[\s._-]+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((part) => part[0]?.toUpperCase())
    .join("")
    .slice(0, 2) || "PR";
}

function toneFor(path: string): string {
  let hash = 0;
  for (let index = 0; index < path.length; index += 1) {
    hash = (hash * 31 + path.charCodeAt(index)) >>> 0;
  }
  return `is-${TONES[hash % TONES.length]}`;
}

function compactPath(path: string): string {
  const parts = path.split("/").filter(Boolean);
  return parts.slice(-2).join("/");
}

function relativeEpoch(seconds?: number | null): string {
  if (!seconds) return "No activity yet";
  const delta = Math.max(0, Math.floor(Date.now() / 1000) - seconds);
  if (delta < 60) return "Just now";
  if (delta < 3600) return `${Math.floor(delta / 60)}m ago`;
  if (delta < 86400) return `${Math.floor(delta / 3600)}h ago`;
  if (delta < 86400 * 30) return `${Math.floor(delta / 86400)}d ago`;
  return `${Math.floor(delta / (86400 * 30))}mo ago`;
}

function reviewCount(project: ProjectSummary): number {
  return project.boards.reduce((sum, board) => sum + board.review, 0);
}

function openCount(project: ProjectSummary): number {
  return project.boards.reduce((sum, board) => sum + board.cards - board.done, 0);
}

function needsSetup(project: ProjectSummary): boolean {
  return !project.available || project.boards.length === 0 || project.agents === 0;
}

function statusFor(project: ProjectSummary): { label: string; tone: string } {
  if (!project.available) return { label: "Missing folder", tone: "muted" };
  if (project.board_files > 0 && project.boards.length === 0) {
    return { label: "Board unreadable", tone: "warn" };
  }
  if (project.boards.length === 0) return { label: "Setup needed", tone: "warn" };
  const review = reviewCount(project);
  if (review > 0) return { label: `${review} to review`, tone: "review" };
  if (project.git && !project.git.clean) {
    return {
      label: `${project.git.changes} uncommitted`,
      tone: "warn",
    };
  }
  if (project.agents === 0) return { label: "No agents", tone: "muted" };
  return { label: "Ready", tone: "ok" };
}

function makeFallback({
  root,
  name,
  board,
  boardName,
  boards,
  agents,
}: {
  root?: string;
  name?: string;
  board?: Board | null;
  boardName?: string | null;
  boards?: string[];
  agents?: number;
}): ProjectSummary | null {
  if (!root) return null;
  const cards = board?.cards || [];
  const columns = cards.reduce<Record<string, number>>((counts, card) => {
    counts[card.column] = (counts[card.column] || 0) + 1;
    return counts;
  }, {});
  return {
    path: root,
    name: name || root.split("/").filter(Boolean).pop() || "project",
    current: true,
    available: true,
    board_files: 1,
    boards: [
      {
        name: boardName || boards?.[0] || "board",
        cards: cards.length,
        todo: columns.todo || 0,
        doing: columns.doing || 0,
        review: columns.review || 0,
        done: columns.done || 0,
      },
    ],
    active_board: boardName || boards?.[0] || null,
    agents: agents || 0,
    threads: 0,
    last_active: Math.floor(Date.now() / 1000),
    git: null,
  };
}

export function ProjectsDashboard({
  currentRoot,
  currentName,
  currentBoard,
  currentBoardName,
  currentBoards,
  currentAgents,
  onOpenFolder,
  onNotify,
}: ProjectsDashboardProps) {
  const fallback = useMemo(
    () =>
      makeFallback({
        root: currentRoot,
        name: currentName,
        board: currentBoard,
        boardName: currentBoardName,
        boards: currentBoards,
        agents: currentAgents,
      }),
    [currentRoot, currentName, currentBoard, currentBoardName, currentBoards, currentAgents]
  );
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<ProjectFilter>("all");
  const [switching, setSwitching] = useState<string | null>(null);
  const [view, setView] = useState<"grid" | "list">("grid");
  const [menuFor, setMenuFor] = useState<string | null>(null);
  const menuTriggerRef = useRef<HTMLButtonElement | null>(null);
  const [renameTarget, setRenameTarget] = useState<ProjectSummary | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [removeTarget, setRemoveTarget] = useState<ProjectSummary | null>(null);
  const [managing, setManaging] = useState(false);

  const load = useCallback(async () => {
    if (!isDesktop()) {
      setProjects(fallback ? [fallback] : []);
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      const next = await projectSummaries();
      // The scratch workspace is where "No project" threads live; it is not a
      // project the user manages, so it never appears in this list.
      const managed = next.filter((project) => !isScratchPath(project.path));
      setProjects(managed.length ? managed : fallback ? [fallback] : []);
      setError(null);
    } catch {
      setProjects(fallback ? [fallback] : []);
      setError("Could not read recent projects.");
    } finally {
      setLoading(false);
    }
  }, [fallback]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!isDesktop()) return;
    const refresh = () => void load();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [load]);

  const openProject = async (project: ProjectSummary, target: "chat" | "review" | "hub" = "hub") => {
    if (!project.available) {
      onNotify(`${project.name} is no longer on disk. Open the folder again.`);
      return;
    }
    if (project.path === currentRoot) {
      navigate(target);
      return;
    }
    if (switching) return;
    setSwitching(project.path);
    const opened = await switchProject(project.path, target);
    if (!opened) {
      setSwitching(null);
      onNotify(`Could not open ${project.name}. The current project is still open.`);
      return;
    }
    void projectSummaries().then((next) => setProjects(next.length ? next : projects));
    setSwitching(null);
  };

  const startRename = (project: ProjectSummary) => {
    setMenuFor(null);
    setRenameTarget(project);
    setRenameValue(project.name);
  };

  const submitRename = async () => {
    if (!renameTarget || managing) return;
    const name = renameValue.trim();
    if (!name || name === renameTarget.name) {
      setRenameTarget(null);
      return;
    }
    setManaging(true);
    try {
      const renamed = await renameProject(renameTarget.path, name);
      if (!renamed) {
        onNotify("Could not rename this project. Renaming needs the Bark Mac app.");
        return;
      }
      setProjects((prev) =>
        prev.map((project) => (project.path === renamed.path ? { ...project, name: renamed.name } : project))
      );
      setRenameTarget(null);
      onNotify(`Renamed to ${renamed.name}.`);
    } finally {
      setManaging(false);
    }
  };

  const submitRemove = async () => {
    if (!removeTarget || managing) return;
    const target = removeTarget;
    setManaging(true);
    try {
      const removed = await forgetProject(target.path);
      if (!removed) {
        onNotify("Could not remove this project. Removing needs the Bark Mac app.");
        return;
      }
      setProjects((prev) => prev.filter((project) => project.path !== target.path));
      setRemoveTarget(null);
      onNotify(`${target.name} removed from Bark. Files on disk are untouched.`);
    } finally {
      setManaging(false);
    }
  };

  const locateProject = async (project: ProjectSummary) => {
    setMenuFor(null);
    const picked = await openProjectDialog();
    if (!picked?.path) return;
    setManaging(true);
    try {
      const added = await saveProject(picked.path);
      if (!added) {
        onNotify("Could not add that folder.");
        return;
      }
      if (picked.path !== project.path) await forgetProject(project.path);
      onNotify(`${project.name} now points at ${added.path}.`);
      await load();
    } finally {
      setManaging(false);
    }
  };

  const revealInFinder = async (project: ProjectSummary) => {
    setMenuFor(null);
    const ok = await revealProject(project.path);
    if (!ok) onNotify(`Could not reveal ${project.name}. Its folder may be missing.`);
  };

  const openProjectTerminal = async (project: ProjectSummary) => {
    setMenuFor(null);
    const ok = await openTerminal(project.path);
    if (!ok) onNotify(`Could not open a terminal for ${project.name}.`);
  };

  // A project whose folder is gone cannot be opened, so it never belongs in the
  // project grid. It gets its own list where it can be relocated or removed.
  const live = useMemo(() => projects.filter((project) => project.available), [projects]);
  const missing = useMemo(() => projects.filter((project) => !project.available), [projects]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return live
      .filter((project) => {
        if (filter === "review" && reviewCount(project) === 0) return false;
        if (filter === "dirty" && (!project.git || project.git.clean)) return false;
        if (filter === "setup" && !needsSetup(project)) return false;
        if (!q) return true;
        return [project.name, project.path, project.git?.branch, project.git?.last_commit]
          .filter(Boolean)
          .some((value) => String(value).toLowerCase().includes(q));
      })
      .sort((a, b) => {
        if (a.current !== b.current) return a.current ? -1 : 1;
        const review = reviewCount(b) - reviewCount(a);
        if (review !== 0) return review;
        return (b.last_active || 0) - (a.last_active || 0);
      });
  }, [live, query, filter]);

  const totals = useMemo(
    () => ({
      projects: live.length,
      open: live.reduce((sum, project) => sum + openCount(project), 0),
      review: live.reduce((sum, project) => sum + reviewCount(project), 0),
      agents: live.reduce((sum, project) => sum + project.agents, 0),
      dirty: live.filter((project) => project.git && !project.git.clean).length,
    }),
    [live]
  );

  const attention = useMemo(() => {
    const items: Array<{
      project: ProjectSummary;
      label: string;
      detail: string;
      icon: IconName;
      tone: string;
    }> = [];
    for (const project of projects) {
      const review = reviewCount(project);
      if (review > 0) {
        items.push({
          project,
          label: `${review} change${review === 1 ? "" : "s"} to review`,
          detail: project.name,
          icon: "eye",
          tone: "review",
        });
      }
      if (project.git && !project.git.clean) {
        items.push({
          project,
          label: `${project.git.changes} uncommitted change${project.git.changes === 1 ? "" : "s"}`,
          detail: project.name,
          icon: "branch",
          tone: "warn",
        });
      }
      if (project.available && project.agents === 0) {
        items.push({
          project,
          label: "No agents hired",
          detail: project.name,
          icon: "users",
          tone: "muted",
        });
      }
      if (!project.available) {
        items.push({
          project,
          label: "Folder is missing",
          detail: project.name,
          icon: "warn",
          tone: "warn",
        });
      }
    }
    return items.slice(0, 5);
  }, [projects]);

  const current = projects.find((project) => project.path === currentRoot);
  const desktop = isDesktop();

  return (
    <div className="projects-screen">
      <div className="projects-toolbar">
        <label className="projects-search">
          <Icon name="search" size={14} />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search projects, paths, or branches…"
            aria-label="Search projects"
          />
          {query && (
            <button type="button" onClick={() => setQuery("")} aria-label="Clear search">
              <Icon name="x" size={12} />
            </button>
          )}
        </label>
        <div className="projects-filters" role="group" aria-label="Filter projects">
          {FILTERS.map((item) => {
            const active = filter === item.id;
            const count =
              item.id === "all"
                ? live.length
                : item.id === "review"
                  ? live.filter((project) => reviewCount(project) > 0).length
                  : item.id === "dirty"
                    ? live.filter((project) => project.git && !project.git.clean).length
                    : live.filter(needsSetup).length;
            return (
              <button
                key={item.id}
                type="button"
                aria-pressed={active}
                className={active ? "is-active" : ""}
                onClick={() => setFilter(item.id)}
              >
                {item.label}
                {count > 0 && <span>{count}</span>}
              </button>
            );
          })}
        </div>
        <div className="projects-view-toggle" role="group" aria-label="Project layout">
          <button type="button" aria-pressed={view === "grid"} aria-label="Grid view" onClick={() => setView("grid")}>
            <Icon name="grid" size={13} />
          </button>
          <button type="button" aria-pressed={view === "list"} aria-label="List view" onClick={() => setView("list")}>
            <Icon name="list" size={13} />
          </button>
        </div>
        <span className="projects-count">
          {filtered.length} of {live.length}
        </span>
        <div className="projects-actions">
          <button type="button" className="projects-quiet-button" onClick={() => void load()} title="Refresh projects">
            <Icon name="refresh" size={13} />
            Refresh
          </button>
          <button type="button" className="bark-primary" onClick={onOpenFolder} title="Add a folder Bark should track">
            <Icon name="plus" size={13} />
            Add project
          </button>
        </div>
      </div>

      {error && (
        <div className="projects-error" role="alert">
          <Icon name="warn" size={13} />
          {error}
          <button type="button" onClick={() => void load()}>Retry</button>
        </div>
      )}

      <div className="projects-layout">
        <aside className="projects-pulse" aria-label="Workspace overview">
          <section className="pulse-card">
            <header>
              <h2>Workspace</h2>
              <span>{desktop ? "Local" : "Browser"}</span>
            </header>
            <div className="pulse-stats">
              <div>
                <strong>{totals.projects}</strong>
                <span>Projects</span>
              </div>
              <div>
                <strong>{totals.open}</strong>
                <span>Open cards</span>
              </div>
              <div className={totals.review > 0 ? "is-attention" : ""}>
                <strong>{totals.review}</strong>
                <span>To review</span>
              </div>
              <div>
                <strong>{totals.agents}</strong>
                <span>Agents hired</span>
              </div>
            </div>
            {totals.dirty > 0 && (
              <p className="pulse-note-line">
                <Icon name="branch" size={11} />
                {totals.dirty} project{totals.dirty === 1 ? "" : "s"} with uncommitted work
              </p>
            )}
          </section>

          <section className="pulse-card">
            <header>
              <h2>Needs attention</h2>
              <span>{attention.length || "Clear"}</span>
            </header>
            {attention.length === 0 ? (
              <p className="pulse-empty">
                <Icon name="check" size={13} />
                Every project is clear. Start a thread when you are ready.
              </p>
            ) : (
              <div className="pulse-attention">
                {attention.map((item) => (
                  <button
                    key={`${item.project.path}:${item.label}`}
                    type="button"
                    onClick={() => {
                      // A missing folder cannot be opened; send the user to the
                      // missing list where it can be relocated or removed.
                      if (!item.project.available) {
                        document
                          .querySelector("[data-missing-projects]")
                          ?.scrollIntoView({ block: "center", behavior: "smooth" });
                        return;
                      }
                      void openProject(item.project, item.icon === "eye" ? "review" : "chat");
                    }}
                    disabled={Boolean(switching)}
                  >
                    <span className={`pulse-attention-icon is-${item.tone}`}>
                      <Icon name={item.icon} size={12} />
                    </span>
                    <span>
                      <strong>{item.label}</strong>
                      <small>{item.detail}</small>
                    </span>
                    <Icon name="chevR" size={11} />
                  </button>
                ))}
              </div>
            )}
          </section>

          <section className="pulse-card is-quiet">
            <h2>Local by design</h2>
            <p>
              Bark reads boards, git, and agent files directly on this Mac. No project
              data leaves the machine.
            </p>
            {!desktop && (
              <p className="pulse-browser-note">
                Recent projects appear here in the Bark Mac app.
              </p>
            )}
          </section>
        </aside>

        <section className="projects-list" aria-label="All projects">
          {missing.length > 0 && (
            <section className="projects-missing" data-missing-projects aria-label="Missing folders">
              <header>
                <h2>
                  <Icon name="warn" size={13} />
                  Missing folders
                  <span>{missing.length}</span>
                </h2>
                <p>
                  These folders are no longer on disk. Point them at a new location, or
                  remove them from Bark.
                </p>
              </header>
              <ul>
                {missing.map((project) => (
                  <li key={project.path}>
                    <span className={`project-avatar ${toneFor(project.path)}`}>{initials(project.name)}</span>
                    <div className="projects-missing-copy">
                      <strong>{project.name}</strong>
                      <small title={project.path}>{project.path}</small>
                    </div>
                    <button
                      type="button"
                      className="projects-quiet-button"
                      disabled={managing}
                      onClick={() => void locateProject(project)}
                    >
                      <Icon name="folderPlus" size={12} />
                      Locate folder…
                    </button>
                    <button
                      type="button"
                      className="projects-missing-remove"
                      disabled={managing}
                      onClick={() => setRemoveTarget(project)}
                    >
                      <Icon name="trash" size={12} />
                      Remove
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          )}

          <header className="projects-list-head">
            <div>
              <h2>{filter === "all" ? "All projects" : FILTERS.find((item) => item.id === filter)?.label}</h2>
              <p>
                {current
                  ? `Current: ${current.name}`
                  : "Choose a project to open its board, threads, and agents."}
              </p>
            </div>
            <span>{filtered.length}</span>
          </header>

          {loading ? (            <div className="projects-grid" aria-busy="true">
              {[0, 1, 2, 3].map((index) => (
                <div key={index} className="project-card is-skeleton">
                  <div className="project-avatar" />
                  <div className="project-skeleton-lines">
                    <span />
                    <span />
                    <span />
                  </div>
                </div>
              ))}
            </div>
          ) : filtered.length === 0 ? (
            <div className="projects-empty">
              <span className="projects-empty-icon"><Icon name="grid" size={20} /></span>
              <h3>{live.length === 0 && missing.length === 0 ? "No projects yet" : "No matching projects"}</h3>
              <p>
                {live.length === 0 && missing.length === 0
                  ? "Open a folder with a .board/ or .git/ directory to get started."
                  : "Try a different search or filter."}
              </p>
              {live.length === 0 && missing.length === 0 ? (
                <button type="button" className="bark-primary" onClick={onOpenFolder}>
                  <Icon name="plus" size={13} />
                  Add project
                </button>
              ) : (
                <button type="button" className="bark-button" onClick={() => { setQuery(""); setFilter("all"); }}>
                  Clear filters
                </button>
              )}
            </div>
          ) : (
            <div className={`projects-grid ${view === "list" ? "is-list" : ""}`}>
              {filtered.map((project) => {
                const status = statusFor(project);
                const review = reviewCount(project);
                const open = openCount(project);
                const activeBoard = project.boards.find((board) => board.name === project.active_board) || project.boards[0];
                return (
                  <div key={project.path} className="project-card-wrap">
                    <button
                      type="button"
                      data-testid={`project-card-${project.name}`}
                      className={`project-card ${project.current ? "is-current" : ""} ${!project.available ? "is-missing" : ""}`}
                      onClick={() => openProject(project)}
                      disabled={switching === project.path}
                    >
                      <div className="project-card-head">
                        <span className={`project-avatar ${toneFor(project.path)}`}>{initials(project.name)}</span>
                        <span className="project-card-title">
                          <strong>{project.name}</strong>
                          <small title={project.path}>{compactPath(project.path)}</small>
                        </span>
                        <span className={`project-status is-${status.tone}`}>{status.label}</span>
                      </div>

                      <div className="project-card-git">
                        <Icon name="branch" size={11} />
                        <span>{project.git?.branch || "No git repository"}</span>
                        {project.git && (
                          <>
                            <span className="project-dot">·</span>
                            <span className={project.git.clean ? "is-clean" : "is-dirty"}>
                              {project.git.clean ? "Clean" : `${project.git.changes} changed`}
                            </span>
                          </>
                        )}
                      </div>

                      <p className="project-card-commit">
                        {project.git?.last_commit || "No commits yet"}
                      </p>

                      <div className="project-card-metrics">
                        <span><strong>{open}</strong> open</span>
                        <span className={review > 0 ? "is-review" : ""}><strong>{review}</strong> review</span>
                        <span><strong>{project.agents}</strong> agents</span>
                      </div>

                      <div className="project-card-foot">
                        <span>
                          {activeBoard
                            ? `${activeBoard.name} · ${activeBoard.cards} cards`
                            : project.board_files > 0
                              ? `${project.board_files} board file${project.board_files === 1 ? "" : "s"} · unreadable`
                              : "No board"}
                          {project.boards.length > 1 ? ` · ${project.boards.length} boards` : ""}
                        </span>
                        <span>{relativeEpoch(project.last_active)}</span>
                      </div>

                      {project.current && <span className="project-current-mark">Current</span>}
                    </button>

                    <button
                      type="button"
                      className={`project-card-manage ${menuFor === project.path ? "is-open" : ""}`}
                      aria-label={`Manage ${project.name}`}
                      aria-haspopup="menu"
                      aria-expanded={menuFor === project.path}
                      onClick={(event) => {
                        menuTriggerRef.current = event.currentTarget;
                        setMenuFor(menuFor === project.path ? null : project.path);
                      }}
                    >
                      <Icon name="dots" size={14} />
                    </button>

                    {menuFor === project.path && (
                      <ActionMenu
                        className="project-card-menu"
                        label={`Manage ${project.name}`}
                        onClose={() => setMenuFor(null)}
                        triggerRef={menuTriggerRef}
                      >
                        <button
                          type="button"
                          role="menuitem"
                          tabIndex={-1}
                          disabled={!project.available}
                          onClick={() => { setMenuFor(null); void openProject(project); }}
                        >
                          <Icon name="play" size={13} />
                          Open project
                        </button>
                        <button type="button" role="menuitem" tabIndex={-1} onClick={() => startRename(project)}>
                          <Icon name="pencil" size={13} />
                          Rename…
                        </button>
                        {!project.available && (
                          <button type="button" role="menuitem" tabIndex={-1} onClick={() => void locateProject(project)}>
                            <Icon name="folderPlus" size={13} />
                            Locate folder…
                          </button>
                        )}
                        <button type="button" role="menuitem" tabIndex={-1} onClick={() => void revealInFinder(project)}>
                          <Icon name="folder" size={13} />
                          Show in Finder
                        </button>
                        <button type="button" role="menuitem" tabIndex={-1} onClick={() => void openProjectTerminal(project)}>
                          <Icon name="terminal" size={13} />
                          Open terminal
                        </button>
                        <div className="project-menu-sep" role="separator" />
                        <button
                          type="button"
                          role="menuitem"
                          tabIndex={-1}
                          className="is-danger"
                          disabled={project.current || managing}
                          title={project.current ? "Switch to another project before removing this one" : undefined}
                          onClick={() => { setMenuFor(null); setRemoveTarget(project); }}
                        >
                          <Icon name="trash" size={13} />
                          Remove project…
                        </button>
                      </ActionMenu>
                    )}
                  </div>
                );
              })}
            </div>
          )}

          {desktop && (live.length > 0 || missing.length > 0) && (
            <p className="projects-footnote">
              Showing {live.length} local project{live.length === 1 ? "" : "s"} Bark has opened.
              Use <button type="button" onClick={() => void revealProject(currentRoot)}>Reveal current folder</button> in Finder.
            </p>
          )}
        </section>
      </div>

      {renameTarget && (
        <AccessibleDialog label={`Rename ${renameTarget.name}`} onClose={() => setRenameTarget(null)}>
          <div className="project-dialog">
            <h2>Rename project</h2>
            <p>
              Bark only changes the label it shows for this folder. The folder and its
              repository keep their real names.
            </p>
            <form
              onSubmit={(event) => {
                event.preventDefault();
                void submitRename();
              }}
            >
              <label htmlFor="project-rename-input">Display name</label>
              <input
                id="project-rename-input"
                autoFocus
                value={renameValue}
                onChange={(event) => setRenameValue(event.target.value)}
                placeholder={renameTarget.name}
              />
              <div className="project-dialog-actions">
                <button type="button" className="bark-button" onClick={() => setRenameTarget(null)}>
                  Cancel
                </button>
                <button
                  type="submit"
                  className="bark-primary"
                  disabled={managing || !renameValue.trim() || renameValue.trim() === renameTarget.name}
                >
                  {managing ? "Saving…" : "Rename"}
                </button>
              </div>
            </form>
          </div>
        </AccessibleDialog>
      )}

      {removeTarget && (
        <AccessibleDialog label={`Remove ${removeTarget.name}`} onClose={() => setRemoveTarget(null)}>
          <div className="project-dialog">
            <h2>Remove {removeTarget.name}?</h2>
            <p>
              {removeTarget.available
                ? "Bark forgets this project: it leaves the project list, the project picker, and cross-project review. The folder and everything in it stay exactly where they are on disk."
                : "This folder is no longer on disk, so removing it only cleans up Bark's project list, picker, and cross-project review. Nothing else is touched."}
            </p>
            <p className="project-dialog-path">{removeTarget.path}</p>
            <div className="project-dialog-actions">
              <button type="button" className="bark-button" onClick={() => setRemoveTarget(null)}>
                Keep project
              </button>
              <button
                type="button"
                className="bark-danger"
                disabled={managing}
                onClick={() => void submitRemove()}
              >
                {managing ? "Removing…" : "Remove project"}
              </button>
            </div>
          </div>
        </AccessibleDialog>
      )}
    </div>
  );
}
