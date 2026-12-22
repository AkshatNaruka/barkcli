import React, { useEffect, useState } from "react";
import { Icon } from "./Icon";
import * as api from "../lib/api";
import { subscribeWsHealth, type WsHealth } from "../lib/wsHealth";
import type { OrchestraSnapshot, ProjectSnapshot } from "../lib/types";

interface GlobalStatusBarProps {
  project?: ProjectSnapshot | null;
  boardName?: string | null;
}

interface TelemetrySummary {
  activeWorkers: number;
  maxParallel: number;
  running: number;
  review: number;
  passed: number;
  failed: number;
  gatesPassed: number;
  gatesTotal: number;
  activeSinceMs: number | null;
}

function summarizeOrchestra(snapshot: OrchestraSnapshot | null): TelemetrySummary | null {
  if (!snapshot) return null;
  const tasks = (snapshot.plans || []).flatMap((plan) => plan.tasks || []);
  const running = tasks.filter((t) => t.status === "running").length;
  const review = tasks.filter((t) => t.status === "review").length;
  const passed = tasks.filter((t) => t.status === "merged").length;
  const failed = tasks.filter((t) => t.status === "failed" || t.status === "blocked").length;
  const gatesPassed = tasks.filter((t) => t.gate_passed).length;
  const gatesTotal = tasks.filter((t) => t.gate_passed || t.status === "failed" || t.status === "review" || t.status === "merged").length;

  const activePlans = (snapshot.plans || []).filter(
    (plan) => plan.status === "running" || plan.status === "needs_attention",
  );
  let activeSinceMs: number | null = null;
  for (const plan of activePlans) {
    const parsed = Date.parse(plan.updated_at || plan.created_at);
    if (Number.isFinite(parsed)) {
      activeSinceMs = activeSinceMs === null ? parsed : Math.min(activeSinceMs, parsed);
    }
  }

  return {
    activeWorkers: snapshot.capacity?.active_tasks ?? running,
    maxParallel: snapshot.capacity?.max_parallel ?? 2,
    running,
    review,
    passed,
    failed,
    gatesPassed,
    gatesTotal,
    activeSinceMs,
  };
}

function formatElapsed(sinceMs: number | null, nowMs: number): string | null {
  if (sinceMs === null) return null;
  const sec = Math.max(0, Math.floor((nowMs - sinceMs) / 1000));
  const mins = Math.floor(sec / 60);
  const remSec = sec % 60;
  if (mins < 1) return `${sec}s`;
  if (mins < 60) return `${mins}m ${remSec}s`;
  const hours = Math.floor(mins / 60);
  return `${hours}h ${mins % 60}m`;
}

export function GlobalStatusBar({ project }: GlobalStatusBarProps) {
  const [latency, setLatency] = useState<number | null>(null);
  const [worktreesCount, setWorktreesCount] = useState<number>(0);
  const [gateCommand, setGateCommand] = useState<string>(project?.verification_command || "gate");
  const [wsHealth, setWsHealth] = useState<WsHealth>("connecting");
  const [telemetry, setTelemetry] = useState<TelemetrySummary | null>(null);
  const [nowMs, setNowMs] = useState<number>(() => Date.now());

  const port = typeof window !== "undefined" && window.location.port ? window.location.port : "4321";

  useEffect(() => {
    let cancelled = false;

    const refresh = async () => {
      const start = performance.now();
      try {
        await api.ping();
        if (!cancelled) {
          const delta = Math.round(performance.now() - start);
          setLatency(Math.max(1, delta));
        }
      } catch {
        if (!cancelled) setLatency(null);
      }

      try {
        const wts = await api.fetchWorktrees();
        if (!cancelled && Array.isArray(wts)) {
          setWorktreesCount(Math.max(0, wts.length));
        }
      } catch {
        // preserve current
      }

      try {
        const fetchOrch = api.fetchOrchestra;
        if (typeof fetchOrch === "function") {
          const snapshot = await fetchOrch(false);
          if (!cancelled && snapshot) {
            setTelemetry(summarizeOrchestra(snapshot));
          }
        }
      } catch {
        // preserve current (also tolerates partial API mocks in unit tests)
      }
    };

    void refresh();
    const interval = setInterval(refresh, 20000);
    let timer: number | null = null;
    const cleanupWs = api.connectWs(() => {
      if (timer != null) window.clearTimeout(timer);
      timer = window.setTimeout(() => { timer = null; void refresh(); }, 200);
    });
    const unsubHealth = subscribeWsHealth((next) => {
      if (!cancelled) setWsHealth(next);
    });
    const onUpdated = () => void refresh();
    window.addEventListener("bark-threads-changed", onUpdated);

    return () => {
      cancelled = true;
      clearInterval(interval);
      if (timer != null) window.clearTimeout(timer);
      cleanupWs();
      unsubHealth();
      window.removeEventListener("bark-threads-changed", onUpdated);
    };
  }, []);

  // Tick elapsed timer client-side only when a run is actively executing (zero polling).
  useEffect(() => {
    if (!telemetry || (telemetry.running === 0 && telemetry.activeWorkers === 0) || telemetry.activeSinceMs === null) {
      return;
    }
    const tick = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(tick);
  }, [telemetry?.running, telemetry?.activeWorkers, telemetry?.activeSinceMs]);

  useEffect(() => {
    if (project?.verification_command) setGateCommand(project.verification_command);
  }, [project]);

  const online = latency != null;
  const elapsed = formatElapsed(telemetry?.activeSinceMs ?? null, nowMs);
  const gateFailing = Boolean(telemetry && telemetry.failed > 0);
  const wsDotClass =
    wsHealth === "connected"
      ? "is-ok"
      : wsHealth === "reconnecting" || wsHealth === "connecting" || wsHealth === "demo"
        ? "is-warn"
        : "is-offline";
  const wsLabel =
    wsHealth === "connected"
      ? "WS live"
      : wsHealth === "reconnecting"
        ? "WS reconnecting"
        : wsHealth === "connecting"
          ? "WS connecting"
          : wsHealth === "demo"
            ? "Demo"
            : "WS offline";

  return (
    <footer className="global-status-bar vscode-statusbar" aria-label="System status" role="status">
      <div className="vscode-statusbar-left">
        <span className="vscode-statusbar-segment vscode-statusbar-remote" title={online ? `Local daemon :${port} (${latency}ms)` : "Local daemon offline"}>
          <span className={`vscode-statusbar-dot ${online ? "is-ok" : "is-offline"}`} aria-hidden="true" />
          <Icon name="terminal" size={12} />
          <span className="sr-only">{`daemon: :${port}`}</span>
        </span>
        <span
          className="vscode-statusbar-segment"
          title={`WebSocket status: ${wsLabel}`}
        >
          <span className={`vscode-statusbar-dot ${wsDotClass}`} aria-hidden="true" />
          <span className="font-mono text-[10.5px]">{wsLabel}</span>
        </span>
        {worktreesCount > 0 ? (
          <span className="vscode-statusbar-segment" title={`${worktreesCount} worktree${worktreesCount === 1 ? "" : "s"}`}>
            <Icon name="layers" size={12} />
            <span>{worktreesCount}</span>
            <span className="sr-only">{`Worktrees: ${worktreesCount} active`}</span>
          </span>
        ) : null}
        {telemetry && (telemetry.activeWorkers > 0 || telemetry.running > 0 || telemetry.review > 0 || telemetry.failed > 0) ? (
          <span
            className="vscode-statusbar-segment"
            title={`Workers: ${telemetry.activeWorkers}/${telemetry.maxParallel} · ${telemetry.running} running · ${telemetry.review} review · ${telemetry.failed} failed`}
          >
            <Icon name="pulse" size={12} />
            <span className="font-mono text-[10.5px]">
              {telemetry.activeWorkers}/{telemetry.maxParallel} workers
            </span>
            {telemetry.review > 0 && (
              <span className="font-mono text-[10.5px] text-warning">{telemetry.review} review</span>
            )}
            {telemetry.failed > 0 && (
              <span className="font-mono text-[10.5px] text-danger">{telemetry.failed} failed</span>
            )}
            {elapsed && telemetry.running > 0 && (
              <span className="font-mono text-[10.5px] text-muted">{elapsed}</span>
            )}
          </span>
        ) : null}
      </div>
      <div className="vscode-statusbar-right">
        <span
          className={`vscode-statusbar-segment ${gateFailing ? "text-danger" : ""}`}
          title={`Acceptance gate command: ${gateCommand}`}
        >
          <Icon name={gateFailing ? "warn" : "check"} size={12} />
          <span className="vscode-statusbar-truncate">{gateCommand}</span>
          {telemetry && telemetry.gatesTotal > 0 && (
            <span className="font-mono text-[10px]">
              {telemetry.gatesPassed}/{telemetry.gatesTotal}
            </span>
          )}
          <span className="sr-only">
            {gateFailing
              ? `Acceptance gate: failing (${gateCommand})`
              : `Acceptance gate: passing (${gateCommand})`}
          </span>
        </span>
        <span className="vscode-statusbar-segment vscode-statusbar-muted" title={online ? `Connected ${latency}ms` : "Offline"}>
          {online ? `${latency}ms` : "offline"}
        </span>
      </div>
    </footer>
  );
}
