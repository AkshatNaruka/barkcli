import React, { useMemo, useRef, useState } from "react";
import type { RunTrace, TraceSpan, SpanPhase } from "../lib/types";

interface ExecutionTimelineProps {
  trace?: RunTrace | null;
  className?: string;
  onSpanSelect?: (span: TraceSpan) => void;
}

const LANES: Array<{ phase: SpanPhase; label: string; tone: string }> = [
  { phase: "input", label: "Input", tone: "bg-white/10 border-white/15" },
  { phase: "model", label: "Model", tone: "bg-accent/20 border-accent/35" },
  { phase: "tool", label: "Tools", tone: "bg-white/12 border-white/20" },
  { phase: "gate", label: "Gate", tone: "bg-success/20 border-success/35" },
];

function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(2)}s`;
}

function spanStatusBadge(status: TraceSpan["status"]): { label: string; cls: string } {
  if (status === "failed") {
    return { label: "Failed", cls: "border-danger/35 bg-danger-soft text-danger" };
  }
  if (status === "running") {
    return { label: "Running", cls: "border-accent/35 bg-accent-soft text-accent-text" };
  }
  return { label: "Passed", cls: "border-success/35 bg-success-soft text-success" };
}

export function ExecutionTimeline({ trace, className = "", onSpanSelect }: ExecutionTimelineProps) {
  const [selectedSpan, setSelectedSpan] = useState<TraceSpan | null>(null);
  const spanRefs = useRef<Map<string, HTMLButtonElement>>(new Map());

  const orderedSpans = useMemo(() => {
    if (!trace?.spans?.length) return [];
    const phaseOrder = new Map(LANES.map((lane, i) => [lane.phase, i]));
    return [...trace.spans].sort(
      (a, b) =>
        (phaseOrder.get(a.phase) ?? 99) - (phaseOrder.get(b.phase) ?? 99) ||
        a.start_ms - b.start_ms,
    );
  }, [trace]);

  if (!trace || trace.spans.length === 0 || trace.total_duration_ms === 0) return null;

  const total = Math.max(1, trace.total_duration_ms);
  const durationSec = (total / 1000).toFixed(1);
  const toolCount = trace.spans.filter((s) => s.phase === "tool").length;
  const failedCount = trace.spans.filter((s) => s.status === "failed").length;
  const gateSpans = trace.spans.filter((s) => s.phase === "gate");
  const gatePassed = gateSpans.length > 0 && gateSpans.every((s) => s.status === "success");

  const handleSpanSelect = (span: TraceSpan) => {
    setSelectedSpan(span);
    onSpanSelect?.(span);
  };

  const handleSpanKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>, span: TraceSpan) => {
    if (event.key === "Escape") {
      event.preventDefault();
      setSelectedSpan(null);
      return;
    }
    if (
      event.key !== "ArrowRight" &&
      event.key !== "ArrowLeft" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }
    if (orderedSpans.length === 0) return;
    const currentIdx = orderedSpans.findIndex((s) => s.id === span.id);
    if (currentIdx === -1) return;

    let nextIdx = currentIdx;
    if (event.key === "ArrowRight") nextIdx = (currentIdx + 1) % orderedSpans.length;
    else if (event.key === "ArrowLeft") nextIdx = (currentIdx - 1 + orderedSpans.length) % orderedSpans.length;
    else if (event.key === "Home") nextIdx = 0;
    else if (event.key === "End") nextIdx = orderedSpans.length - 1;

    event.preventDefault();
    const nextSpan = orderedSpans[nextIdx];
    if (nextSpan) {
      handleSpanSelect(nextSpan);
      spanRefs.current.get(nextSpan.id)?.focus();
    }
  };

  const badge = selectedSpan ? spanStatusBadge(selectedSpan.status) : null;

  return (
    <details className={`group rounded-lg border border-border/70 bg-surface/20 text-text ${className}`}>
      <summary className="flex min-h-[28px] cursor-pointer list-none items-center gap-2 px-2.5 py-1.5 text-[11px] text-muted [&::-webkit-details-marker]:hidden">
        <span className="text-[10px] text-muted transition-transform group-open:rotate-90" aria-hidden="true">▸</span>
        <span className="font-medium text-muted-strong">Execution trace</span>
        <span className="font-mono text-[10.5px]">{durationSec}s</span>
        <span className="text-muted">·</span>
        <span className="font-mono text-[10.5px]">{toolCount} {toolCount === 1 ? "call" : "calls"}</span>
        {failedCount > 0 ? (
          <span className="ml-auto rounded border border-danger/35 bg-danger-soft px-1.5 py-0.5 font-mono text-[10px] text-danger">
            {failedCount} failed
          </span>
        ) : gatePassed ? (
          <span className="ml-auto rounded border border-success/35 bg-success-soft px-1.5 py-0.5 font-mono text-[10px] text-success">
            gate passed
          </span>
        ) : null}
      </summary>

      <div className="space-y-1.5 border-t border-border/50 px-2.5 py-2" role="region" aria-label="Execution timeline lanes">
        {LANES.map((lane) => {
          const laneSpans = trace.spans.filter((s) => s.phase === lane.phase);
          if (laneSpans.length === 0) return null;
          const laneDurationMs = laneSpans.reduce((acc, s) => acc + s.duration_ms, 0);
          return (
            <div key={lane.phase} className="flex items-center gap-2">
              <span className="w-11 shrink-0 text-right text-[10.5px] text-muted">{lane.label}</span>
              <div className="relative h-6 flex-1 overflow-hidden rounded bg-white/[0.03]">
                {laneSpans.map((span) => {
                  const leftPct = (span.start_ms / total) * 100;
                  const widthPct = Math.max(2, (span.duration_ms / total) * 100);
                  const isSelected = selectedSpan?.id === span.id;
                  const isFailed = span.status === "failed";
                  const tone = isFailed
                    ? "bg-danger/30 border-danger/55"
                    : isSelected
                      ? "bg-accent/35 border-accent/65"
                      : lane.tone;
                  return (
                    <button
                      key={span.id}
                      ref={(el) => {
                        if (el) spanRefs.current.set(span.id, el);
                        else spanRefs.current.delete(span.id);
                      }}
                      type="button"
                      onClick={() => handleSpanSelect(span)}
                      onKeyDown={(event) => handleSpanKeyDown(event, span)}
                      aria-pressed={isSelected}
                      aria-label={`${span.label}, ${(span.duration_ms / 1000).toFixed(2)}s, ${span.status}`}
                      title={`${span.label} (${(span.duration_ms / 1000).toFixed(2)}s)`}
                      style={{ left: `${leftPct}%`, width: `${widthPct}%` }}
                      className={`absolute inset-y-0 min-h-[24px] min-w-[24px] rounded-[3px] border transition-colors hover:brightness-110 focus:outline-none focus-visible:ring-1 focus-visible:ring-accent ${tone}`}
                    />
                  );
                })}
              </div>
              <span className="w-12 shrink-0 text-right font-mono text-[10px] text-muted">
                {formatDuration(laneDurationMs)}
              </span>
            </div>
          );
        })}
        {selectedSpan && badge && (
          <div
            role="region"
            aria-label="Selected execution span details"
            className="mt-1.5 rounded-md border border-border/70 bg-bg/50 px-2.5 py-2 text-[11px] font-mono text-muted"
          >
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-center gap-2">
                <span className={`shrink-0 rounded border px-1.5 py-0.5 text-[9.5px] leading-none ${badge.cls}`}>
                  {badge.label}
                </span>
                <span className="truncate font-semibold text-text">{selectedSpan.label}</span>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <span className="text-[10px] text-muted">
                  +{(selectedSpan.start_ms / 1000).toFixed(2)}s · {(selectedSpan.duration_ms / 1000).toFixed(2)}s
                </span>
                <button
                  type="button"
                  onClick={() => setSelectedSpan(null)}
                  aria-label="Clear selected span"
                  className="inline-flex h-6 w-6 items-center justify-center rounded text-muted hover:bg-white/[0.06] hover:text-text"
                >
                  ×
                </button>
              </div>
            </div>
            {selectedSpan.detail && (
              <div className={`mt-1 break-words text-[10.5px] ${selectedSpan.status === "failed" ? "text-danger" : "text-muted-strong"}`}>
                {selectedSpan.detail}
              </div>
            )}
          </div>
        )}
      </div>
    </details>
  );
}
