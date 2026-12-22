import { useEffect, useMemo, useRef, useState } from "react";
import {
  Background,
  BackgroundVariant,
  Controls,
  MiniMap,
  MarkerType,
  ReactFlow,
  type Node,
  type Edge,
} from "@xyflow/react";
import { Icon } from "./Icon";
import { IconButton } from "./IconButton";
import { QuietSelect } from "./QuietSelect";
import type {
  AgentProfile,
  AssignmentRecommendation,
  PlanTask,
  ProductPlan,
  Receipt,
  RunGate,
} from "../lib/types";
import * as api from "../lib/api";
import { OrchestraTaskNode, type OrchestraTaskNodeData } from "./orchestra/OrchestraTaskNode";
import { OrchestraTerminalNode } from "./orchestra/OrchestraTerminalNode";
import {
  WORKFLOW_END_ID,
  WORKFLOW_START_ID,
  buildWorkflowGraph,
  computeTaskStages,
  type WorkflowTerminalLabel,
} from "./orchestra/workflowLayout";
import { TASK_STATUS_LABEL, taskDot, taskFill, taskTone } from "./orchestra/taskStatus";

const NODE_TYPES = { orchestraTask: OrchestraTaskNode, orchestraTerminal: OrchestraTerminalNode };
const SUCCESS_STROKE = "color-mix(in srgb, var(--success) 55%, var(--border-strong))";

const LEGEND_ORDER: PlanTask["status"][] = [
  "waiting",
  "ready",
  "running",
  "review",
  "merged",
  "failed",
  "blocked",
  "cancelled",
];

export function OrchestraWorkflowGraph({
  plan,
  profiles,
  profileById,
  busy,
  whyTask,
  recommendations,
  onRetry,
  onMerge,
  onReject,
  onAssign,
  onWhy,
}: {
  plan: ProductPlan;
  profiles: AgentProfile[];
  profileById: Map<string, AgentProfile>;
  busy: string | null;
  whyTask: string | null;
  recommendations: Record<string, AssignmentRecommendation[]>;
  onRetry: (task: PlanTask) => Promise<void>;
  onMerge: (task: PlanTask) => Promise<void>;
  onReject: (task: PlanTask) => Promise<void>;
  onAssign: (task: PlanTask, agentId: string) => Promise<void>;
  onWhy: (task: PlanTask) => void;
}) {
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const stepButtonRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const tasks = plan.tasks || [];

  useEffect(() => {
    if (!selectedId) return;
    if (!tasks.some((t) => t.id === selectedId)) setSelectedId(null);
  }, [tasks, selectedId]);

  const stages = useMemo(() => computeTaskStages(tasks), [tasks]);

  const orderedTasks = useMemo(() => {
    return [...tasks].sort(
      (a, b) =>
        (stages.get(a.id) ?? 1) - (stages.get(b.id) ?? 1) ||
        a.id.localeCompare(b.id),
    );
  }, [tasks, stages]);

  const stageGroups = useMemo(() => {
    const groups = new Map<number, PlanTask[]>();
    for (const task of orderedTasks) {
      const stage = stages.get(task.id) ?? 1;
      const list = groups.get(stage) || [];
      list.push(task);
      groups.set(stage, list);
    }
    return Array.from(groups.entries()).sort((a, b) => a[0] - b[0]);
  }, [orderedTasks, stages]);

  const merged = tasks.filter((t) => t.status === "merged").length;
  const review = tasks.filter((t) => t.status === "review").length;
  const fallen = tasks.filter((t) => t.status === "failed" || t.status === "blocked").length;
  const allMerged = tasks.length > 0 && merged === tasks.length;

  const base = useMemo(() => {
    const start: WorkflowTerminalLabel = {
      title: plan.title || "Intent",
      subtitle: `${plan.source === "thread" ? "thread intent" : "card intent"} · ${tasks.length} step${tasks.length === 1 ? "" : "s"}`,
      tone: plan.status === "completed" ? "done" : "active",
    };
    const end: WorkflowTerminalLabel = {
      title: "Merge train",
      subtitle: allMerged
        ? "all steps merged"
        : `${merged}/${tasks.length} merged${review > 0 ? ` · ${review} in review` : ""}${
            fallen > 0 ? ` · ${fallen} blocked` : ""
          }`,
      tone: allMerged ? "done" : review > 0 || fallen > 0 ? "warn" : "idle",
    };
    return buildWorkflowGraph(tasks, { start, end });
  }, [tasks, plan.title, plan.source, plan.status, merged, review, fallen, allMerged]);

  const nodes = useMemo(() => {
    return base.nodes.map((n) => {
      if (n.type === "orchestraTerminal") return n;
      const task = (n.data as { task: PlanTask }).task;
      const agentName = task.agent_id ? profileById.get(task.agent_id)?.name : undefined;
      const stage = stages.get(task.id) ?? 1;
      return {
        ...n,
        selected: n.id === selectedId,
        data: { task, agentName, selected: n.id === selectedId, stage } satisfies OrchestraTaskNodeData,
      } as Node;
    });
  }, [base.nodes, profileById, selectedId, stages]);

  const edges = useMemo(() => {
    return base.edges.map((e): Edge => {
      if (e.source === WORKFLOW_START_ID || e.target === WORKFLOW_END_ID) {
        const active = e.source === selectedId || e.target === selectedId;
        const landed = tasks.find((t) => t.id === e.source)?.status === "merged";
        return {
          ...e,
          markerEnd: {
            type: MarkerType.ArrowClosed,
            width: 14,
            height: 14,
            color: landed ? SUCCESS_STROKE : "var(--border-strong)",
          },
          style: { ...e.style, strokeWidth: active ? 1.8 : 1.25, opacity: active ? 0.95 : e.style?.opacity },
        };
      }
      const target = tasks.find((t) => t.id === e.target);
      const source = tasks.find((t) => t.id === e.source);
      const active = e.source === selectedId || e.target === selectedId;
      const done = source?.status === "merged" || source?.gate_passed;
      return {
        ...e,
        markerEnd: {
          type: MarkerType.ArrowClosed,
          width: 14,
          height: 14,
          color: done ? SUCCESS_STROKE : "var(--border-strong)",
        },
        style: {
          ...e.style,
          stroke: done ? SUCCESS_STROKE : "var(--border-strong)",
          strokeWidth: active ? 1.8 : 1.25,
          opacity: active ? 0.95 : target?.status === "waiting" || target?.status === "cancelled" ? 0.3 : 0.65,
        },
        animated: target?.status === "running" || target?.status === "ready",
      };
    });
  }, [base.edges, tasks, selectedId]);

  const selectedTask = selectedId ? tasks.find((t) => t.id === selectedId) || null : null;
  const presentStatuses = LEGEND_ORDER.filter((status) =>
    tasks.some((task) => task.status === status),
  );
  // Hug the real layout instead of reserving a fixed 50vh: two tasks should
  // read as a two-step pipeline, not a postage stamp in a field.
  const canvasHeight = useMemo(() => {
    let minY = 0;
    let maxY = 0;
    for (const node of base.nodes) {
      const height = typeof node.height === "number" ? node.height : 108;
      minY = Math.min(minY, node.position.y);
      maxY = Math.max(maxY, node.position.y + height);
    }
    return Math.min(560, Math.max(220, Math.round(maxY - minY + 88)));
  }, [base.nodes]);

  if (tasks.length === 0) {
    return <div className="rounded border border-border bg-surface/40 px-3 py-6 text-center text-[11px] text-muted">No tasks in this plan.</div>;
  }

  const handleStepKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>, taskId: string) => {
    if (event.key === "Escape") {
      event.preventDefault();
      setSelectedId(null);
      return;
    }
    if (
      event.key !== "ArrowRight" &&
      event.key !== "ArrowLeft" &&
      event.key !== "ArrowDown" &&
      event.key !== "ArrowUp" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }
    if (orderedTasks.length === 0) return;
    const idx = orderedTasks.findIndex((t) => t.id === taskId);
    if (idx === -1) return;
    let nextIdx = idx;
    if (event.key === "ArrowRight" || event.key === "ArrowDown") {
      nextIdx = (idx + 1) % orderedTasks.length;
    } else if (event.key === "ArrowLeft" || event.key === "ArrowUp") {
      nextIdx = (idx - 1 + orderedTasks.length) % orderedTasks.length;
    } else if (event.key === "Home") {
      nextIdx = 0;
    } else if (event.key === "End") {
      nextIdx = orderedTasks.length - 1;
    }
    event.preventDefault();
    const nextTask = orderedTasks[nextIdx];
    if (nextTask) {
      setSelectedId(nextTask.id);
      stepButtonRefs.current.get(nextTask.id)?.focus();
    }
  };

  return (
    <div className="flex min-h-0 flex-col gap-2">
      <p className="sr-only">
        {tasks
          .map(
            (task) =>
              `${task.title}: ${TASK_STATUS_LABEL[task.status]}${task.depends_on.length ? `, after ${task.depends_on.join(", ")}` : ", no dependencies"}.`,
          )
          .join(" ")}
      </p>

      {/* Accessible stage & step selector so operators can keyboard- or click-inspect any DAG node */}
      <div
        role="listbox"
        aria-label="Execution stages and steps"
        className="flex flex-wrap items-center gap-1.5 rounded-lg border border-border/80 bg-surface/40 px-2.5 py-2"
      >
        {stageGroups.map(([stageNum, stageTasks], groupIdx) => (
          <div key={stageNum} className="flex flex-wrap items-center gap-1.5">
            {groupIdx > 0 && (
              <span className="px-0.5 text-[10px] text-muted" aria-hidden="true">
                →
              </span>
            )}
            <span className="font-mono text-[9.5px] uppercase tracking-[0.08em] text-muted">
              Stage {stageNum}
            </span>
            {stageTasks.map((task) => {
              const isSelected = selectedId === task.id;
              return (
                <button
                  key={task.id}
                  ref={(el) => {
                    if (el) stepButtonRefs.current.set(task.id, el);
                    else stepButtonRefs.current.delete(task.id);
                  }}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  onClick={() => setSelectedId((id) => (id === task.id ? null : task.id))}
                  onKeyDown={(event) => handleStepKeyDown(event, task.id)}
                  className={`inline-flex min-h-[24px] items-center gap-1.5 rounded-md border px-2 py-0.5 text-[10.5px] transition-colors focus:outline-none focus-visible:ring-1 focus-visible:ring-accent ${
                    isSelected
                      ? "border-accent/60 bg-accent-soft text-text"
                      : "border-border bg-card/70 text-muted-strong hover:border-border-strong hover:text-text"
                  }`}
                >
                  <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${taskDot(task.status)}`} aria-hidden="true" />
                  <span className="max-w-[160px] truncate font-medium">{task.title}</span>
                  <span className={`font-mono text-[9.5px] ${taskTone(task.status)}`}>
                    {TASK_STATUS_LABEL[task.status]}
                  </span>
                  {task.estimate && (
                    <span className="font-mono text-[9.5px] text-muted">{task.estimate}</span>
                  )}
                </button>
              );
            })}
          </div>
        ))}
      </div>

      <div className={`grid gap-2 ${selectedTask ? "lg:grid-cols-[minmax(0,1fr)_320px]" : "grid-cols-1"}`}>
        <div
          className="min-h-[220px] overflow-hidden rounded-lg border border-border bg-surface/35"
          style={{ height: canvasHeight }}
        >
          <ReactFlow
            key={selectedTask ? "workflow-with-details" : "workflow"}
            nodes={nodes}
            edges={edges}
            nodeTypes={NODE_TYPES}
            onNodeClick={(_, node) =>
              setSelectedId((id) =>
                node.type === "orchestraTerminal" ? null : id === node.id ? null : node.id,
              )
            }
            onPaneClick={() => setSelectedId(null)}
            nodesDraggable={false}
            nodesConnectable={false}
            nodesFocusable={false}
            edgesFocusable={false}
            edgesReconnectable={false}
            onlyRenderVisibleElements
            zoomOnDoubleClick={false}
            minZoom={0.15}
            maxZoom={1.8}
            proOptions={{ hideAttribution: true }}
            fitView
            fitViewOptions={{ padding: 0.22, maxZoom: 1.2 }}
          >
            <Background variant={BackgroundVariant.Dots} gap={22} size={1} color="var(--border)" />
            <Controls position="bottom-left" showInteractive={false} />
            {base.nodes.length > 8 && (
              <MiniMap
                position="bottom-right"
                pannable
                zoomable
                nodeColor={(n) => {
                  if (n.type === "orchestraTerminal") return "var(--border-strong)";
                  const task = (n.data as { task?: PlanTask } | undefined)?.task;
                  return task ? taskFill(task.status) : "var(--muted)";
                }}
                nodeStrokeWidth={0}
                style={{ width: 140, height: 84, background: "var(--card)", borderRadius: 10 }}
                maskColor="rgba(120, 120, 130, 0.28)"
              />
            )}
          </ReactFlow>
        </div>

        {selectedTask && (
          <TaskDetailsPanel
            planId={plan.id}
            task={selectedTask}
            allTasks={tasks}
            stage={stages.get(selectedTask.id) ?? 1}
            profiles={profiles}
            profileById={profileById}
            busy={busy}
            whyTask={whyTask}
            recommendations={recommendations}
            onSelectTask={(taskId) => setSelectedId(taskId)}
            onRetry={onRetry}
            onMerge={onMerge}
            onReject={onReject}
            onAssign={onAssign}
            onWhy={onWhy}
            onClose={() => setSelectedId(null)}
          />
        )}
      </div>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[9.5px] text-muted">
        <span className="font-mono">
          {stageGroups.length} {stageGroups.length === 1 ? "stage" : "stages"} · {tasks.length} step
          {tasks.length === 1 ? "" : "s"} · {base.edges.length} link
          {base.edges.length === 1 ? "" : "s"}
        </span>
        <span className="h-3 w-px bg-border" />
        {presentStatuses.map((status) => (
          <span key={status} className="inline-flex items-center gap-1">
            <span className={`h-1.5 w-1.5 rounded-full ${taskDot(status)}`} />
            {TASK_STATUS_LABEL[status]}
          </span>
        ))}
        <span className="ml-auto inline-flex items-center gap-1">
          <span className="inline-block h-px w-5" style={{ background: "var(--border-strong)" }} />
          dependency
        </span>
        <span className="inline-flex items-center gap-1">
          <span
            className="inline-block h-px w-5"
            style={{
              backgroundImage:
                "repeating-linear-gradient(to right, var(--border-strong) 0 4px, transparent 4px 8px)",
            }}
          />
          intent / merge leg
        </span>
      </div>
    </div>
  );
}

function TaskDetailsPanel({
  planId,
  task,
  allTasks,
  stage,
  profiles,
  profileById,
  busy,
  whyTask,
  recommendations,
  onSelectTask,
  onRetry,
  onMerge,
  onReject,
  onAssign,
  onWhy,
  onClose,
}: {
  planId: string;
  task: PlanTask;
  allTasks: PlanTask[];
  stage: number;
  profiles: AgentProfile[];
  profileById: Map<string, AgentProfile>;
  busy: string | null;
  whyTask: string | null;
  recommendations: Record<string, AssignmentRecommendation[]>;
  onSelectTask: (taskId: string) => void;
  onRetry: (task: PlanTask) => Promise<void>;
  onMerge: (task: PlanTask) => Promise<void>;
  onReject: (task: PlanTask) => Promise<void>;
  onAssign: (task: PlanTask, agentId: string) => Promise<void>;
  onWhy: (task: PlanTask) => void;
  onClose: () => void;
}) {
  const key = `${planId}:${task.id}`;
  const agent = task.agent_id ? profileById.get(task.agent_id) : undefined;
  const candidates = profiles.filter((profile) => profile.role === task.role && profile.status === "active");
  const actionBusy =
    busy?.startsWith(`retry:${planId}:${task.id}`) ||
    busy?.startsWith(`merge:${planId}:${task.id}`) ||
    busy?.startsWith(`reject:${planId}:${task.id}`) ||
    busy?.startsWith(`assign:${planId}:${task.id}`);

  const parentTasks = useMemo(
    () => (task.depends_on || []).map((depId) => allTasks.find((t) => t.id === depId)).filter((t): t is PlanTask => Boolean(t)),
    [task.depends_on, allTasks],
  );
  const childTasks = useMemo(
    () => allTasks.filter((t) => (t.depends_on || []).includes(task.id)),
    [task.id, allTasks],
  );

  const [runGate, setRunGate] = useState<RunGate | null>(null);
  const [receipt, setReceipt] = useState<Receipt | null>(null);
  const [loadingEvidence, setLoadingEvidence] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setRunGate(null);
    setReceipt(null);
    let getGate: typeof api.fetchRunGate | undefined;
    let getReceipt: typeof api.fetchReceipt | undefined;
    try {
      if (task.run_id && typeof api.fetchRunGate === "function") getGate = api.fetchRunGate;
    } catch {}
    try {
      if (task.card_id && typeof api.fetchReceipt === "function") getReceipt = api.fetchReceipt;
    } catch {}
    if (!getGate && !getReceipt) {
      setLoadingEvidence(false);
      return;
    }
    setLoadingEvidence(true);
    Promise.all([
      getGate ? Promise.resolve(getGate(task.run_id!)).catch(() => null) : Promise.resolve(null),
      getReceipt ? Promise.resolve(getReceipt(task.card_id!)).catch(() => null) : Promise.resolve(null),
    ])
      .then(([gateRes, receiptRes]) => {
        if (cancelled) return;
        setRunGate(gateRes);
        setReceipt(receiptRes);
      })
      .finally(() => {
        if (!cancelled) setLoadingEvidence(false);
      });
    return () => {
      cancelled = true;
    };
  }, [task.id, task.run_id, task.card_id]);

  const gateLogPreview = runGate?.log
    ? runGate.log.trim().split("\n").slice(-6).join("\n")
    : null;

  return (
    <div
      role="region"
      aria-label={`Step details: ${task.title}`}
      className="min-h-0 overflow-y-auto rounded-lg border border-border bg-card/60 p-3"
    >
      <div className="flex items-start gap-2">
        <span className={`mt-1.5 h-2 w-2 shrink-0 rounded-full ${taskDot(task.status)}`} />
        <div className="min-w-0 flex-1">
          <div className="flex items-start justify-between gap-2">
            <h4 className="text-[12.5px] font-medium leading-snug text-text">{task.title}</h4>
            <IconButton
              label="Close details"
              onClick={onClose}
              className="shrink-0 min-h-[24px] min-w-[24px] rounded p-1 text-muted hover:bg-white/[0.05] hover:text-text"
            >
              <Icon name="x" size={12} />
            </IconButton>
          </div>
          <div className="mt-1 flex flex-wrap items-center gap-1.5 text-[10px]">
            <span className="rounded bg-surface px-1.5 py-0.5 font-mono text-muted">Stage {stage}</span>
            <span className="rounded bg-white/[0.04] px-1.5 py-0.5 text-muted-strong">{task.role}</span>
            <span className={taskTone(task.status)}>{TASK_STATUS_LABEL[task.status]}</span>
            {task.gate_passed && <span className="text-success">gate passed</span>}
            {task.estimate && <span className="font-mono text-muted">{task.estimate}</span>}
            <span className="font-mono text-muted">#{task.id}</span>
          </div>
        </div>
      </div>

      {task.description && <p className="mt-2 text-[11px] leading-relaxed text-muted-strong">{task.description}</p>}
      <dl className="mt-2 space-y-1.5 text-[10px]">
        <div className="flex gap-2">
          <dt className="w-20 shrink-0 text-muted">Agent</dt>
          <dd className="text-text">{agent?.name || task.agent_id || "Unassigned"}</dd>
        </div>
        {parentTasks.length > 0 && (
          <div className="flex items-start gap-2">
            <dt className="w-20 shrink-0 pt-0.5 text-muted">Depends on</dt>
            <dd className="flex flex-wrap gap-1">
              {parentTasks.map((parent) => (
                <button
                  key={parent.id}
                  type="button"
                  onClick={() => onSelectTask(parent.id)}
                  className="inline-flex min-h-[24px] items-center gap-1 rounded border border-border bg-surface px-1.5 py-0.5 font-mono text-[9.5px] text-muted-strong hover:border-border-strong hover:text-text"
                >
                  <span className={`h-1.5 w-1.5 rounded-full ${taskDot(parent.status)}`} aria-hidden="true" />
                  {parent.title}
                </button>
              ))}
            </dd>
          </div>
        )}
        {childTasks.length > 0 && (
          <div className="flex items-start gap-2">
            <dt className="w-20 shrink-0 pt-0.5 text-muted">Unlocks</dt>
            <dd className="flex flex-wrap gap-1">
              {childTasks.map((child) => (
                <button
                  key={child.id}
                  type="button"
                  onClick={() => onSelectTask(child.id)}
                  className="inline-flex min-h-[24px] items-center gap-1 rounded border border-border bg-surface px-1.5 py-0.5 font-mono text-[9.5px] text-muted-strong hover:border-border-strong hover:text-text"
                >
                  <span className={`h-1.5 w-1.5 rounded-full ${taskDot(child.status)}`} aria-hidden="true" />
                  {child.title}
                </button>
              ))}
            </dd>
          </div>
        )}
        {task.branch && (
          <div className="flex gap-2">
            <dt className="w-20 shrink-0 text-muted">Branch</dt>
            <dd className="truncate font-mono text-muted-strong" title={task.branch}>{task.branch}</dd>
          </div>
        )}
        {task.worktree && (
          <div className="flex gap-2">
            <dt className="w-20 shrink-0 text-muted">Worktree</dt>
            <dd className="truncate font-mono text-muted-strong" title={task.worktree}>{task.worktree}</dd>
          </div>
        )}
        {task.run_id && (
          <div className="flex gap-2">
            <dt className="w-20 shrink-0 text-muted">Run</dt>
            <dd className="font-mono text-muted-strong">{task.run_id}</dd>
          </div>
        )}
      </dl>

      {task.error && (
        <div className="mt-2 rounded border border-danger/25 bg-danger-soft px-2 py-1.5 text-[10px] text-danger">
          <div className="font-medium">Failure reason</div>
          <div className="mt-0.5 break-words">{task.error}</div>
        </div>
      )}

      {(loadingEvidence || runGate || receipt) && (
        <div className="mt-2 rounded border border-border bg-surface/50 px-2 py-1.5 text-[10px]">
          <div className="flex items-center justify-between gap-2">
            <span className="uppercase tracking-[0.1em] text-muted">Logs & receipt</span>
            {loadingEvidence && <span className="font-mono text-muted">loading…</span>}
          </div>
          {runGate?.gate && (
            <div className="mt-1 flex flex-wrap items-center gap-1.5 font-mono text-[9.5px]">
              <span className={runGate.gate.passed ? "text-success" : "text-danger"}>
                {runGate.gate.passed ? "Gate passed" : "Gate failed"}
              </span>
              {runGate.gate.command && (
                <span className="truncate text-muted-strong">{runGate.gate.command}</span>
              )}
              {typeof runGate.gate.verification?.exit_code === "number" && (
                <span className="text-muted">exit {runGate.gate.verification.exit_code}</span>
              )}
            </div>
          )}
          {runGate?.gate?.summary && (
            <div className="mt-1 text-[9.5px] text-muted-strong">{runGate.gate.summary}</div>
          )}
          {gateLogPreview && (
            <pre className="mt-1 max-h-24 overflow-auto rounded bg-bg/70 p-1.5 font-mono text-[9.5px] leading-relaxed text-muted-strong">
              {gateLogPreview}
            </pre>
          )}
          {receipt && (
            <div className="mt-1 flex flex-wrap items-center justify-between gap-2 border-t border-border/60 pt-1 font-mono text-[9.5px] text-muted">
              <span className="truncate text-muted-strong" title={receipt.content_hash}>
                Receipt {receipt.id.slice(0, 12)}
              </span>
              <span className={receipt.gate?.passed ? "text-success" : "text-danger"}>
                {receipt.gate?.passed ? "verified" : "unverified"} · {receipt.confidence?.level || "low"}
              </span>
            </div>
          )}
        </div>
      )}

      {task.acceptance_criteria?.length > 0 && (
        <details className="mt-2 rounded border border-border bg-surface/40 px-2 py-1.5">
          <summary className="cursor-pointer text-[10px] text-muted">Acceptance criteria ({task.acceptance_criteria.length})</summary>
          <ul className="mt-1 space-y-0.5">{task.acceptance_criteria.map((c) => <li key={c} className="text-[10px] text-muted-strong">· {c}</li>)}</ul>
        </details>
      )}

      <div className="mt-3 flex flex-wrap items-center gap-1.5">
        {candidates.length > 0 && task.status !== "running" && (
          <QuietSelect
            aria-label={`Manual assignment for ${task.title}`}
            value={task.agent_id || ""}
            onChange={(e) => { if (e.target.value) void onAssign(task, e.target.value); }}
            className="min-h-[24px] max-w-[140px] rounded border border-border bg-surface px-1.5 py-1 text-[10px] text-muted outline-none focus:border-accent"
            title="Manual assignment"
          >
            <option value="">Auto assign</option>
            {candidates.map((profile) => <option key={profile.id} value={profile.id}>{profile.name}</option>)}
          </QuietSelect>
        )}
        <button type="button" onClick={() => onWhy(task)} className="min-h-[24px] rounded border border-border bg-surface px-2 py-1 text-[10px] text-muted hover:bg-white/[0.04] hover:text-text">Why</button>
        {(task.status === "failed" || task.status === "blocked") && (
          <button type="button" onClick={() => void onRetry(task)} disabled={actionBusy} className="min-h-[24px] rounded border border-border bg-surface px-2 py-1 text-[10px] text-text hover:bg-white/[0.04] disabled:opacity-50">Retry</button>
        )}
        {task.status === "review" && (
          <>
            <button type="button" onClick={() => void onMerge(task)} disabled={actionBusy || !task.run_id} className="min-h-[24px] rounded bg-success/90 px-2 py-1 text-[10px] font-medium text-white hover:bg-success disabled:opacity-50">Merge</button>
            <button type="button" onClick={() => void onReject(task)} disabled={actionBusy || !task.run_id} className="min-h-[24px] rounded border border-border px-2 py-1 text-[10px] text-muted hover:border-danger/30 hover:text-danger disabled:opacity-50">Reject</button>
          </>
        )}
      </div>

      {whyTask === key && (
        <div className="mt-2 rounded border border-border bg-surface/50 px-2 py-1.5">
          <div className="text-[9px] uppercase tracking-[0.1em] text-muted">Assignment reasoning</div>
          {(recommendations[key] || []).length === 0 ? (
            <div className="mt-1 text-[10px] text-muted">No active {task.role} has capacity. Pause/resume or hire another agent.</div>
          ) : (
            <div className="mt-1 space-y-1">
              {(recommendations[key] || []).slice(0, 3).map((rec) => (
                <div key={rec.agent_id} className="flex items-start gap-2">
                  <span className="min-w-[86px] text-[10px] text-text">{rec.name}</span>
                  <span className="text-[9.5px] text-muted">{rec.reasons.join(" · ")}</span>
                  <span className="ml-auto font-mono text-[9px] text-accent-text">{rec.score}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
