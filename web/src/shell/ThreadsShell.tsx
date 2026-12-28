import React, { useCallback, useEffect, useRef, useState } from "react";
import type { ThreadDetail, ThreadEvent, Card, ProjectSnapshot } from "../lib/types";
import { navigate, updateRouteState, useRouteState } from "../lib/hashnav";
import { readLocal, writeLocal, storageScope } from "../lib/drafts";
import { takeHandoff } from "../lib/handoff";
import { ThreadPane } from "../threads/ThreadPane";
import { InspectorPane } from "./InspectorPane";
import { UniversalComposer } from "./UniversalComposer";
import { PaneResizeHandle } from "../components/PaneResizeHandle";
import { ThreadActionsMenu, type ThreadActionTarget } from "./ThreadActionsMenu";
import { SurfacesPanel } from "./SurfacesPanel";
import { WorkingTreeDiffView } from "./WorkingTreeDiffView";
import { ThreadList } from "./ThreadList";
import { PANEL_TO_TAB, TAB_TO_PANEL, type WorkbenchTab } from "../lib/workbench";

interface ThreadsShellProps {
  boardName: string | null;
  projectRoot?: string;
  projectName?: string | null;
  project?: ProjectSnapshot | null;
  projectReady?: boolean;
  onOpenProject?: () => void;
  boards?: string[];
  onSwitchBoard?: (name: string) => void;
  onOpenCardForm?: (card: Card) => void;
  onOpenPalette?: () => void;
  onCustomize?: () => void;
  onConsumeSeed?: () => void;
  surfacesOpen: boolean;
  onToggleSurfaces: () => void;
  listOpen?: boolean;
  onCloseList?: () => void;
  listCollapsed?: boolean;
  seed?: {
    text: string;
    nonce: number;
    mode?: "chat" | "plan_first" | "plan_and_run";
    scratch?: boolean;
  } | null;
}

const EMPTY_EVENTS: ThreadEvent[] = [];

export function ThreadsShell({ boardName, projectRoot = "current-project", projectName, project, projectReady = true, onOpenProject, seed, onConsumeSeed, surfacesOpen, onToggleSurfaces, listOpen = false, onCloseList, listCollapsed = false }: ThreadsShellProps) {
  const location = useRouteState();
  const selectedId = location.thread || null;
  const scope = storageScope(projectRoot, boardName);
  const [activeThread, setActiveThread] = useState<ThreadDetail | null>(null);
  const [threadRevision, setThreadRevision] = useState(0);
  const [threadMenu, setThreadMenu] = useState<{ target: ThreadActionTarget; x: number; y: number } | null>(null);
  const [width, setWidth] = useState(() => Math.min(560, Math.max(360, Number(readLocal("bark:inspector-width")) || 420)));
  const [sidebarWidth, setSidebarWidth] = useState(() => {
    const saved = Number(readLocal("bark:sidebar-width")) || Number(readLocal("bark:thread-list-width"));
    return Math.min(580, Math.max(240, saved || 340));
  });
  const [available, setAvailable] = useState(() => window.innerWidth - 340);
  const [terminalDrawerOpen, setTerminalDrawerOpen] = useState(false);
  const [switchingProject, setSwitchingProject] = useState<string | null>(null);
  const toggleTerminalDrawer = useCallback(() => setTerminalDrawerOpen((prev) => !prev), []);

  useEffect(() => {
    const onStart = (event: Event) =>
      setSwitchingProject((event as CustomEvent<string>).detail || "another project");
    const onDone = () => setSwitchingProject(null);
    window.addEventListener("bark-project-switching", onStart);
    window.addEventListener("bark-project-switch-done", onDone);
    return () => {
      window.removeEventListener("bark-project-switching", onStart);
      window.removeEventListener("bark-project-switch-done", onDone);
    };
  }, []);

  useEffect(() => {
    const handleToggle = () => setTerminalDrawerOpen((prev) => !prev);
    window.addEventListener("bark-toggle-terminal-drawer", handleToggle);
    return () => window.removeEventListener("bark-toggle-terminal-drawer", handleToggle);
  }, []);

  const container = useRef<HTMLDivElement>(null);
  const workingTreeOpen = location.panel === "working";
  const showWorkbench = Boolean(location.panel && selectedId && !workingTreeOpen);
  const focused = (showWorkbench || workingTreeOpen) && available < width + 600;
  const activeTab: WorkbenchTab | undefined = location.panel ? PANEL_TO_TAB[location.panel] : undefined;
  useEffect(() => { setActiveThread(null); }, [selectedId]);
  useEffect(() => {
    const onUpdated = (event: Event) => {
      if ((event as CustomEvent<string>).detail === selectedId) {
        setThreadRevision((revision) => revision + 1);
      }
    };
    window.addEventListener("bark-thread-updated", onUpdated);
    return () => window.removeEventListener("bark-thread-updated", onUpdated);
  }, [selectedId]);
  useEffect(() => {
    if (!container.current || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => setAvailable(entry.contentRect.width));
    observer.observe(container.current);
    return () => observer.disconnect();
  }, []);
  const openPanel = useCallback((panel: WorkbenchTab) => updateRouteState({ panel: TAB_TO_PANEL[panel] }), []);
  useEffect(() => {
    const handleOpenBrowser = () => {
      if (!surfacesOpen) {
        onToggleSurfaces();
      }
      updateRouteState({ panel: "browser" });
    };
    window.addEventListener("bark-open-browser", handleOpenBrowser);
    return () => window.removeEventListener("bark-open-browser", handleOpenBrowser);
  }, [surfacesOpen, onToggleSurfaces]);

  // Top-right "Show changes" opens the project working-tree diff in the
  // surfaces panel. It is project-scoped, so it works with or without a thread.
  useEffect(() => {
    const handleOpenWorkingChanges = () => {
      if (!surfacesOpen) {
        onToggleSurfaces();
      }
      updateRouteState({ panel: "working" });
    };
    window.addEventListener("bark-show-working-changes", handleOpenWorkingChanges);
    return () => window.removeEventListener("bark-show-working-changes", handleOpenWorkingChanges);
  }, [surfacesOpen, onToggleSurfaces]);

  useEffect(() => {
    const openThread = (event: Event) => {
      const id = (event as CustomEvent<string>).detail;
      if (id) navigate("chat", { thread: id, board: boardName || undefined });
    };
    window.addEventListener("bark-open-thread", openThread);
    try {
      const queued = window.sessionStorage.getItem("bark:thread");
      if (queued) { window.sessionStorage.removeItem("bark:thread"); navigate("chat", { thread: queued, board: boardName || undefined }); }
    } catch { /* storage is optional */ }
    return () => window.removeEventListener("bark-open-thread", openThread);
  }, [boardName]);

  // Fallback for the cross-project click: the landing hash normally carries
  // the selection, but a cookie survives even if the hash is stripped by the
  // webview navigation. It is one-shot, so a reload never replays it.
  useEffect(() => {
    if (selectedId || !projectReady) return;
    const handedOff = takeHandoff("thread");
    if (handedOff) navigate("chat", { thread: handedOff, board: boardName || undefined });
  }, [selectedId, projectReady, boardName]);

  // A new thread started in another project is deferred across the sidecar
  // switch. Once the target project is open, create it there and jump in.
  useEffect(() => {
    if (!projectReady) return;
    // A project switch moves the webview to a new sidecar origin, where
    // sessionStorage is empty. The hash is the reliable handoff channel.
    let raw: string | null = location.pending ?? null;
    try {
      if (raw) {
        updateRouteState({ pending: undefined }, true);
      } else {
        raw = window.sessionStorage.getItem("bark:pending-thread");
        if (raw) window.sessionStorage.removeItem("bark:pending-thread");
        if (!raw) raw = takeHandoff("pending");
      }
    } catch { /* storage is optional */ }
    if (!raw) return;
    let cancelled = false;
    void (async () => {
      try {
        const payload = JSON.parse(raw) as {
          text?: string;
          backend?: string;
          model?: string;
          mode?: string;
          workspaceStrategy?: "root" | "worktree" | "scratch";
        };
        if (!payload?.text?.trim()) return;
        const { createThread, startThreadBuild, startThreadChat } = await import("../lib/api");
        const result = await createThread({
          text: payload.text,
          kind: "feature",
          backend: payload.backend,
          model: payload.model,
          mode: payload.mode || "plan_first",
          workspace_strategy:
            payload.workspaceStrategy && payload.workspaceStrategy !== "root"
              ? payload.workspaceStrategy
              : undefined,
        });
        if (cancelled || !result?.thread_id) return;
        if (payload.mode === "build") {
          await startThreadBuild(result.thread_id, {
            provider: payload.backend === "claude" ? "claude-code" : payload.backend,
            model: payload.model,
            role: "builder",
            prompt: payload.text,
            board: boardName || undefined,
          });
        }
        if (payload.mode === "chat") {
          await startThreadChat(result.thread_id, {
            text: payload.text,
            provider:
              payload.backend === "claude" ? "claude-code" : payload.backend || "opencode",
            model: payload.model || "",
            board: boardName || undefined,
            skip_user_event: true,
          });
        }
        window.dispatchEvent(new Event("bark-threads-changed"));
        navigate("chat", { thread: result.thread_id, board: boardName || undefined });
      } catch {
        /* The draft is still saved; the user can resend it. */
      }
    })();
    return () => { cancelled = true; };
  }, [projectReady, boardName, location.pending]);
  const created = useCallback((id: string) => {
    onConsumeSeed?.(); navigate("chat", { thread: id, board: boardName || undefined });
  }, [onConsumeSeed, boardName]);
  const handleSidebarWidthChange = useCallback((next: number) => {
    setSidebarWidth(next);
    writeLocal("bark:sidebar-width", String(next));
    writeLocal("bark:thread-list-width", String(next));
  }, []);
  const handleInspectorWidthChange = useCallback((next: number) => {
    setWidth(next);
    writeLocal("bark:inspector-width", String(next));
  }, []);
  const handleInspectorBack = useCallback(() => {
    updateRouteState({ panel: undefined, file: undefined });
  }, []);
  const handleToggleFocus = useCallback(() => {
    const nextWidth = focused ? 420 : Math.max(width, Math.min(available - 60, 800));
    setWidth(nextWidth);
    writeLocal("bark:inspector-width", String(nextWidth));
  }, [focused, width, available]);
  const handleReview = useCallback(() => {
    if (!surfacesOpen) onToggleSurfaces();
    updateRouteState({ panel: "changes" });
  }, [surfacesOpen, onToggleSurfaces]);
  const handleRefreshInbox = useCallback(() => {
    window.dispatchEvent(new Event("bark-threads-changed"));
  }, []);
  const handleThreadMenu = useCallback((target: ThreadActionTarget, x: number, y: number) => {
    setThreadMenu({ target, x, y });
  }, []);
  const handleCloseWorkingTree = useCallback(() => {
    updateRouteState({ panel: undefined });
    if (surfacesOpen) onToggleSurfaces();
  }, [surfacesOpen, onToggleSurfaces]);
  return <div ref={container} className={`threads-shell ${focused ? "artifact-focused" : ""}`}>
    {listOpen && <button className="thread-list-scrim" aria-label="Close threads" onClick={onCloseList} />}
    <ThreadList
      boardName={boardName}
      projectRoot={projectRoot}
      projectName={projectName}
      open={listOpen}
      onClose={onCloseList}
      collapsed={listCollapsed}
      width={sidebarWidth}
      onWidthChange={handleSidebarWidthChange}
    />
    <div className="thread-document" hidden={focused}>
      {selectedId ? <ThreadPane key={`${scope}:${selectedId}:${threadRevision}`} threadId={selectedId} boardName={boardName || undefined} scope={scope} project={project}
        inspectorOpen={surfacesOpen} onThreadChange={setActiveThread}
        terminalDrawerOpen={terminalDrawerOpen} onToggleTerminalDrawer={toggleTerminalDrawer}
        onOpenInspector={onToggleSurfaces} onReview={handleReview}
        onRefreshInbox={handleRefreshInbox}
        onThreadMenu={handleThreadMenu} /> : <UniversalComposer
          key={`${scope}:${seed?.nonce || "new"}`} isOpen inline scope={scope} boardName={boardName || undefined}
          projectName={projectName || project?.name || null} projectRoot={project?.root || projectRoot}
          projectBranch={project?.git?.branch || null}
          projectReady={projectReady} onOpenProject={onOpenProject}
          initialScratch={seed?.scratch}
          initialText={seed?.text} initialMode={seed?.mode} onClose={() => {}} onCreated={created} />}
    </div>
    {surfacesOpen && (selectedId || workingTreeOpen) && <div className={`surfaces-frame ${focused ? "is-focused" : ""}`} style={focused ? undefined : { width }}>
      {!focused && <PaneResizeHandle label="Inspector width" width={width} min={320} max={620} reverse onChange={handleInspectorWidthChange} />}
      {workingTreeOpen ? (
        <WorkingTreeDiffView
          onClose={handleCloseWorkingTree}
        />
      ) : showWorkbench ? (
        <InspectorPane
          card={activeThread?.card}
          events={activeThread?.events ?? EMPTY_EVENTS}
          threadId={selectedId || undefined}
          project={project}
          boardName={boardName || project?.active_board || null}
          onBack={handleInspectorBack}
          onClose={onToggleSurfaces}
        />
      ) : (
        <SurfacesPanel
          boardName={boardName || project?.active_board || null}
          activePanel={activeTab}
          showThread={Boolean(selectedId)}
          thread={activeThread}
          threadId={selectedId || undefined}
          project={project}
          terminalDrawerOpen={terminalDrawerOpen}
          onToggleTerminalDrawer={toggleTerminalDrawer}
          isFocused={focused}
          onToggleFocus={handleToggleFocus}
          onSelectThread={openPanel}
          onClose={onToggleSurfaces}
        />
      )}
    </div>}
    {threadMenu && <ThreadActionsMenu
      target={threadMenu.target}
      boardName={boardName}
      position={{ x: threadMenu.x, y: threadMenu.y }}
      onClose={() => setThreadMenu(null)}
      onChanged={() => {
        window.dispatchEvent(new Event("bark-threads-changed"));
        setThreadRevision((revision) => revision + 1);
      }}
      onForked={(threadId) => {
        window.dispatchEvent(new Event("bark-threads-changed"));
        setThreadMenu(null);
        navigate("chat", { board: boardName || undefined, thread: threadId });
      }}
      onDeleted={() => {
        window.dispatchEvent(new Event("bark-threads-changed"));
        setThreadMenu(null);
        navigate("chat", { board: boardName || undefined, draft: "1" });
      }}
    />}
    {switchingProject && (
      <div className="thread-switch-overlay" role="status">
        Opening {switchingProject}…
      </div>
    )}
  </div>;
}
