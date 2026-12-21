import React, { useDeferredValue, useEffect, useRef, useState } from "react";
import { Icon } from "../components/Icon";
import { InteractiveRow } from "../components/InteractiveRow";
import type { ThreadEvent } from "../lib/types";
import { relativeTime } from "../lib/threads";
import { useTextToSpeech } from "../lib/voice";
import { StepExplorer } from "./StepExplorer";

function EventTime({ iso }: { iso: string }) {
  const date = new Date(iso);
  const absolute = date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return (
    <time
      dateTime={iso}
      className="font-mono text-[9.5px] text-muted-subtle tabular-nums"
      title={date.toLocaleString()}
    >
      {absolute} · {relativeTime(iso)}
    </time>
  );
}

interface AssistantMessageCardProps {
  event: ThreadEvent;
  isStreaming: boolean;
  isLatest: boolean;
  onCopy: (id: string, text: string) => void;
  copied: boolean;
  onRunCommand?: (cmd: string) => void;
  onScrollToBottom?: () => void;
  children: (text: string) => React.ReactNode;
}

export function formatBackendName(backend?: string): string {
  if (!backend || backend === "you") return "Bark Agent";
  const lower = backend.toLowerCase();
  if (lower === "claude-code" || lower === "claude") return "Claude Code";
  if (lower === "opencode") return "OpenCode";
  if (lower === "codex") return "OpenAI Codex";
  return backend.charAt(0).toUpperCase() + backend.slice(1);
}

export function splitThinkingContent(text: string): { thinking: string | null; body: string } {
  const match = /<think(?:ing)?>([\s\S]*?)(?:<\/think(?:ing)?>|$)/i.exec(text);
  if (!match) return { thinking: null, body: text };
  const thinking = match[1].trim();
  const body = text.replace(/<think(?:ing)?>[\s\S]*?(?:<\/think(?:ing)?>|$)/i, "").trim();
  return { thinking: thinking || null, body };
}

export function useElapsedSeconds(active: boolean) {
  const [seconds, setSeconds] = useState(0);
  const startRef = useRef<number>(Date.now());

  useEffect(() => {
    if (!active) {
      setSeconds(0);
      return;
    }
    startRef.current = Date.now();
    setSeconds(0);
    const interval = window.setInterval(() => {
      setSeconds(Math.max(1, Math.round((Date.now() - startRef.current) / 1000)));
    }, 1000);
    return () => window.clearInterval(interval);
  }, [active]);

  return seconds;
}

function areAssistantMessageCardPropsEqual(
  prev: AssistantMessageCardProps,
  next: AssistantMessageCardProps
): boolean {
  return (
    prev.event.id === next.event.id &&
    prev.event.seq === next.event.seq &&
    prev.event.text === next.event.text &&
    prev.event.author === next.event.author &&
    prev.event.created_at === next.event.created_at &&
    prev.isStreaming === next.isStreaming &&
    prev.isLatest === next.isLatest &&
    prev.copied === next.copied &&
    prev.onCopy === next.onCopy &&
    prev.children === next.children
  );
}

export const AssistantMessageCard = React.memo(function AssistantMessageCard({
  event,
  isStreaming,
  isLatest,
  onCopy,
  copied,
  onScrollToBottom,
  children,
}: AssistantMessageCardProps) {
  const { thinking, body } = splitThinkingContent(event.text);
  const targetText = body || (isStreaming ? "" : event.text);

  // Progressive streaming state:
  // If actively streaming, start empty and stream tokens progressively.
  // If static past message on mount, show immediately.
  const [displayedText, setDisplayedText] = useState(() => (isStreaming ? "" : targetText));
  const deferredDisplayedText = useDeferredValue(displayedText);
  const targetRef = useRef(targetText);
  targetRef.current = targetText;
  const onScrollToBottomRef = useRef(onScrollToBottom);
  onScrollToBottomRef.current = onScrollToBottom;
  const isProgressing = displayedText.length < targetText.length;

  useEffect(() => {
    if (!isLatest && !isStreaming) {
      setDisplayedText(targetText);
      return;
    }

    if (displayedText.length >= targetText.length) {
      if (displayedText !== targetText) {
        setDisplayedText(targetText);
      }
      return;
    }

    const diff = targetText.length - displayedText.length;
    // Smooth dynamic typing cadence: 6-96 characters per 50ms tick (~20fps)
    const step = diff > 600 ? 96 : diff > 200 ? 48 : diff > 60 ? 24 : diff > 20 ? 12 : 6;

    const timer = setTimeout(() => {
      setDisplayedText((prev) => {
        const nextLen = Math.min(prev.length + step, targetRef.current.length);
        return targetRef.current.slice(0, nextLen);
      });
      onScrollToBottomRef.current?.();
    }, 50);

    return () => clearTimeout(timer);
  }, [displayedText, targetText, isLatest, isStreaming]);

  const activeStreaming = isStreaming || isProgressing;
  const authorName = formatBackendName(event.author);
  const { isSupported: isTtsSupported, isSpeaking, speakingId, toggleSpeak } = useTextToSpeech();
  const isSpeakingThis = isSpeaking && speakingId === event.id;

  return (
    <article
      className="chat-message chat-message-assistant group"
      aria-label="Agent reply"
      aria-busy={activeStreaming}
    >
      <div className="chat-assistant-header">
        <div className="flex items-center gap-2">
          <span className={`chat-assistant-avatar ${activeStreaming ? "animate-pulse" : ""}`}>
            <Icon name="robot" size={13} />
          </span>
          <span className="chat-assistant-name">{authorName}</span>
          {activeStreaming && (
            <span className="chat-streaming-badge flex items-center gap-1.5 font-mono text-[11px] text-accent font-medium">
              <span className="agent-wave text-accent scale-75 origin-left">
                <span /><span /><span /><span /><span />
              </span>
              <span>Streaming…</span>
            </span>
          )}
        </div>
        <div className="chat-assistant-actions">
          {!activeStreaming && (
            <>
              {isTtsSupported && (
                <button
                  type="button"
                  onClick={() => toggleSpeak(event.id, displayedText)}
                  className={`chat-action-btn ${isSpeakingThis ? "!opacity-100 text-accent font-medium" : ""}`}
                  aria-label={isSpeakingThis ? "Stop reading aloud" : "Read aloud"}
                  title={isSpeakingThis ? "Stop reading aloud" : "Read aloud (Text-to-Speech)"}
                >
                  <Icon
                    name={isSpeakingThis ? "volumeX" : "speaker"}
                    size={11}
                    className={isSpeakingThis ? "text-accent animate-pulse" : ""}
                  />
                  <span>{isSpeakingThis ? "Stop" : "Speak"}</span>
                </button>
              )}
              <button
                type="button"
                onClick={() => onCopy(event.id, event.text)}
                className="chat-action-btn"
                aria-label="Copy reply"
                title="Copy reply"
              >
                <Icon name={copied ? "check" : "copy"} size={11} />
                <span>{copied ? "Copied" : "Copy"}</span>
              </button>
              <span className="chat-message-time">
                <EventTime iso={event.created_at} />
              </span>
            </>
          )}
        </div>
      </div>

      {thinking && (
        <details className="chat-thought-block" open={activeStreaming || Boolean(thinking)}>
          <summary className="chat-thought-summary flex items-center gap-2">
            <Icon name="spark" size={12} className="text-accent shrink-0" />
            <span>Thought process</span>
            {activeStreaming && (
              <span className="ml-auto text-[10px] font-mono text-accent animate-pulse">
                thinking…
              </span>
            )}
          </summary>
          <div className="chat-thought-content">{thinking}</div>
        </details>
      )}

      <div className="chat-prose-container relative">
        {children(deferredDisplayedText)}
        {activeStreaming && (
          <span
            className="inline-block w-1.5 h-4 ml-0.5 bg-accent align-middle animate-pulse rounded-xs"
            aria-hidden="true"
          />
        )}
      </div>
    </article>
  );
}, areAssistantMessageCardPropsEqual);

export interface LiveActivity {
  id: string;
  label: string;
  icon: any;
  color: string;
  time?: string;
  command?: string;
  file?: string;
  output?: string;
  status?: string;
}

export function LiveAgentWorkingBubble({
  backend,
  statusText = "Working…",
  elapsedSeconds = 0,
  recentActivities = [],
  latestCommand,
  latestOutput,
  steps = [],
  stepCount,
  onOpenFile,
  onStop,
}: {
  backend: string;
  statusText?: string;
  elapsedSeconds?: number;
  recentActivities?: LiveActivity[];
  latestCommand?: string;
  latestOutput?: string;
  steps?: ThreadEvent[];
  stepCount?: number;
  onOpenFile?: (path: string, line?: number) => void;
  onStop?: () => void;
}) {
  const authorName = formatBackendName(backend);
  const [stepsOpen, setStepsOpen] = useState(false);
  const [selectedActivityId, setSelectedActivityId] = useState<string | null>(null);

  const selectedActivity = recentActivities.find((a) => a.id === selectedActivityId);
  const displayOutput = selectedActivity?.output || latestOutput;
  const displayCommand = selectedActivity?.command || latestCommand;
  const totalSteps = stepCount ?? steps.length;

  return (
    <article
      className="chat-message chat-message-assistant animate-fadeIn"
      aria-label="Agent is working"
      aria-busy="true"
    >
      <div className="chat-assistant-header">
        <div className="flex items-center gap-2">
          <span className="chat-assistant-avatar animate-pulse">
            <Icon name="robot" size={13} />
          </span>
          <span className="chat-assistant-name">{authorName}</span>
          <span className="chat-streaming-badge flex items-center gap-1.5 font-mono text-[11px] text-accent font-medium">
            <span className="agent-wave text-accent scale-75 origin-left">
              <span /><span /><span /><span /><span />
            </span>
            <span>{elapsedSeconds > 0 ? `Working for ${Math.floor(elapsedSeconds / 60)}m ${String(elapsedSeconds % 60).padStart(2, "0")}s` : statusText}</span>
          </span>
        </div>
        {onStop && (
          <button
            type="button"
            onClick={onStop}
            className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] font-mono text-muted hover:text-danger hover:bg-danger/10 border border-border/60 hover:border-danger/30 transition-colors cursor-pointer"
            title="Stop generation"
          >
            <Icon name="stop" size={11} />
            <span>Stop</span>
          </button>
        )}
      </div>

      <div className="mt-1 flex flex-col gap-2.5 rounded-xl border border-border/60 bg-surface/50 p-3.5 shadow-sm">
        {/* Status Line */}
        <div className="flex items-center gap-2.5 text-muted-strong font-mono text-[11.5px]">
          <span className="w-2 h-2 rounded-full bg-accent animate-ping shrink-0" />
          <span className="truncate flex-1 font-medium text-text">{statusText}</span>
          <span className="text-muted-subtle text-[10px] ml-auto shrink-0 font-mono">
            {totalSteps > 0 ? `${totalSteps} ${totalSteps === 1 ? "step" : "steps"}` : "Live execution"}
          </span>
        </div>

        {/* Recent Activities List */}
        {recentActivities.length > 0 && (
          <div className="flex flex-col gap-1 pt-1 font-mono text-[11px]">
            {recentActivities.slice(-4).map((act) => {
              const isSelected = act.id === selectedActivityId;
              const hasOutput = Boolean(act.output);
              return (
                <InteractiveRow
                  key={act.id}
                  interactive={hasOutput}
                  aria-expanded={isSelected}
                  onClick={() => hasOutput && setSelectedActivityId(isSelected ? null : act.id)}
                  className={`flex items-center gap-2 rounded px-1.5 py-1 transition-colors ${
                    hasOutput ? "cursor-pointer hover:bg-white/[0.03]" : ""
                  } ${isSelected ? "bg-white/[0.04] text-text" : "text-muted-strong"}`}
                  title={act.command || act.label}
                >
                  <Icon name={act.icon} size={12} className={act.color} />
                  <span className="truncate flex-1 font-sans text-[11.5px]">{act.label}</span>
                  {hasOutput && (
                    <span className="text-[9.5px] font-mono px-1 py-0.2 rounded bg-surface/80 text-muted-subtle border border-border/40">
                      output
                    </span>
                  )}
                  {act.time && <span className="text-[10px] text-muted-subtle ml-auto shrink-0 font-mono">{act.time}</span>}
                </InteractiveRow>
              );
            })}
          </div>
        )}

        {/* Live Output Preview (Intermediate Output) */}
        {displayOutput && (
          <div className="rounded-lg border border-border/70 bg-[#080808] p-2.5 font-mono text-[11px] shadow-inner space-y-1.5" data-testid="live-output-preview">
            <div className="flex items-center justify-between text-[10px] text-muted border-b border-border/40 pb-1">
              <div className="flex items-center gap-1.5 min-w-0">
                <Icon name="terminal" size={11} className="text-accent shrink-0" />
                <span className="font-semibold text-text truncate max-w-[320px]">{displayCommand || "Command Output"}</span>
              </div>
              <span className="text-[9px] uppercase font-mono tracking-wider text-muted-subtle shrink-0">Live Output</span>
            </div>
            <pre className="max-h-44 overflow-y-auto whitespace-pre-wrap text-muted-strong text-[10.5px] leading-relaxed scrollbar-thin">
              {displayOutput.length > 2500 ? `…\n${displayOutput.slice(-2500)}` : displayOutput}
            </pre>
          </div>
        )}

        {/* Expandable Step Explorer */}
        {steps.length > 0 && (
          <div className="border-t border-border/30 pt-1.5">
            <button
              type="button"
              onClick={() => setStepsOpen(!stepsOpen)}
              className="flex w-full items-center justify-between rounded px-1.5 py-1 text-[11px] font-medium text-muted hover:text-text hover:bg-white/[0.02] transition-colors cursor-pointer select-none"
            >
              <div className="flex items-center gap-1.5">
                <Icon name="spark" size={11} />
                <span>All steps ({totalSteps})</span>
              </div>
              <Icon
                name="chevR"
                size={10}
                className={`transition-transform duration-150 ${stepsOpen ? "rotate-90" : ""} text-muted-subtle`}
              />
            </button>
            {stepsOpen && (
              <div className="mt-1 max-h-72 overflow-y-auto rounded-lg border border-border/40 bg-bg/50 p-2">
                <StepExplorer
                  disclosure={false}
                  running={true}
                  events={steps}
                  onOpenFile={onOpenFile}
                />
              </div>
            )}
          </div>
        )}
      </div>
    </article>
  );
}
