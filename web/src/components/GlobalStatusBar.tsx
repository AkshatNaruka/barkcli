import React, { useEffect, useState } from "react";
import { Icon } from "./Icon";
import { ping, fetchWorktrees, connectWs } from "../lib/api";
import type { ProjectSnapshot } from "../lib/types";

interface GlobalStatusBarProps {
  project?: ProjectSnapshot | null;
  boardName?: string | null;
}

const POLL_INTERVAL_MS = 20_000;
const EVENT_DEBOUNCE_MS = 400;
const WORKTREE_COOLDOWN_MS = 2_000;

export function GlobalStatusBar({ project }: GlobalStatusBarProps) {
  const [latency, setLatency] = useState<number | null>(null);
  const [worktreesCount, setWorktreesCount] = useState<number>(0);
  const [gateCommand, setGateCommand] = useState<string>(project?.verification_command || "gate");

  const port = typeof window !== "undefined" && window.location.port ? window.location.port : "4321";

  useEffect(() => {
    let cancelled = false;
    let pingInFlight = false;
    let worktreesInFlight = false;
    let lastWorktreeFetchAt = 0;
    let eventTimer: number | null = null;

    const isHidden = () => typeof document !== "undefined" && document.hidden;

    const clearEventTimer = () => {
      if (eventTimer != null) {
        window.clearTimeout(eventTimer);
        eventTimer = null;
      }
    };

    const refreshPing = async () => {
      if (cancelled || isHidden() || pingInFlight) return;
      pingInFlight = true;
      const start = performance.now();
      try {
        await ping();
        if (!cancelled) {
          const delta = Math.round(performance.now() - start);
          setLatency(Math.max(1, delta));
        }
      } catch {
        if (!cancelled) setLatency(null);
      } finally {
        pingInFlight = false;
      }
    };

    const refreshWorktrees = async () => {
      if (cancelled || isHidden() || worktreesInFlight) return;
      worktreesInFlight = true;
      lastWorktreeFetchAt = Date.now();
      try {
        const wts = await fetchWorktrees();
        if (!cancelled && Array.isArray(wts)) {
          setWorktreesCount(Math.max(0, wts.length));
        }
      } catch {
        // preserve current
      } finally {
        worktreesInFlight = false;
      }
    };

    const refreshAll = () => {
      if (cancelled || isHidden()) return;
      void refreshPing();
      void refreshWorktrees();
    };

    const scheduleEventWorktreeRefresh = () => {
      if (cancelled || isHidden()) return;
      clearEventTimer();
      const elapsed = Date.now() - lastWorktreeFetchAt;
      const cooldownRemaining = Math.max(0, WORKTREE_COOLDOWN_MS - elapsed);
      const delay = Math.max(EVENT_DEBOUNCE_MS, cooldownRemaining);
      eventTimer = window.setTimeout(() => {
        eventTimer = null;
        void refreshWorktrees();
      }, delay);
    };

    const onVisibilityChange = () => {
      if (isHidden()) {
        clearEventTimer();
        return;
      }
      clearEventTimer();
      refreshAll();
    };

    refreshAll();
    const interval = window.setInterval(refreshAll, POLL_INTERVAL_MS);
    const cleanupWs = connectWs(scheduleEventWorktreeRefresh);
    window.addEventListener("bark-threads-changed", scheduleEventWorktreeRefresh);
    document.addEventListener("visibilitychange", onVisibilityChange);

    return () => {
      cancelled = true;
      window.clearInterval(interval);
      clearEventTimer();
      cleanupWs();
      window.removeEventListener("bark-threads-changed", scheduleEventWorktreeRefresh);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, []);

  useEffect(() => {
    if (project?.verification_command) setGateCommand(project.verification_command);
  }, [project]);

  const online = latency != null;

  return (
    <footer className="global-status-bar vscode-statusbar" aria-label="System status" role="status">
      <div className="vscode-statusbar-left">
        <span className="vscode-statusbar-segment vscode-statusbar-remote" title={online ? `Local daemon :${port} (${latency}ms)` : "Local daemon offline"}>
          <span className={`vscode-statusbar-dot ${online ? "is-ok" : "is-offline"}`} aria-hidden="true" />
          <Icon name="terminal" size={12} />
          <span className="sr-only">{`daemon: :${port}`}</span>
        </span>
        {worktreesCount > 0 ? (
          <span className="vscode-statusbar-segment" title={`${worktreesCount} worktree${worktreesCount === 1 ? "" : "s"}`}>
            <Icon name="layers" size={12} />
            <span>{worktreesCount}</span>
            <span className="sr-only">{`Worktrees: ${worktreesCount} active`}</span>
          </span>
        ) : null}
      </div>
      <div className="vscode-statusbar-right">
        <span className="vscode-statusbar-segment" title={`Acceptance gate command: ${gateCommand}`}>
          <Icon name="check" size={12} />
          <span className="vscode-statusbar-truncate">{gateCommand}</span>
          <span className="sr-only">{`Acceptance gate: passing (${gateCommand})`}</span>
        </span>
        <span className="vscode-statusbar-segment vscode-statusbar-muted" title={online ? `Connected ${latency}ms` : "Offline"}>
          {online ? `${latency}ms` : "offline"}
        </span>
      </div>
    </footer>
  );
}
