import React, { useEffect, useMemo, useRef, useState } from "react";
import { AccessibleDialog } from "./AccessibleDialog";
import type { ProjectSnapshot, RunCommand } from "../lib/types";
import { fetchProject, openInEditor, runProjectCommand, streamProjectCommand, type ExecStreamEvent } from "../lib/api";
import { splitFileRefs } from "../lib/fileRefs";

type OutputLine = { stream: "stdout" | "stderr"; text: string };
/** Lines kept on screen; older ones are dropped (and counted). */
const MAX_LINES = 5000;
type Output = { lines: OutputLine[]; dropped: number };
const EMPTY_OUTPUT: Output = { lines: [], dropped: 0 };

function appendLines(prev: Output, batch: OutputLine[]): Output {
  const all = prev.lines.concat(batch);
  const extra = all.length - MAX_LINES;
  return extra > 0 ? { lines: all.slice(extra), dropped: prev.dropped + extra } : { lines: all, dropped: prev.dropped };
}
type ExitInfo = Extract<ExecStreamEvent, { type: "exit" }>;
import { isDesktop, openTerminal } from "../lib/desktop";
import { Icon } from "./Icon";

interface CommandRunnerProps {
  open: boolean;
  onClose: () => void;
}

function defaultCommands(project: ProjectSnapshot | null): RunCommand[] {
  const discovered = project?.commands || [];
  if (discovered.length > 0) return discovered;
  return [
    { id: "pwd", label: "Show project root", command: "pwd" },
    { id: "ls", label: "List files", command: "ls -la" },
  ];
}

export function CommandRunner({ open, onClose }: CommandRunnerProps) {
  const [project, setProject] = useState<ProjectSnapshot | null>(null);
  const [command, setCommand] = useState("");
  const [output, setOutput] = useState<Output>(EMPTY_OUTPUT);
  const lines = output.lines;
  // Streamed lines are batched and flushed at most every 50 ms.
  const pendingRef = useRef<OutputLine[]>([]);
  const flushTimerRef = useRef<number | null>(null);
  const flushLines = () => {
    if (flushTimerRef.current !== null) window.clearTimeout(flushTimerRef.current);
    flushTimerRef.current = null;
    const batch = pendingRef.current;
    pendingRef.current = [];
    if (batch.length) setOutput((prev) => appendLines(prev, batch));
  };
  const [exit, setExit] = useState<ExitInfo | null>(null);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const abortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setOutput(EMPTY_OUTPUT);
    setExit(null);
    fetchProject().then((next) => {
      setProject(next);
      if (!next) {
        setError("The command runner needs the local Bark server.");
        return;
      }
      const first = defaultCommands(next)[0];
      setCommand((current) => current || first?.command || "pwd");
    });
    window.setTimeout(() => inputRef.current?.focus(), 30);
    // Closing the runner stops a command that is still streaming.
    return () => abortRef.current?.abort();
  }, [open]);

  const commands = useMemo(() => defaultCommands(project), [project]);

  if (!open) return null;

  const run = async () => {
    const next = command.trim();
    if (!next || running) return;
    setRunning(true);
    setError(null);
    pendingRef.current = [];
    setOutput(EMPTY_OUTPUT);
    setExit(null);
    try {
      abortRef.current?.abort();
      const controller = new AbortController();
      abortRef.current = controller;
      const streamed = await streamProjectCommand(
        next,
        (event) => {
          if (event.type === "line") {
            pendingRef.current.push({ stream: event.stream, text: event.text });
            if (flushTimerRef.current === null) flushTimerRef.current = window.setTimeout(flushLines, 50);
          } else {
            flushLines();
            setExit(event);
          }
        },
        120,
        controller.signal
      );
      flushLines();
      if (streamed) return;
      // Older server or VS Code: run it and show the output when it finishes.
      const output = await runProjectCommand(next);
      if (!output) {
        setError("The command could not be started. Check the local server.");
        return;
      }
      const toLines = (text: string, stream: OutputLine["stream"]) =>
        text ? text.replace(/\n$/, "").split("\n").map((t) => ({ stream, text: t })) : [];
      setOutput(appendLines(EMPTY_OUTPUT, [...toLines(output.stdout, "stdout"), ...toLines(output.stderr, "stderr")]));
      setExit({ type: "exit", exit_code: output.exit_code, ok: output.ok, timed_out: output.timed_out, duration_ms: output.duration_ms });
    } finally {
      setRunning(false);
    }
  };

  const openRef = (path: string, line: number) => {
    const root = project?.root?.replace(/\/$/, "");
    const absolute = path.startsWith("/") || /^[A-Za-z]:/.test(path) || !root ? path : `${root}/${path.replace(/^\.\//, "")}`;
    void openInEditor(absolute, line);
  };

  const hasOutput = lines.length > 0 || exit !== null;

  const copyOutput = async () => {
    if (!hasOutput) return;
    const text = lines.map((l) => l.text).join("\n");
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      /* clipboard is optional */
    }
  };

  const terminal = async () => {
    const opened = isDesktop() && (await openTerminal(project?.root));
    if (!opened && project?.root) {
      try {
        await navigator.clipboard.writeText(`cd ${JSON.stringify(project.root)}`);
      } catch {
        /* clipboard is optional */
      }
    }
  };

  return (
    <AccessibleDialog label="Command runner" onClose={onClose} className="command-runner-dialog">
      <div className="command-runner-body flex h-[min(680px,84vh)] w-full max-w-[920px] overflow-hidden bg-bg">
        <div className="flex w-[250px] shrink-0 flex-col border-r border-border/80">
          <div className="flex h-12 items-center gap-2 border-b border-border/70 px-3">
            <Icon name="code" size={14} className="text-accent-text" />
            <span className="text-[12px] font-medium text-text">Commands</span>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto p-1.5">
            {commands.map((item) => (
              <button
                key={item.id}
                type="button"
                onClick={() => {
                  setCommand(item.command);
                  inputRef.current?.focus();
                }}
                className={`w-full rounded-md px-2.5 py-2 text-left transition-colors ${
                  command === item.command
                    ? "bg-accent-soft text-text"
                    : "text-muted-strong hover:bg-white/[0.04] hover:text-text"
                }`}
              >
                <div className="text-[11.5px] font-medium">{item.label}</div>
                <div className="mt-0.5 truncate font-mono text-[9.5px] text-muted-subtle">
                  {item.command}
                </div>
              </button>
            ))}
          </div>
          <div className="border-t border-border/70 px-3 py-2.5">
            <button
              type="button"
              onClick={terminal}
              className="flex w-full items-center gap-2 rounded-md border border-border px-2 py-1.5 text-[10.5px] text-muted-strong transition-colors hover:border-border-strong hover:text-text"
            >
              <Icon name="terminal" size={12} />
              Open system terminal
            </button>
            {project?.root && (
              <p className="mt-2 truncate font-mono text-[9px] text-muted-subtle" title={project.root}>
                {project.root}
              </p>
            )}
          </div>
        </div>

        <div className="flex min-w-0 flex-1 flex-col">
          <div className="flex h-12 shrink-0 items-center gap-2 border-b border-border/70 px-3 focus-within-ring">
            <span className="font-mono text-[11px] text-accent-text">$</span>
            <input
              ref={inputRef}
              value={command}
              onChange={(event) => setCommand(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") onClose();
                if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
                  event.preventDefault();
                  void run();
                }
              }}
              aria-label="Project command"
              className="min-w-0 flex-1 bg-transparent font-mono text-[12px] text-text placeholder:text-muted-subtle"
            />
            <button
              type="button"
              onClick={() => void run()}
              disabled={!command.trim() || running || !project}
              className="flex h-7 items-center gap-1.5 rounded-md bg-accent px-2.5 text-[10.5px] font-medium text-bg transition-opacity hover:opacity-90 disabled:opacity-35"
            >
              {running ? "Running…" : "Run"}
              <kbd className="text-[9px] opacity-70">⌘↵</kbd>
            </button>
            <button
              type="button"
              onClick={onClose}
              aria-label="Close command runner"
              className="flex h-7 w-7 items-center justify-center rounded text-muted hover:bg-white/[0.05] hover:text-text"
            >
              <Icon name="x" size={12} />
            </button>
          </div>

          <div className="flex items-center gap-3 border-b border-border/60 px-3 py-1.5 font-mono text-[9px] text-muted-subtle">
            <span>
              {running && !exit
                ? "running…"
                : exit
                  ? exit.timed_out
                    ? "timed out"
                    : exit.ok
                      ? "exit 0"
                      : `exit ${exit.exit_code ?? "?"}`
                  : "ready"}
            </span>
            {exit && <span>{exit.duration_ms} ms</span>}
            <span className="ml-auto">commands run in the project root</span>
          </div>

          <div className="min-h-0 flex-1 overflow-auto bg-[var(--bg)] p-3">
            {error ? (
              <div className="rounded-md border border-danger/30 bg-danger/10 px-3 py-2 text-[11px] text-danger">
                {error}
              </div>
            ) : hasOutput ? (
              <div className="font-mono text-[10.5px] leading-[1.7]" data-testid="command-output">
                {output.dropped > 0 && (
                  <p className="mb-1 text-muted">{output.dropped.toLocaleString("en-US")} earlier lines not shown</p>
                )}
                {lines.map((line, i) => (
                  <div
                    key={i}
                    className={`whitespace-pre-wrap break-words ${
                      line.stream === "stderr" ? "border-l-2 border-danger/50 pl-2 text-danger/85" : "text-muted-strong"
                    }`}
                  >
                    {splitFileRefs(line.text).map((part, j) =>
                      "path" in part ? (
                        <button
                          key={j}
                          type="button"
                          onClick={() => openRef(part.path, part.line)}
                          className="underline decoration-dotted underline-offset-2 hover:text-accent-text"
                          title={`Open ${part.path} at line ${part.line}`}
                        >
                          {part.text}
                        </button>
                      ) : (
                        <span key={j}>{part.text}</span>
                      )
                    )}
                  </div>
                ))}
                {exit && lines.length === 0 && <p className="text-muted">The command produced no output.</p>}
              </div>
            ) : (
              <div className="flex h-full items-center justify-center text-center">
                <div>
                  <Icon name="terminal" size={18} className="mx-auto text-muted-subtle" />
                  <p className="mt-2 text-[11.5px] text-muted">
                    Run a test, build, or Git command without leaving Bark.
                  </p>
                  <p className="mt-1 font-mono text-[9.5px] text-muted-subtle">
                    ⌘↵ run · esc close
                  </p>
                </div>
              </div>
            )}
          </div>

          {exit && (
            <div className="flex h-9 shrink-0 items-center justify-end gap-2 border-t border-border/70 px-3">
              <button
                type="button"
                onClick={() => void copyOutput()}
                className="rounded px-2 py-1 text-[10px] text-muted transition-colors hover:bg-white/[0.05] hover:text-text"
              >
                Copy output
              </button>
              <button
                type="button"
                onClick={() => void run()}
                disabled={running}
                className="rounded px-2 py-1 text-[10px] text-muted transition-colors hover:bg-white/[0.05] hover:text-text disabled:opacity-40"
              >
                Run again
              </button>
            </div>
          )}
        </div>
      </div>
    </AccessibleDialog>
  );
}
