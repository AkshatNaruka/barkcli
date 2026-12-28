import React, { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";
import type { Components } from "react-markdown";
import { LazyMarkdown } from "../components/LazyMarkdown";
import type { Card, ThreadEvent, ThreadDetail, RunRecord, ProviderStatus, ProjectSnapshot } from "../lib/types";
import { AccessibleDialog } from "../components/AccessibleDialog";

const threadDetailCache = new Map<string, ThreadDetail>();

function threadCacheKey(threadId: string, _boardName?: string, _scope?: string): string {
  // Thread content is global and resolved by the server across projects.
  // Keying by id alone keeps a previously opened thread instant when the user
  // switches checkouts, instead of flashing a skeleton on every click.
  return threadId;
}

/** @internal test-only: clears the module thread detail cache. */
export function clearThreadDetailCache(): void {
  threadDetailCache.clear();
}

const QUIET_EVENT_KINDS = new Set([
  "run_status",
  "context_compiled",
  "usage",
  "log",
  "run_started",
  "session",
  "tool_call",
  "file_change",
  "gate",
  "diff",
  "merge",
  "contribution",
]);

function isLowImportanceThreadEvent(event: ThreadEvent): boolean {
  const text = (event.text || "").trim().toLowerCase();
  if (text === "context primed" || text === "context loaded") return true;
  // Keep the main chat clean: technical telemetry lives in the collapsed
  // "Technical activity" section, not as chat bubbles.
  if (QUIET_EVENT_KINDS.has(event.kind)) return true;
  return false;
}
import {
  fetchThread,
  postThreadMessage,
  startThreadChat,
  stopThreadChat,
  approveRun,
  streamThreadUrl,
  startThreadRun,
  startThreadBuild,
  stopRun,
  verifyContribution,
  gitCommit,
  mergeRun,
  openInEditor,
  answerThreadQuestion,
} from "../lib/api";
import { notify as desktopNotify, revealProject } from "../lib/desktop";
import { activeChatTurn, useComposerMode } from "../lib/composer";
import { isSimpleQuestion } from "../lib/intent";
import { Icon } from "../components/Icon";
import { relativeTime, formatElapsed } from "../lib/threads";
import { isDemoMode } from "../lib/demoMode";
import { navigate, updateRouteState } from "../lib/hashnav";
import { ThreadComposer } from "./ThreadComposer";
import {
  formatFileSize,
  formatPromptWithAttachments,
  extractAttachmentsFromEvent,
  type PromptAttachment,
} from "../lib/attachments";
import { AssistantMessageCard, LiveAgentWorkingBubble, useElapsedSeconds } from "./AssistantMessageCard";
import { StepExplorer, parseStepEvent, stepSummary } from "./StepExplorer";
import { DiffSummaryCard } from "./DiffSummaryCard";
import { QueuedMessagesPanel, type QueuedMessage } from "./QueuedMessagesPanel";
import { CodeBlock } from "./CodeBlock";
import { ExecutionTimeline } from "../components/ExecutionTimeline";
import { RunReviewCard } from "./RunReviewCard";
import { useAgentSelection } from "../lib/useAgentSelection";
import { useDraft } from "../lib/drafts";
import { loadGeneralSettings } from "../lib/appSettings";
import { runLabel, checkState, checksPassed, isActiveRun } from "../lib/run-state";
import type { ThreadActionTarget } from "../shell/ThreadActionsMenu";
import { ThreadContextPopover } from "./ThreadContextPopover";
import { ThreadTerminalDrawer } from "./ThreadTerminalDrawer";
import { openInbuiltBrowser } from "../lib/inbuiltBrowser";
import { ThreadGutterTimeline } from "./ThreadGutterTimeline";
import { QuestionDock } from "./QuestionDock";
import { pendingQuestion } from "../lib/threadQuestions";

interface ThreadPaneProps {
  scope?: string;
  project?: ProjectSnapshot | null;
  onThreadChange?: (thread: ThreadDetail | null) => void;
  threadId: string | null;
  boardName?: string;
  inspectorOpen?: boolean;
  terminalDrawerOpen?: boolean;
  onToggleTerminalDrawer?: () => void;
  onSelectCard?: (card: Card) => void;
  onOpenInspector?: () => void;
  onReview?: () => void;
  onRefreshInbox?: () => void;
  onThreadMenu?: (target: ThreadActionTarget, x: number, y: number) => void;
}

const MESSAGE_KINDS = new Set(["user", "answer", "assistant", "assistant_delta", "plan_proposed", "plan_approved", "question", "approval_requested", "merge"]);
function isMessage(event: ThreadEvent): boolean {
  return MESSAGE_KINDS.has(event.kind) || (event.kind === "run_failed" && (!event.run_id || event.run_id.startsWith("chat_")));
}

function formatErrorMessage(text: string): React.ReactNode {
  const urlRegex = /(https?:\/\/[^\s)]+)/g;
  const parts = text.split(urlRegex);
  return parts.map((part, i) => {
    if (part.match(urlRegex)) {
      return (
        <a
          key={i}
          href={part}
          onClick={(e) => {
            e.preventDefault();
            openInbuiltBrowser(part);
          }}
          className="text-accent-text underline underline-offset-2 hover:opacity-80 break-all cursor-pointer"
        >
          {part}
        </a>
      );
    }
    return part;
  });
}

const PROSE_DISALLOWED_ELEMENTS = ["img"];

/** Render provider replies as readable prose and code without raw HTML or remote images. */
const Prose = React.memo(function Prose({
  text,
  onRunCommand,
}: {
  text: string;
  onRunCommand?: (cmd: string) => void;
}) {
  const components = useMemo<Components>(
    () => ({
      a: ({ node, children, href, ...props }) => (
        <a
          {...props}
          href={href}
          onClick={(e) => {
            if (href && (href.startsWith("http://") || href.startsWith("https://") || href.startsWith("localhost"))) {
              e.preventDefault();
              openInbuiltBrowser(href);
            }
          }}
          className="cursor-pointer"
        >
          {children}
        </a>
      ),
      pre: ({ node, children, ...props }) => (
        <CodeBlock onRun={onRunCommand} {...props}>
          {children}
        </CodeBlock>
      ),
      code: ({ node, className, children, ...props }) => {
        const isInline = !className;
        if (isInline) {
          return (
            <code className="chat-inline-code" {...props}>
              {children}
            </code>
          );
        }
        return (
          <code className={className} {...props}>
            {children}
          </code>
        );
      },
    }),
    [onRunCommand]
  );

  return (
    <div className="chat-prose">
      <LazyMarkdown
        gfm
        skipHtml
        disallowedElements={PROSE_DISALLOWED_ELEMENTS}
        components={components}
      >
        {text}
      </LazyMarkdown>
    </div>
  );
});

function EventTime({ iso }: { iso: string }) {
  const date = new Date(iso);
  const absolute = date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return (
    <time
      dateTime={iso}
      className="font-mono text-[9.5px] text-muted/65 tabular-nums"
      title={date.toLocaleString()}
    >
      {absolute} · {relativeTime(iso)}
    </time>
  );
}

function splitThinkingContent(text: string): { thinking: string | null; body: string } {
  const match = /<think(?:ing)?>([\s\S]*?)(?:<\/think(?:ing)?>|$)/i.exec(text);
  if (!match) return { thinking: null, body: text };
  const thinking = match[1].trim();
  const body = text.replace(/<think(?:ing)?>[\s\S]*?(?:<\/think(?:ing)?>|$)/i, "").trim();
  return { thinking: thinking || null, body };
}

const EMPTY_EVENTS: ThreadEvent[] = [];
const EMPTY_RUNS: RunRecord[] = [];

function nonDeltaEventsEqual(a: ThreadEvent[], b: ThreadEvent[]): boolean {
  let i = 0;
  let j = 0;
  while (true) {
    while (i < a.length && a[i].kind === "assistant_delta") i++;
    while (j < b.length && b[j].kind === "assistant_delta") j++;
    if (i === a.length && j === b.length) return true;
    if (i === a.length || j === b.length) return false;
    if (a[i].id !== b[j].id || a[i].kind !== b[j].kind || a[i].seq !== b[j].seq) {
      return false;
    }
    i++;
    j++;
  }
}

function shouldNotifyThreadChange(
  prev: ThreadDetail | null,
  next: ThreadDetail | null
): boolean {
  if (prev === next) return false;
  if (!prev || !next) return true;
  if (prev.id !== next.id) return true;
  if (prev.card !== next.card) return true;
  if (prev.runs !== next.runs) return true;
  return !nonDeltaEventsEqual(prev.events || EMPTY_EVENTS, next.events || EMPTY_EVENTS);
}

const UserMessageCard = React.memo(function UserMessageCard({
  event,
  copied,
  onCopy,
  onReuse,
}: {
  event: ThreadEvent;
  copied: boolean;
  onCopy: (id: string, text: string) => void;
  onReuse: (text: string) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const [lightboxImg, setLightboxImg] = useState<{ src: string; name: string } | null>(null);

  const attachments = useMemo(() => extractAttachmentsFromEvent(event), [event]);

  // Strip attached files block from raw displayText so the message bubble looks clean
  const rawText = event.text;
  const primaryText = rawText.includes("\n\n--- Attached Files")
    ? rawText.split("\n\n--- Attached Files")[0]
    : rawText;

  const isLong = primaryText.length > 500 || primaryText.split("\n").length > 7;

  let displayText = primaryText;
  if (isLong && !expanded) {
    const lines = primaryText.split("\n");
    if (lines.length > 7) {
      displayText = lines.slice(0, 6).join("\n") + "…";
    } else {
      displayText = primaryText.slice(0, 400) + "…";
    }
  }

  return (
    <article
      key={`${event.id}:${event.seq}`}
      id={`thread-event-${event.id}`}
      className="chat-message chat-message-user group"
      aria-label="Your message"
    >
      <div className="chat-user-header">
        <span className="chat-user-author">You</span>
        <div className="chat-user-actions">
          <button
            type="button"
            onClick={() => onReuse(event.text)}
            className="chat-action-btn"
            aria-label="Reuse prompt"
            title="Reuse in composer"
          >
            <Icon name="pencil" size={11} />
            <span>Reuse</span>
          </button>
          <button
            type="button"
            onClick={() => onCopy(event.id, event.text)}
            className="chat-action-btn"
            aria-label="Copy prompt"
            title="Copy prompt"
          >
            <Icon name={copied ? "check" : "copy"} size={11} />
            <span>{copied ? "Copied" : "Copy"}</span>
          </button>
          <span className="chat-message-time">
            <EventTime iso={event.created_at} />
          </span>
        </div>
      </div>
      <div className="chat-user-text">
        {displayText}
        {isLong && (
          <div>
            <button
              type="button"
              className="chat-user-toggle"
              onClick={() => setExpanded((val) => !val)}
            >
              {expanded ? "Show less" : "Show more"}
            </button>
          </div>
        )}

        {attachments.length > 0 && (
          <div className="chat-user-attachments mt-2.5 pt-2 border-t border-border/40 flex flex-wrap gap-2">
            {attachments.map((att) => (
              <div
                key={att.id}
                className="chat-attachment-chip flex items-center gap-1.5 rounded-lg border border-border/60 bg-surface/70 px-2 py-1 text-[11px] shadow-2xs hover:bg-surface transition-colors"
              >
                {att.isImage && att.dataUrl ? (
                  <button
                    type="button"
                    onClick={() => setLightboxImg({ src: att.dataUrl!, name: att.name })}
                    className="cursor-zoom-in"
                    title={`View ${att.name}`}
                  >
                    <img
                      src={att.dataUrl}
                      alt={att.name}
                      className="h-6 w-6 rounded object-cover border border-border/40 hover:opacity-90"
                    />
                  </button>
                ) : (
                  <Icon name={att.isImage ? "image" : "file"} size={12} className="text-muted/80 shrink-0" />
                )}
                <span className="font-mono text-[11px] text-text font-medium max-w-[160px] truncate" title={att.name}>
                  {att.name}
                </span>
                <span className="font-mono text-[9px] text-muted/60">
                  {formatFileSize(att.size)}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>

      {lightboxImg && (
        <AccessibleDialog
          label="Image Preview"
          onClose={() => setLightboxImg(null)}
          className="bark-dialog-frameless"
          scrimClassName="bg-black/75 backdrop-blur-xs p-4"
        >
          <div className="relative max-h-[90vh] max-w-[90vw] overflow-hidden rounded-xl bg-surface border border-border p-2 shadow-2xl">
            <div className="flex items-center justify-between pb-2 px-2 border-b border-border/50">
              <span className="font-mono text-[12px] font-medium text-text truncate max-w-[300px]">
                {lightboxImg.name}
              </span>
              <button
                type="button"
                onClick={() => setLightboxImg(null)}
                className="rounded p-1 text-muted hover:text-text hover:bg-card"
                aria-label="Close image preview"
              >
                <Icon name="x" size={14} />
              </button>
            </div>
            <img
              src={lightboxImg.src}
              alt={lightboxImg.name}
              className="mt-2 max-h-[80vh] max-w-[85vw] rounded-lg object-contain mx-auto"
            />
          </div>
        </AccessibleDialog>
      )}
    </article>
  );
});

/**
 * Providers stream assistant text as many small deltas. Render one bubble per
 * turn instead of one bubble per token, and let the final message replace the
 * streaming bubble.
 */
function coalesceAssistantEvents(events: ThreadEvent[]): ThreadEvent[] {
  const out: ThreadEvent[] = [];
  for (const event of events) {
    if (event.kind === "assistant_delta") {
      const key = event.turn_id || event.run_id || "";
      const last = out[out.length - 1];
      if (
        key &&
        last?.kind === "assistant_delta" &&
        (last.turn_id || last.run_id || "") === key
      ) {
        out[out.length - 1] = {
          ...last,
          text: `${last.text}${event.text}`,
          created_at: event.created_at,
        };
        continue;
      }
      out.push(event);
      continue;
    }
    if (event.kind === "assistant") {
      const key = event.turn_id || event.run_id || "";
      const last = out[out.length - 1];
      if (
        key &&
        last?.kind === "assistant_delta" &&
        (last.turn_id || last.run_id || "") === key
      ) {
        out[out.length - 1] = event;
        continue;
      }
    }
    out.push(event);
  }
  return out;
}

function RunSummaryCard({ run, busy, onVerify, onBuildOn }: {
  run: RunRecord; busy: boolean; onVerify: () => void; onBuildOn: () => void;
}) {
  return (
    <section className="run-summary-compact" aria-label={`Run ${run.ordinal}`}>
      <details className="run-summary-technical">
        <summary>Run details · Attempt {run.ordinal} · {run.provider}</summary>
        <dl>
          <dt>Status</dt><dd>{checkState(run.gate).label}</dd>
          <dt>Branch</dt><dd>{run.branch || "Not created"}</dd>
          <dt>Worktree</dt><dd>{run.worktree || "Not created"}</dd>
          <dt>Agent / model</dt><dd>{run.provider} / {run.model || "CLI default"}</dd>
        </dl>
      </details>
      <div className="flex flex-wrap gap-2 mt-2">
        {checksPassed(run.gate) && <button className="bark-button" onClick={onVerify} disabled={busy}>Independently verify</button>}
        {!isActiveRun(run) && run.status !== "merged" && <button className="bark-button" onClick={onBuildOn} disabled={busy}>Build on this run</button>}
      </div>
    </section>
  );
}

function ElapsedTimeLabel({ active }: { active: boolean }) {
  const elapsedSeconds = useElapsedSeconds(active);
  if (!active || elapsedSeconds <= 0) return null;
  return <span className="font-mono text-[10px] text-muted">{formatElapsed(elapsedSeconds)}</span>;
}

function WorkingBubbleWithTimer({
  active,
  ...props
}: Omit<React.ComponentProps<typeof LiveAgentWorkingBubble>, "elapsedSeconds"> & {
  active: boolean;
}) {
  const elapsedSeconds = useElapsedSeconds(active);
  return <LiveAgentWorkingBubble {...props} elapsedSeconds={elapsedSeconds} />;
}

interface ThreadComposerHandle {
  setDraft: (value: string, options?: { focus?: boolean; onlyIfEmpty?: boolean }) => void;
  focus: () => void;
}

interface ThreadComposerContainerProps {
  scope: string;
  threadKey: string;
  mode: React.ComponentProps<typeof ThreadComposer>["mode"];
  onModeChange: React.ComponentProps<typeof ThreadComposer>["onModeChange"];
  agent: React.ComponentProps<typeof ThreadComposer>["agent"];
  attachments: PromptAttachment[];
  onAttachmentsChange: (attachments: PromptAttachment[]) => void;
  onSubmitText: (rawText: string, setDraft: (next: string) => void) => Promise<void> | void;
  showSuggestions?: boolean;
  onQueueText: (text: string) => void;
  onAction: (action: string) => void;
  busy?: boolean;
  error?: string | null;
  active?: boolean;
  onStop?: () => void;
}

const ThreadComposerContainer = React.memo(
  React.forwardRef<ThreadComposerHandle, ThreadComposerContainerProps>(
    function ThreadComposerContainer(
      {
        scope,
        threadKey,
        mode,
        onModeChange,
        agent,
        attachments,
        onAttachmentsChange,
        onSubmitText,
        showSuggestions,
        onQueueText,
        onAction,
        busy,
        error,
        active,
        onStop,
      },
      ref
    ) {
      const [input, setInput] = useDraft(scope, threadKey);
      const inputRef = useRef(input);
      inputRef.current = input;

      useImperativeHandle(
        ref,
        () => ({
          setDraft(value: string, options?: { focus?: boolean; onlyIfEmpty?: boolean }) {
            if (options?.onlyIfEmpty && inputRef.current.trim()) {
              if (options.focus) {
                document.querySelector<HTMLTextAreaElement>('[data-testid="thread-composer"]')?.focus();
              }
              return;
            }
            setInput(value);
            if (options?.focus) {
              document.querySelector<HTMLTextAreaElement>('[data-testid="thread-composer"]')?.focus();
            }
          },
          focus() {
            document.querySelector<HTMLTextAreaElement>('[data-testid="thread-composer"]')?.focus();
          },
        }),
        [setInput]
      );

      const handleSubmit = useCallback(() => {
        void onSubmitText(inputRef.current, setInput);
      }, [onSubmitText, setInput]);

      const handleQueue = useCallback(() => {
        const text = inputRef.current.trim();
        if (!text) return;
        onQueueText(text);
        setInput("");
      }, [onQueueText, setInput]);

      return (
        <ThreadComposer
          value={input}
          onChange={setInput}
          mode={mode}
          onModeChange={onModeChange}
          agent={agent}
          attachments={attachments}
          onAttachmentsChange={onAttachmentsChange}
          onSubmit={handleSubmit}
          showSuggestions={showSuggestions}
          onQueue={handleQueue}
          onAction={onAction}
          busy={busy}
          error={error}
          active={active}
          onStop={onStop}
        />
      );
    }
  )
);

export function ThreadPane({
  scope = "current-project",
  project,
  onThreadChange,
  threadId,
  boardName,
  inspectorOpen,
  terminalDrawerOpen,
  onToggleTerminalDrawer,
  onSelectCard,
  onOpenInspector,
  onReview,
  onRefreshInbox,
  onThreadMenu,
}: ThreadPaneProps) {
  const [thread, setThread] = useState<ThreadDetail | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const composerRef = useRef<ThreadComposerHandle>(null);
  const [attachments, setAttachments] = useState<PromptAttachment[]>([]);
  const agent = useAgentSelection(scope);
  const { backend, role, setRole, providers, model } = agent;
  const [connectionError, setConnectionError] = useState(false);
  const [activityOpen, setActivityOpen] = useState(false);
  const [newOutput, setNewOutput] = useState(false);
  const stickToBottom = useRef(true);
  const sendLock = useRef(false);
  const pendingBuild = useRef<string | null>(null);
  const runLock = useRef(false);
  const selectionRestored = useRef(false);
  const [chatMode, setChatMode] = useComposerMode(scope);
  const [sendError, setSendError] = useState<string | null>(null);
  const [chatBusy, setChatBusy] = useState(false);
  useEffect(() => { setShowAllEvents(false); }, [threadId]);
  const [gitMenuOpen, setGitMenuOpen] = useState(false);
  const [queuedMessages, setQueuedMessages] = useState<QueuedMessage[]>([]);
  const [approvalBusyId, setApprovalBusyId] = useState<string | null>(null);
  const [dismissedQuestionId, setDismissedQuestionId] = useState<string | null>(null);
  const [answeringQuestion, setAnsweringQuestion] = useState(false);
  const [answerError, setAnswerError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [actionStatus, setActionStatus] = useState<string | null>(null);
  const [startingRun, setStartingRun] = useState(false);
  const [runBusyId, setRunBusyId] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [threadContextOpen, setThreadContextOpen] = useState(false);
  const [localTerminalDrawerOpen, setLocalTerminalDrawerOpen] = useState(false);
  const isTerminalOpen = terminalDrawerOpen ?? localTerminalDrawerOpen;
  const toggleTerminalDrawer = onToggleTerminalDrawer ?? (() => setLocalTerminalDrawerOpen((prev) => !prev));
  const pendingAgentQuestion = useMemo(
    () => (thread ? pendingQuestion(thread.events) : null),
    [thread]
  );

  useEffect(() => {
    if (!pendingAgentQuestion) return;
    setDismissedQuestionId(null);
    setAnswerError(null);
  }, [pendingAgentQuestion?.eventId]);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement)?.tagName;
      const isInput = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || (e.target as HTMLElement)?.isContentEditable;
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "j") {
        e.preventDefault();
        toggleTerminalDrawer();
      } else if ((e.metaKey || e.ctrlKey) && e.altKey && e.key.toLowerCase() === "b") {
        e.preventDefault();
        onOpenInspector?.();
      }
    };
    const handleEventToggle = () => toggleTerminalDrawer();
    window.addEventListener("keydown", handleKeyDown);
    window.addEventListener("bark-toggle-terminal-drawer", handleEventToggle);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
      window.removeEventListener("bark-toggle-terminal-drawer", handleEventToggle);
    };
  }, [onOpenInspector, toggleTerminalDrawer]);

  const messagesEndRef = useRef<HTMLDivElement>(null);
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const selectCardRef = useRef(onSelectCard);
  const refreshInboxRef = useRef(onRefreshInbox);

  const handleCopyText = useCallback((id: string, text: string) => {
    navigator.clipboard?.writeText(text).then(() => {
      setCopiedId(id);
      window.setTimeout(() => setCopiedId(null), 2000);
    });
  }, []);

  const handleScrollToBottom = useCallback(() => {
    if (stickToBottom.current) {
      messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
    }
  }, []);

  const setComposerInput = useCallback((value: string) => {
    composerRef.current?.setDraft(value);
  }, []);

  const renderAssistantProse = useCallback(
    (textToRender: string) => <Prose text={textToRender} onRunCommand={setComposerInput} />,
    [setComposerInput]
  );

  const handleReusePrompt = useCallback((text: string) => {
    composerRef.current?.setDraft(text, { focus: true });
  }, []);

  const handleRetryWith = (provider: string, targetModel: string) => {
    agent.selectChoice(provider, targetModel);
    const lastUserText = [...(thread?.events || [])]
      .reverse()
      .find((e) => e.kind === "user")?.text;
    if (lastUserText) {
      composerRef.current?.setDraft(lastUserText, { focus: true, onlyIfEmpty: true });
    } else {
      composerRef.current?.focus();
    }
  };

  const handleRetryLastPrompt = () => {
    const lastUserText = [...(thread?.events || [])]
      .reverse()
      .find((e) => e.kind === "user")?.text;
    if (lastUserText) {
      composerRef.current?.setDraft(lastUserText, { focus: true });
    } else {
      composerRef.current?.focus();
    }
  };

  useEffect(() => {
    selectCardRef.current = onSelectCard;
    refreshInboxRef.current = onRefreshInbox;
  }, [onSelectCard, onRefreshInbox]);

  const lastNotifiedThreadRef = useRef<ThreadDetail | null>(null);
  useEffect(() => {
    if (!shouldNotifyThreadChange(lastNotifiedThreadRef.current, thread)) return;
    lastNotifiedThreadRef.current = thread;
    onThreadChange?.(thread);
  }, [thread, onThreadChange]);

  useEffect(() => {
    if (threadId && thread) threadDetailCache.set(threadCacheKey(threadId, boardName, scope), thread);
  }, [threadId, thread, boardName, scope]);

  useEffect(() => {
    if (stickToBottom.current) messagesEndRef.current?.scrollIntoView({ behavior: "auto" });
    else setNewOutput(true);
  }, [thread?.events, chatBusy]);

  useEffect(() => {
    if (!threadId) return;
    stickToBottom.current = true;
    setNewOutput(false);
    const id = window.requestAnimationFrame(() => {
      messagesEndRef.current?.scrollIntoView({ behavior: "auto", block: "end" });
    });
    return () => window.cancelAnimationFrame(id);
  }, [threadId]);

  useEffect(() => {
    if (!threadId) {
      setThread(null);
      setLoadError(false);
      setLoading(false);
      return;
    }
    let cancelled = false;
    const key = threadCacheKey(threadId, boardName, scope);
    const cached = threadDetailCache.get(key);
    if (cached) {
      setThread(cached);
      setLoading(false);
      setLoadError(false);
      const turn = activeChatTurn(cached.events || []);
      setChatBusy(Boolean(turn));
    } else {
      setThread(null);
      setLoadError(false);
      setLoading(true);
      setChatBusy(false);
    }
    fetchThread(threadId, boardName)
      .then((data) => {
        if (cancelled) return;
        if (data) threadDetailCache.set(key, data);
        setThread(data);
        if (!selectionRestored.current && data) {
          const choice = [...data.events].reverse().find((event) => event.kind === "user" && event.data?.backend && event.data.backend !== "board");
          if (choice) agent.restoreChoice(choice.data!.backend, choice.data!.model || "");
          selectionRestored.current = true;
        }
        const turn = activeChatTurn(data?.events || []);
        setChatBusy(Boolean(turn));
        if (data?.card) {
          selectCardRef.current?.(data.card);
          const cardRole = data.card.labels
            ?.find((label) => label.startsWith("role:"))
            ?.slice(5);
          if (cardRole) setRole(cardRole);
        }
        if (!data) {
          // The thread was deleted or moved. A cached detail must not leave
          // a blank pane with no explanation.
          threadDetailCache.delete(key);
          setLoadError(true);
        }
      })
      .catch(() => {
        if (!cancelled && !threadDetailCache.has(key)) setLoadError(true);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [threadId, boardName, reloadKey]);

  useEffect(() => {
    const turn = activeChatTurn(thread?.events || []);
    setChatBusy(Boolean(turn));
  }, [thread?.events]);

  useEffect(() => {
    if (!threadId || isDemoMode()) return;
    const url = streamThreadUrl(threadId);
    let eventSource: EventSource | null = null;
    let disposed = false;
    let refreshing = false;
    let refreshAgain = false;
    const refreshSnapshot = async () => {
      if (refreshing) { refreshAgain = true; return; }
      refreshing = true;
      try {
        do {
          refreshAgain = false;
          const next = await fetchThread(threadId, boardName);
          if (!disposed && next) setThread(next);
        } while (!disposed && refreshAgain);
      } finally { refreshing = false; }
    };
    try {
      eventSource = new EventSource(url);
      eventSource.onopen = () => { setConnectionError(false); void refreshSnapshot(); };
      eventSource.onerror = () => setConnectionError(true);
      eventSource.onmessage = (event) => {
        if (disposed) return;
        try {
          const parsed: ThreadEvent = JSON.parse(event.data);
          if (!parsed?.id) return;
          setThread((prev) => {
            if (!prev) return prev;
            if (prev.events.some((e) => e.id === parsed.id)) return prev;
            return { ...prev, events: [...prev.events, parsed] };
          });
          if (
            parsed.kind === "run_started" ||
            parsed.kind === "run_completed" ||
            parsed.kind === "run_failed" ||
            parsed.kind === "run_interrupted" ||
            parsed.kind === "gate" ||
            parsed.kind === "diff" ||
            parsed.kind === "merge"
          ) {
            void refreshSnapshot();
          }
          if (
            (parsed.kind === "run_completed" ||
              parsed.kind === "run_failed" ||
              parsed.kind === "chat_done" ||
              parsed.kind === "question") &&
            typeof document !== "undefined" &&
            document.hidden &&
            loadGeneralSettings().notifications
          ) {
            void desktopNotify(
              "Bark",
              parsed.kind === "run_failed"
                ? parsed.text || "An agent run failed."
                : parsed.kind === "question"
                  ? parsed.text || "An agent needs your input."
                  : "An agent finished and is ready for review."
            );
          }
          if (
            !["assistant", "assistant_delta", "tool_call", "usage", "log"].includes(
              parsed.kind
            )
          ) {
            refreshInboxRef.current?.();
          }
        } catch {
          // Heartbeats and non-JSON frames are not events.
        }
      };
    } catch {
      // EventSource is an enhancement; the REST snapshot still works.
    }
    return () => { disposed = true; eventSource?.close(); };
  }, [threadId, boardName]);

  const handleComposerAction = (action: string) => {
    if (action === "gate") {
      if (latestRun) void handleVerifyRun(latestRun);
      else setActionStatus("No active run to verify yet. Start a build first.");
    } else if (action === "diff") {
      if (!inspectorOpen) onOpenInspector?.();
      updateRouteState({ panel: "changes" });
    } else if (action === "context") {
      if (!inspectorOpen) onOpenInspector?.();
      updateRouteState({ panel: "context" });
    } else if (action === "review") {
      if (onReview) onReview();
      else {
        if (!inspectorOpen) onOpenInspector?.();
        updateRouteState({ panel: "changes" });
      }
    } else if (action === "help") {
      setActionStatus(
        "Available slash commands: /build, /plan, /ask, /claude, /opencode, /codex, /agent, /tdd, /mvp, /review, /security, /refactor, /skills, /gate, /diff, /context, /doctor, /clear, /help"
      );
    }
  };

  /**
   * Answer the dock's question, then resume the agent.
   *
   * The answer is persisted server-side first (append-only), so closing the app
   * loses nothing. The continuation turn is hidden from the transcript because
   * the `answer` event above already shows what the user said.
   */
  const handleAnswerQuestion = async (payload: {
    answers?: string[][];
    secrets?: Array<{ key: string; value: string }>;
  }) => {
    if (!threadId || !pendingAgentQuestion) return;
    setAnsweringQuestion(true);
    setAnswerError(null);
    try {
      const result = await answerThreadQuestion(threadId, {
        ...payload,
        question_event_id: pendingAgentQuestion.eventId,
      });
      if (!result?.ok) {
        setAnswerError("Could not send that answer. Check the local server and try again.");
        return;
      }
      setDismissedQuestionId(pendingAgentQuestion.eventId);
      // A `bark-secret` answer may have configured credentials. Re-probe so
      // the composer only offers providers confirmed working.
      agent.recheck();
      window.dispatchEvent(new Event("bark-providers-changed"));
      const refreshed = await fetchThread(threadId, boardName);
      if (refreshed) setThread(refreshed);
      refreshInboxRef.current?.();
      const resume = (result.resume_text || "").trim();
      if (!resume) return;
      const provider = backend === "claude" ? "claude-code" : backend;
      setChatBusy(true);
      // The question is emitted just before the previous turn writes
      // `chat_done`, so the thread can still look busy for a moment. Retry
      // briefly instead of leaving the user with a dangling answer.
      let started = await startThreadChat(threadId, {
        text: resume,
        provider,
        model: model.trim() || undefined,
        board: boardName,
        skip_user_event: true,
      });
      for (let attempt = 0; !started && attempt < 3; attempt += 1) {
        await new Promise((resolve) => window.setTimeout(resolve, 700));
        started = await startThreadChat(threadId, {
          text: resume,
          provider,
          model: model.trim() || undefined,
          board: boardName,
          skip_user_event: true,
        });
      }
      if (!started) {
        setChatBusy(false);
        setActionStatus("Answer saved. Send a follow-up message to continue.");
        return;
      }
      stickToBottom.current = true;
      const after = await fetchThread(threadId, boardName);
      if (after) setThread(after);
    } catch (error) {
      setAnswerError(error instanceof Error ? error.message : "Could not send that answer.");
    } finally {
      setAnsweringQuestion(false);
    }
  };

  const handleSendMessage = async (rawInput: string, setInput: (next: string) => void) => {
    let text = rawInput.trim();
    if ((!text && attachments.length === 0) || !threadId || submitting || chatBusy || activeRun || sendLock.current) return;

    let targetMode = chatMode;

    if (text.startsWith("/")) {
      const parts = text.split(/\s+/);
      const commandName = parts[0].toLowerCase();
      const restText = text.slice(parts[0].length).trim();

      if (commandName === "/build") {
        setChatMode("build");
        targetMode = "build";
        text = restText;
        if (!text) {
          setInput("");
          return;
        }
      } else if (commandName === "/plan") {
        setChatMode("plan");
        targetMode = "plan";
        text = restText;
        if (!text) {
          setInput("");
          return;
        }
      } else if (commandName === "/ask") {
        setChatMode("ask");
        targetMode = "ask";
        text = restText;
        if (!text) {
          setInput("");
          return;
        }
      } else if (commandName === "/claude" || commandName === "/claude-code") {
        agent.restoreChoice("claude-code", "");
        setActionStatus("Switched agent to Claude Code");
        setInput(restText);
        if (!restText) return;
        text = restText;
      } else if (commandName === "/opencode") {
        agent.restoreChoice("opencode", "");
        setActionStatus("Switched agent to OpenCode");
        setInput(restText);
        if (!restText) return;
        text = restText;
      } else if (commandName === "/codex" || commandName === "/openai") {
        agent.restoreChoice("codex", "");
        setActionStatus("Switched agent to OpenAI Codex");
        setInput(restText);
        if (!restText) return;
        text = restText;
      } else if (commandName === "/agent") {
        setInput("");
        document.querySelector<HTMLButtonElement>(".agent-trigger")?.click();
        return;
      } else if (commandName === "/tdd") {
        setChatMode("build");
        targetMode = "build";
        text = restText ? `[TDD Red-Green-Refactor]: ${restText}` : "";
        if (!text) {
          setInput("/tdd ");
          return;
        }
      } else if (commandName === "/mvp") {
        setChatMode("build");
        targetMode = "build";
        text = restText ? `[MVP pattern]: ${restText}` : "";
        if (!text) {
          setInput("/mvp ");
          return;
        }
      } else if (commandName === "/security") {
        setChatMode("build");
        targetMode = "build";
        text = restText
          ? `[Security Audit]: ${restText}`
          : "Audit codebase for vulnerabilities, exposed secrets, and unhandled security boundaries.";
      } else if (commandName === "/refactor") {
        setChatMode("build");
        targetMode = "build";
        text = restText ? `[Refactor workflow]: ${restText}` : "";
        if (!text) {
          setInput("/refactor ");
          return;
        }
      } else if (commandName === "/skills") {
        setInput("");
        navigate("operations", { tool: "skills" });
        return;
      } else if (commandName === "/gate" || commandName === "/test") {
        setInput("");
        if (latestRun) void handleVerifyRun(latestRun);
        else setActionStatus("No active run to verify yet. Start a build first.");
        return;
      } else if (commandName === "/diff") {
        setInput("");
        if (!inspectorOpen) onOpenInspector?.();
        updateRouteState({ panel: "changes" });
        return;
      } else if (commandName === "/context" || commandName === "/digest") {
        setInput("");
        if (!inspectorOpen) onOpenInspector?.();
        updateRouteState({ panel: "context" });
        return;
      } else if (commandName === "/doctor") {
        setInput("");
        navigate("operations", { tool: "doctor" });
        return;
      } else if (commandName === "/clear") {
        setInput("");
        return;
      } else if (commandName === "/review") {
        setInput("");
        if (onReview) onReview();
        else {
          if (!inspectorOpen) onOpenInspector?.();
          updateRouteState({ panel: "changes" });
        }
        return;
      } else if (commandName === "/help") {
        setInput("");
        setActionStatus(
          "Available slash commands: /build, /plan, /ask, /claude, /opencode, /codex, /agent, /tdd, /mvp, /review, /security, /refactor, /skills, /gate, /diff, /context, /doctor, /clear, /help"
        );
        return;
      }
    }

    sendLock.current = true;
    setSubmitting(true);
    setSendError(null);
    const currentAtts = [...attachments];
    const messagePrompt = formatPromptWithAttachments(text, currentAtts);
    // Simple questions always take the fast chat path (no worktree/build),
    // even if Build or Plan is selected. Actionable prompts keep the mode.
    const effectiveMode = targetMode !== "ask" && isSimpleQuestion(text) ? "ask" : targetMode;
    try {
      if (effectiveMode === "ask") {
        const provider = backend === "claude" ? "claude-code" : backend;
        const started = await startThreadChat(threadId, {
          text: messagePrompt,
          provider,
          model: model.trim() || undefined,
          board: boardName,
          ...(currentAtts.length > 0
            ? { attachments: currentAtts, files: currentAtts.map((a) => a.name) }
            : {}),
        });
        if (!started) {
          setInput(text);
          setActionStatus(
            "The local agent did not accept the message. Check its sign-in and try again."
          );
          return;
        }
        setInput("");
        setAttachments([]);
        stickToBottom.current = true;
        setChatBusy(true);
        const next = await fetchThread(threadId, boardName);
        if (next) setThread(next);
        refreshInboxRef.current?.();
        return;
      }
      if (effectiveMode === "build") {
        if (!agent.ready) throw new Error("Choose an installed, signed-in agent before building. Your draft is saved.");
        if (pendingBuild.current !== messagePrompt) {
          const saved = await postThreadMessage(threadId, messagePrompt, {
            author: "you", backend, model: model.trim() || undefined, mode: "build", board: boardName,
            ...(currentAtts.length > 0 ? { attachments: currentAtts } : {}),
          });
          if (!saved) throw new Error("Could not save your prompt. Check the local server and try again.");
          pendingBuild.current = messagePrompt;
        }
        const run = await startThreadBuild(threadId, {
          provider: backend === "claude" ? "claude-code" : backend,
          model: model.trim() || undefined, role, prompt: messagePrompt, board: boardName,
          test_cmd: agent.testCommand.trim() || undefined,
          parent_run_id: latestRun && latestRun.status !== "merged" ? latestRun.id : undefined,
        });
        pendingBuild.current = null;
        setInput("");
        setAttachments([]);
        stickToBottom.current = true;
        setThread((previous) => previous ? { ...previous, runs: [...(previous.runs || []), run] } : previous);
        const next = await fetchThread(threadId, boardName);
        if (next) setThread(next);
        refreshInboxRef.current?.();
        return;
      }
      setChatBusy(true);
      const event = await postThreadMessage(threadId, messagePrompt, {
        author: "you",
        backend, model: model.trim() || undefined, mode: "plan_first",
        board: boardName,
        ...(currentAtts.length > 0 ? { attachments: currentAtts } : {}),
      });
      if (!event) {
        setChatBusy(false);
        setActionStatus("Could not prepare the plan. Your draft is saved; check the server and retry.");
        return;
      }
      setInput("");
      setAttachments([]);
      const refreshed = await fetchThread(threadId, boardName);
      if (refreshed) setThread(refreshed);
      if (event) {
        setThread((prev) => {
          if (!prev) return prev;
          if (prev.events.some((e) => e.id === event.id)) return prev;
          return { ...prev, events: [...prev.events, event] };
        });
      }
      setChatBusy(false);
      refreshInboxRef.current?.();
    } catch (error) {
      setInput(text);
      setSendError(error instanceof Error ? error.message : "Message did not send. Check the server, then try again.");
    } finally {
      sendLock.current = false;
      setSubmitting(false);
    }
  };

  const handleStopChat = async () => {
    if (!threadId || !chatBusy) return;
    setActionStatus("Stopping the reply…");
    await stopThreadChat(threadId);
    setChatBusy(false);
    setActionStatus(null);
    window.setTimeout(() => setActionStatus(null), 2500);
  };

  const runs = thread?.runs || [];
  const latestRun = runs.length > 0 ? runs[runs.length - 1] : null;
  const activityEvents = useMemo(
    () => (thread?.events || []).filter((event) => !isMessage(event) && event.kind !== "chat_done"),
    [thread?.events]
  );
  const [showAllEvents, setShowAllEvents] = useState(false);
  const displayEvents = useMemo(() => {
    const filtered = (thread?.events || [])
      .filter((event) => isMessage(event) && !isLowImportanceThreadEvent(event));
    return coalesceAssistantEvents(filtered);
  }, [thread?.events]);
  const visibleDisplayEvents = useMemo(() => {
    if (showAllEvents || displayEvents.length <= 80) return displayEvents;
    return displayEvents.slice(-80);
  }, [displayEvents, showAllEvents]);
  const activeRun =
    [...runs].reverse().find(isActiveRun) || null;
  const openChanges = () => {
    if (onReview) {
      onReview();
      return;
    }
    if (!inspectorOpen) onOpenInspector?.();
    updateRouteState({ panel: "changes" });
  };

  // Working bubble carries real-time status, active tool calls, command outputs, and steps
  const isWorking = chatBusy || Boolean(activeRun);
  const lastEvent = displayEvents.length > 0 ? displayEvents[displayEvents.length - 1] : null;
  const isStreamingDelta = Boolean(lastEvent && lastEvent.kind === "assistant_delta");
  const showWorkingBubble = isWorking && !isStreamingDelta;
  const gutterEvents = thread?.events ?? EMPTY_EVENTS;
  const gutterRuns = useMemo(
    () => thread?.runs || (latestRun ? [latestRun] : EMPTY_RUNS),
    [thread?.runs, latestRun]
  );

  const latestActivity = activityEvents.length > 0 ? activityEvents[activityEvents.length - 1] : null;
  const latestParsedActivity = latestActivity ? parseStepEvent(latestActivity) : null;
  const latestActivitySummary = latestParsedActivity ? stepSummary(latestParsedActivity) : null;

  const workingStatusText = (() => {
    if (latestParsedActivity && latestActivitySummary) {
      if (latestParsedActivity.kind === "command") {
        return `Running: ${latestParsedActivity.command || latestActivitySummary.value || latestParsedActivity.text}`;
      }
      if (latestParsedActivity.kind === "analyze") {
        return `Reading: ${latestParsedActivity.file || latestActivitySummary.value || latestParsedActivity.text}`;
      }
      if (latestParsedActivity.kind === "edit") {
        return `Editing: ${latestParsedActivity.file || latestActivitySummary.value || latestParsedActivity.text}`;
      }
      if (latestParsedActivity.kind === "search") {
        return `Searching: ${latestParsedActivity.query || latestActivitySummary.value || latestParsedActivity.text}`;
      }
      if (latestParsedActivity.kind === "find" || latestParsedActivity.kind === "inspect") {
        return `Inspecting: ${latestParsedActivity.query || latestActivitySummary.value || latestParsedActivity.text}`;
      }
      if (latestParsedActivity.kind === "gate") {
        return `Checking: ${latestParsedActivity.command || latestActivitySummary.value || latestParsedActivity.text}`;
      }
      if (latestParsedActivity.kind === "thought") {
        return `Thinking: ${latestParsedActivity.title || latestParsedActivity.text}`;
      }
      return latestActivitySummary.value
        ? `${latestActivitySummary.label}: ${latestActivitySummary.value}`
        : latestActivitySummary.label || latestActivity?.text?.slice(0, 80) || "Working…";
    }
    if (activeRun) {
      return activeRun.worktree ? `Building in worktree ${activeRun.worktree}…` : "Building…";
    }
    return "Thinking…";
  })();

  const recentActivities = useMemo(() => {
    return activityEvents.slice(-4).map((ev) => {
      const parsed = parseStepEvent(ev);
      const summ = stepSummary(parsed);
      const isGate = ev.kind === "gate";
      const displayLabel = summ.value ? `${summ.label} ${summ.value}` : summ.label || ev.text || ev.kind;
      const isRead = parsed.kind === "analyze";
      const isExec = parsed.kind === "command";
      const isFile = parsed.kind === "edit";
      const icon = isGate ? "check" : isRead ? "eye" : isExec ? "terminal" : isFile ? "doc" : (summ.icon as any) || "spark";
      const color = isGate ? "text-success" : isRead ? "text-muted-strong" : isExec ? "text-warning" : isFile ? "text-accent-text" : "text-muted";
      return {
        id: ev.id,
        label: displayLabel,
        icon,
        color,
        time: relativeTime(ev.created_at),
        output: parsed.output,
        command: parsed.command || (isExec ? summ.value : undefined),
        file: parsed.file,
      };
    });
  }, [activityEvents]);

  const latestOutputInfo = useMemo(() => {
    for (let i = activityEvents.length - 1; i >= 0; i--) {
      const parsed = parseStepEvent(activityEvents[i]);
      if (parsed.output && parsed.output.trim()) {
        return {
          command: parsed.command || parsed.file || parsed.text,
          output: parsed.output,
        };
      }
    }
    return null;
  }, [activityEvents]);

  const activityStepCount = useMemo(() => {
    return activityEvents.filter(
      (e) => e.kind === "tool_call" || e.kind === "file_change" || e.kind === "gate"
    ).length;
  }, [activityEvents]);

  const wasBusyRef = useRef(false);
  useEffect(() => {
    const isNowBusy = Boolean(chatBusy || activeRun || submitting);
    if (wasBusyRef.current && !isNowBusy && queuedMessages.length > 0 && threadId) {
      const next = queuedMessages[0];
      setQueuedMessages((prev) => prev.slice(1));
      // A queued prompt must start a turn, not just append a user row that
      // nothing answers. Use the same chat path as sending normally.
      void startThreadChat(threadId, {
        text: next.text,
        provider: agent.backend === "claude" ? "claude-code" : agent.backend,
        model: model.trim() || undefined,
        board: boardName,
      }).then(() => {
        void fetchThread(threadId, boardName).then((updated) => {
          if (updated) setThread(updated);
        });
      }).catch(() => {
        setQueuedMessages((prev) => [next, ...prev]);
        setSendError("Queued message could not be sent. It was restored to the queue.");
      });
    }
    wasBusyRef.current = isNowBusy;
  }, [chatBusy, activeRun, submitting, queuedMessages, threadId, boardName]);

  useEffect(() => {
    if (!threadId || (!activeRun && !chatBusy)) return;
    let disposed = false;
    let inFlight = false;
    const timer = window.setInterval(async () => {
      if (inFlight) return;
      inFlight = true;
      try {
        const next = await fetchThread(threadId, boardName);
        if (!disposed && next) setThread(next);
      } finally { inFlight = false; }
    }, 1500);
    return () => { disposed = true; window.clearInterval(timer); };
  }, [threadId, boardName, Boolean(activeRun), chatBusy]);

  const latestUserText = [...(thread?.events || [])]
    .reverse()
    .find((event) => event.kind === "user")?.text;
  const providerChoices: Array<
    Pick<ProviderStatus, "id" | "name" | "available" | "authenticated" | "auth_hint">
  > = providers;

  const handleStartRun = async (parentRunId?: string, planEventId?: string) => {
    if (!threadId || startingRun || runLock.current) return;
    const selected = providerChoices.find((provider) => provider.id === backend);
    if (!selected?.available) {
      setActionStatus("That local agent is not installed. Install it or choose another provider in Settings.");
      return;
    }
    if (selected.authenticated === false) {
      setActionStatus(
        selected.auth_hint ||
          "That local agent is not signed in. Open Settings, authenticate it, then try again."
      );
      return;
    }
    runLock.current = true;
    setStartingRun(true);
    setActionStatus(null);
    try {
      const provider = backend === "claude" ? "claude-code" : backend;
      const run = await startThreadRun(threadId, {
        provider,
        model: model.trim() || undefined,
        role,
        prompt: latestUserText,
        parent_run_id: parentRunId,
        plan_event_id: planEventId,
        board: boardName,
        test_cmd: agent.testCommand.trim() || undefined,
      });
      if (!run) {
        setActionStatus(
          "Could not start the run. Commit or stash tracked changes, then check that the provider is installed and authenticated."
        );
        return;
      }
      setThread((prev) =>
        prev
          ? {
              ...prev,
              runs: [...(prev.runs || []).filter((item) => item.id !== run.id), run],
            }
          : prev
      );
      setActionStatus(null);
      const refreshed = await fetchThread(threadId, boardName);
      if (refreshed) setThread(refreshed);
      refreshInboxRef.current?.();
    } finally {
      runLock.current = false;
      setStartingRun(false);
    }
  };

  const handleStopRun = async (run: RunRecord) => {
    setRunBusyId(run.id);
    setActionStatus("Stopping the run…");
    try {
      const stopped = await stopRun(run.id);
      if (stopped) {
        setThread((prev) =>
          prev
            ? {
                ...prev,
                runs: (prev.runs || []).map((item) => (item.id === stopped.id ? stopped : item)),
              }
            : prev
        );
        setActionStatus(null);
      } else {
        setActionStatus("The run could not be stopped. It may already have finished.");
      }
    } finally {
      setRunBusyId(null);
    }
  };

  const handleVerifyRun = async (run: RunRecord) => {
    setRunBusyId(run.id);
    setActionStatus("Re-running the gate as an independent verifier…");
    try {
      const result = await verifyContribution(run.id, "human", "Verified from the run summary");
      if (result?.ok) {
        const updated = await fetchThread(threadId!, boardName);
        if (updated) setThread(updated);
        setActionStatus("Independent verification recorded.");
        refreshInboxRef.current?.();
      } else {
        setActionStatus("Verification failed or the run is not ready for reproduction.");
      }
    } finally {
      setRunBusyId(null);
    }
  };

  const handleApprovePlan = async () => {
    const plan = [...(thread?.events || [])].reverse().find((event) => event.kind === "plan_proposed");
    setChatMode("build");
    if (plan) await handleStartRun(undefined, plan.id);
  };

  const handleRejectPlan = async () => {
    setChatMode("plan");
    composerRef.current?.setDraft("Revise the plan: ", { focus: true, onlyIfEmpty: true });
  };

  const handleApproval = async (event: ThreadEvent, approved: boolean) => {
    const runId = event.data?.run_id || event.run_id;
    if (!runId || !threadId) return;
    const key = `${event.id}:${approved ? "yes" : "no"}`;
    setApprovalBusyId(key);
    setActionStatus(approved ? "Approving and merging…" : "Rejecting the merge…");
    try {
      const result = await approveRun(
        runId,
        approved,
        approved ? "Approved from Chat" : "Rejected from Chat",
        approved && event.data?.kind === "merge"
      );
      const updated = await fetchThread(threadId, boardName);
      if (updated) setThread(updated);
      setActionStatus(
        result
          ? approved
            ? "Approved. The branch is merging."
            : "Rejected. The run stays inspectable."
          : "The approval could not be recorded."
      );
      refreshInboxRef.current?.();
    } finally {
      setApprovalBusyId(null);
    }
  };

  if (!threadId) return null;

  const card = thread?.card;
  const approvedPlans = new Set(
    (thread?.events || [])
      .filter((event) => event.kind === "plan_approved")
      .map((event) => Date.parse(event.created_at))
  );

  return (
    <section className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-bg">
      <header className="thread-header">
        <div className="thread-header-lead">
          <button
            className="bark-icon-button"
            onClick={() =>
              window.dispatchEvent(
                new CustomEvent("bark-command", { detail: "toggle-sidebar" })
              )
            }
            aria-label="Toggle thread list"
            title="Thread list"
          >
            <Icon name="panel" size={15} />
          </button>
          <div className="thread-breadcrumb">
            <span
              className="thread-crumb-project"
              title={thread?.project_root || project?.root || undefined}
            >
              {thread?.project_name || project?.name || "barkcli"}
            </span>
            {thread?.workspace_strategy === "worktree" && (
              <span className="ml-1 rounded border border-border/70 bg-surface/60 px-1 py-0.2 font-mono text-[9.5px] text-muted">
                worktree
              </span>
            )}
            <Icon name="chevR" size={11} className="thread-crumb-sep" />
            <span className="thread-crumb-title" title={card?.title || threadId}>
              {card?.title || threadId}
            </span>
            <span className={`thread-status-dot${activeRun ? " is-live" : ""}`} aria-hidden="true" />
          </div>
          <span className="thread-header-meta" title={`isolated worktree: .board/worktrees/${card?.id || threadId}`}>
            <span className={`thread-column-chip is-${card?.column || "todo"}`}>
              {card?.column || "todo"}
            </span>
            <span className="thread-meta-id">{card?.id || threadId}</span>
          </span>
        </div>

        <div className="thread-header-actions flex items-center gap-0.5" role="toolbar" aria-label="Thread actions">
          {/* 1. Thread Context Popover Toggle [ ≡ ] matching Screenshot 1 */}
          <div className="relative">
            <button
              type="button"
              onClick={() => setThreadContextOpen((prev) => !prev)}
              aria-label="Toggle thread context"
              aria-expanded={threadContextOpen}
              title="Toggle thread context"
              className={`flex h-7 w-7 items-center justify-center rounded-md transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent ${
                threadContextOpen
                  ? "bg-surface text-text shadow-xs"
                  : "text-muted/80 hover:bg-surface/80 hover:text-text"
              }`}
            >
              <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round">
                <rect x="2.5" y="2.5" width="11" height="11" rx="2.5" />
                <path d="M5.5 5.5h5" />
                <path d="M5.5 8h5" />
                <path d="M5.5 10.5h5" />
              </svg>
            </button>

            {threadContextOpen && (
              <ThreadContextPopover
                project={project}
                card={card}
                threadId={threadId}
                runs={thread?.runs || []}
                onClose={() => setThreadContextOpen(false)}
                onSelectSurface={(surf) => {
                  setThreadContextOpen(false);
                  if (!inspectorOpen) onOpenInspector?.();
                  onReview?.();
                }}
                onOpenTerminalDrawer={() => {
                  setThreadContextOpen(false);
                  if (!isTerminalOpen) toggleTerminalDrawer();
                }}
              />
            )}
          </div>

          {/* 2. Bottom Terminal Drawer Toggle [ ▭ ] matching Screenshot 2 */}
          {!inspectorOpen && (
            <button
              type="button"
              onClick={toggleTerminalDrawer}
              aria-label="Toggle terminal drawer"
              aria-pressed={isTerminalOpen}
              title="Toggle terminal drawer (⌘J)"
              className={`flex h-7 w-7 items-center justify-center rounded-md transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent ${
                isTerminalOpen
                  ? "bg-surface text-text shadow-xs"
                  : "text-muted/80 hover:bg-surface/80 hover:text-text"
              }`}
            >
              <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round">
                <rect x="2.5" y="2.5" width="11" height="11" rx="2.5" />
                <path d="M2.5 10.5h11" />
              </svg>
            </button>
          )}

          {/* 3. Right Inspector Drawer Toggle [ ▯ ] matching Screenshot 3 */}
          {onOpenInspector && (
            <button
              type="button"
              onClick={onOpenInspector}
              aria-label={inspectorOpen ? "Hide thread panel" : "Show thread panel"}
              aria-pressed={inspectorOpen}
              title="Toggle right panel (⌥⌘B)"
              className={`thread-action-inspector flex h-7 w-7 items-center justify-center rounded-md transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent ${
                inspectorOpen
                  ? "hidden"
                  : "text-muted/80 hover:bg-surface/80 hover:text-text"
              }`}
            >
              <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round">
                <rect x="2.5" y="2.5" width="11" height="11" rx="2.5" />
                <path d="M10.5 2.5v11" />
              </svg>
            </button>
          )}
        </div>
      </header>

      {connectionError && (
        <div className="connection-notice" role="status">
          Connection interrupted. Reconnecting… Your draft is saved.
        </div>
      )}

      <div className="relative flex-1 min-h-0 flex flex-col">
        <ThreadGutterTimeline
          events={gutterEvents}
          runs={gutterRuns}
          containerRef={scrollContainerRef}
        />
        <div
          ref={scrollContainerRef}
          className="flex-1 overflow-y-auto min-h-0 thread-events"
          onScroll={(event) => {
            const node = event.currentTarget;
            stickToBottom.current = node.scrollHeight - node.scrollTop - node.clientHeight < 100;
            if (stickToBottom.current) setNewOutput(false);
          }}
        >
          <div className="thread-conversation relative">
          {loading && (
            <div className="space-y-6" aria-label="Loading thread">
              {[0, 1, 2].map((row) => (
                <div key={row} className="space-y-2">
                  <div className="h-2.5 w-20 animate-pulse rounded bg-surface" />
                  <div className="h-3 w-4/5 animate-pulse rounded bg-surface/80" />
                  <div className="h-3 w-3/5 animate-pulse rounded bg-surface/60" />
                </div>
              ))}
            </div>
          )}

          {!loading && loadError && (
            <div className="mx-auto max-w-[420px] py-16 text-center" role="alert">
              <div className="text-[13px] font-semibold text-text">Could not load this thread</div>
              <p className="mt-1.5 text-[11.5px] leading-relaxed text-muted">
                The server may still be starting, or the thread was moved. Your board is untouched.
              </p>
              <div className="mt-4 flex items-center justify-center gap-2">
                <button
                  type="button"
                  onClick={() => setReloadKey((key) => key + 1)}
                  className="h-7 rounded-md border border-border px-3 text-[11.5px] font-medium text-muted-strong transition-colors hover:border-border-strong hover:text-text hover:bg-surface"
                >
                  Try again
                </button>
                <button
                  type="button"
                  onClick={() => navigate("chat", { board: boardName || undefined, draft: "1" })}
                  className="h-7 rounded-md border border-border px-3 text-[11.5px] font-medium text-muted-strong transition-colors hover:border-border-strong hover:text-text hover:bg-surface"
                >
                  Back to threads
                </button>
              </div>
            </div>
          )}

          {!loading && !loadError && thread?.events.length === 0 && !chatBusy && !activeRun && (
            <div className="thread-empty">
              <span className="thread-empty-mark"><Icon name="spark" size={18} /></span>
              <p className="thread-empty-title">Start the thread</p>
              <p className="thread-empty-copy">Describe what you want to build, plan, or ask about.</p>
            </div>
          )}

          {!loading && thread && (displayEvents.length > 0 || chatBusy || activeRun || activityEvents.length > 0 || latestRun) && (
            <div className="chat-messages">
              {displayEvents.length > visibleDisplayEvents.length && !showAllEvents && (
                <button
                  type="button"
                  onClick={() => setShowAllEvents(true)}
                  className="mx-auto mb-3 block rounded-md border border-border px-3 py-1.5 text-[11px] text-muted-strong hover:bg-surface hover:text-text"
                >
                  Show {displayEvents.length - visibleDisplayEvents.length} earlier messages
                </button>
              )}
              {(() => {
                const latestFailedEvent = [...displayEvents].reverse().find((e) => e.kind === "run_failed");
                return visibleDisplayEvents.filter((e) => !isLowImportanceThreadEvent(e)).map((event, eventIdx, visibleEvents) => {
                if (event.kind === "user" || event.kind === "answer") {
                  return (
                    <UserMessageCard
                      key={`${event.id}:${event.seq}`}
                      event={event}
                      copied={copiedId === event.id}
                      onCopy={handleCopyText}
                      onReuse={handleReusePrompt}
                    />
                  );
                }

                if (event.kind === "assistant" || event.kind === "assistant_delta") {
                  const isStreaming = event.kind === "assistant_delta";
                  const isLatest = eventIdx === visibleEvents.length - 1;
                  return (
                    <AssistantMessageCard
                      key={`${event.id}:${event.seq}`}
                      event={event}
                      isStreaming={isStreaming}
                      isLatest={isLatest}
                      copied={copiedId === event.id}
                      onCopy={handleCopyText}
                      onRunCommand={setComposerInput}
                      onScrollToBottom={handleScrollToBottom}
                    >
                      {renderAssistantProse}
                    </AssistantMessageCard>
                  );
                }

                if (event.kind === "approval_requested" || event.kind === "question") {
                  const data = event.data || {};
                  const approvalRunId = data.run_id || event.run_id;
                  const mergeApproval =
                    event.kind === "approval_requested" &&
                    data.kind === "merge" &&
                    Boolean(approvalRunId);

                  const matchingRun = approvalRunId ? runs.find((r) => r.id === approvalRunId) : null;
                  if (mergeApproval && matchingRun) {
                    return (
                      <div key={`${event.id}:${event.seq}`} className="my-3">
                        <RunReviewCard
                          run={matchingRun}
                          onApprove={() => handleApproval(event, true)}
                          onReject={() => handleApproval(event, false)}
                        />
                      </div>
                    );
                  }
                  return (
                    <div
                      key={`${event.id}:${event.seq}`}
                      className="rounded-xl border border-warning/40 bg-warning/5 p-3.5 shadow-xs"
                    >
                      <div className="flex items-center gap-2 text-[12px] font-medium text-warning">
                        <Icon name="warn" size={14} />
                        {event.kind === "approval_requested" ? "Approval requested" : "Agent question"}
                      </div>
                      <p className="mt-1.5 text-[12px] leading-relaxed text-muted-strong">
                        {data.title || data.text || event.text}
                      </p>
                      {data.detail && (
                        <p className="mt-1 font-mono text-[10.5px] leading-relaxed text-muted/80 bg-surface/60 rounded p-2">
                          {data.detail}
                        </p>
                      )}
                      {mergeApproval ? (
                        <div className="mt-3 flex flex-wrap items-center gap-2">
                          <button
                            type="button"
                            onClick={() => handleApproval(event, true)}
                            disabled={approvalBusyId !== null}
                            className="rounded-md bg-accent px-3 py-1.5 text-[11px] font-medium text-bg transition-opacity hover:opacity-90 disabled:opacity-40"
                          >
                            {approvalBusyId?.endsWith(":yes") ? "Merging…" : "Approve & merge"}
                          </button>
                          <button
                            type="button"
                            onClick={() => handleApproval(event, false)}
                            disabled={approvalBusyId !== null}
                            className="rounded-md border border-border px-3 py-1.5 text-[11px] text-muted-strong transition-colors hover:bg-surface hover:text-text disabled:opacity-40"
                          >
                            Reject
                          </button>
                          {data.branch && (
                            <span className="font-mono text-[10px] text-muted/70 bg-surface px-2 py-0.5 rounded">
                              {data.branch}
                            </span>
                          )}
                        </div>
                      ) : Array.isArray(data.options) && data.options.length > 0 ? (
                        <div className="mt-2.5 flex flex-wrap gap-1.5">
                          {data.options.map((option: string) => (
                            <span
                              key={option}
                              className="rounded border border-border px-2.5 py-1 font-mono text-[9.5px] text-muted bg-surface/50"
                            >
                              {option}
                            </span>
                          ))}
                        </div>
                      ) : null}
                    </div>
                  );
                }

                if (
                  event.kind === "run_completed" ||
                  event.kind === "run_failed" ||
                  event.kind === "run_interrupted"
                ) {
                  const failed = event.kind === "run_failed";
                  const interrupted = event.kind === "run_interrupted";
                  if (failed) {
                    const isLatestFailure = event.id === latestFailedEvent?.id;
                    const isExitCodeOnly =
                      event.text.trim().toLowerCase().startsWith("provider exited with code") ||
                      event.text.trim().toLowerCase().startsWith("process exited with code");
                    const prevEvent = eventIdx > 0 ? visibleEvents[eventIdx - 1] : null;

                    // If this is an exit code message and we already have a failure event, suppress redundant card
                    if (isExitCodeOnly && displayEvents.some((e, i) => i !== eventIdx && e.kind === "run_failed")) {
                      return null;
                    }

                    // For older historical failures in the thread, render a compact muted note
                    if (!isLatestFailure) {
                      return (
                        <div
                          key={`${event.id}:${event.seq}`}
                          className="my-1.5 flex items-center gap-2 rounded-lg border border-border/40 bg-surface/40 px-3 py-1.5 text-[11px] text-muted font-mono"
                        >
                          <span className="w-1.5 h-1.5 rounded-full bg-amber-500/60 shrink-0" />
                          <span className="truncate flex-1">{event.text}</span>
                          <span className="ml-auto text-muted/50 text-[10px] shrink-0">
                            <EventTime iso={event.created_at} />
                          </span>
                        </div>
                      );
                    }

                    const isQuotaOrLimit =
                      event.text.toLowerCase().includes("limit reached") ||
                      event.text.toLowerCase().includes("quota") ||
                      event.text.toLowerCase().includes("not supported") ||
                      event.text.toLowerCase().includes("429") ||
                      event.text.toLowerCase().includes("exited with code 1") ||
                      event.text.toLowerCase().includes("failed to start");
                    const claudeAvailable = agent.providers.some(
                      (p) => (p.id === "claude-code" || p.id === "claude") && p.available && p.authenticated !== false
                    );
                    const opencodeAvailable = agent.providers.some(
                      (p) => p.id === "opencode" && p.available
                    );

                    return (
                      <div
                        key={`${event.id}:${event.seq}`}
                        className="my-3 flex flex-col gap-3 rounded-xl border border-border/80 bg-card p-4 text-[12px] shadow-sm"
                        role="alert"
                      >
                        <div className="flex items-center gap-2">
                          <span className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[10.5px] font-mono font-medium bg-amber-500/10 text-amber-300 border border-amber-500/25">
                            <span className="w-1.5 h-1.5 rounded-full bg-amber-400" />
                            <span>{isQuotaOrLimit ? "Quota Notice" : "Agent Notice"}</span>
                          </span>
                          <span className="ml-auto text-muted/60 text-[10.5px] font-mono">
                            <EventTime iso={event.created_at} />
                          </span>
                        </div>

                        <div className="text-[12.5px] leading-relaxed text-zinc-200 font-sans break-words">
                          {formatErrorMessage(event.text)}
                        </div>

                        {isQuotaOrLimit && (
                          <div className="mt-1 pt-3 border-t border-border/60 flex flex-col gap-2.5">
                            <div className="flex items-center gap-1.5 text-[11px] font-medium text-muted-strong font-mono">
                              <Icon name="spark" size={12} className="text-accent" />
                              <span>Quick Recovery — switch agent or model to continue:</span>
                            </div>
                            <div className="flex flex-wrap items-center gap-2">
                              {claudeAvailable && agent.backend !== "claude-code" && (
                                <button
                                  type="button"
                                  onClick={() => handleRetryWith("claude-code", "claude-haiku-5.5")}
                                  className="flex items-center gap-1.5 rounded-lg border border-accent/40 bg-accent/10 hover:bg-accent/20 px-3 py-1 font-mono text-[11px] font-semibold text-accent-text transition-all cursor-pointer shadow-sm"
                                >
                                  <Icon name="robot" size={12} />
                                  <span>Switch to Claude Code</span>
                                </button>
                              )}
                              {opencodeAvailable && (
                                <button
                                  type="button"
                                  onClick={() => handleRetryWith("opencode", "opencode/pulse-alpha-free")}
                                  className="flex items-center gap-1.5 rounded-lg border border-emerald-500/30 bg-emerald-500/10 hover:bg-emerald-500/20 px-3 py-1 font-mono text-[11px] font-semibold text-emerald-300 transition-all cursor-pointer shadow-sm"
                                >
                                  <Icon name="robot" size={12} />
                                  <span>Switch to Pulse Alpha (Free)</span>
                                </button>
                              )}
                              <button
                                type="button"
                                onClick={() => {
                                  const btn = document.querySelector<HTMLButtonElement>(".agent-trigger");
                                  btn?.click();
                                }}
                                className="rounded-lg border border-border hover:border-border-strong bg-card hover:bg-card-hover px-2.5 py-1 font-mono text-[11px] text-muted-strong hover:text-text transition-colors cursor-pointer"
                              >
                                Choose Model…
                              </button>
                              <button
                                type="button"
                                onClick={handleRetryLastPrompt}
                                className="flex items-center gap-1.5 rounded-lg border border-border hover:border-border-strong bg-card hover:bg-card-hover px-2.5 py-1 font-mono text-[11px] text-muted-strong hover:text-text transition-colors cursor-pointer"
                              >
                                <Icon name="refresh" size={11} />
                                <span>Retry Prompt</span>
                              </button>
                            </div>
                          </div>
                        )}
                      </div>
                    );
                  }
                  return (
                    <div
                      key={`${event.id}:${event.seq}`}
                      className={`flex flex-wrap items-center gap-2 text-[11.5px] font-medium ${
                        interrupted ? "text-warning" : "text-success"
                      }`}
                    >
                      <Icon
                        name={interrupted ? "stop" : "check"}
                        size={12}
                      />
                      <span>{event.text}</span>
                      <EventTime iso={event.created_at} />
                    </div>
                  );
                }

                if (event.kind === "plan_proposed") {
                  const proposal = event.data || {};
                  const children: any[] = Array.isArray(proposal.children) ? proposal.children : [];
                  const latestProposal = [...(thread?.events || [])]
                    .reverse()
                    .find((item) => item.kind === "plan_proposed");
                  const isApproved =
                    latestProposal?.id !== event.id ||
                    [...approvedPlans].some(
                      (approvedAt) => approvedAt >= Date.parse(event.created_at)
                    );
                  return (
                    <section
                      key={`${event.id}:${event.seq}`}
                      className="plan-card my-4 rounded-xl border border-border/80 bg-card p-4 shadow-xs"
                      aria-label="Plan proposal"
                    >
                      <div className="flex items-start gap-2.5">
                        <span className="mt-0.5 flex h-6 w-6 items-center justify-center rounded-lg bg-accent/10 text-accent shrink-0">
                          <Icon name="doc" size={14} />
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                            <h3 className="text-[13.5px] font-semibold text-text">
                              Proposed Plan
                            </h3>
                            <span
                              className={`ml-auto font-mono text-[10px] uppercase font-semibold px-2 py-0.5 rounded ${
                                isApproved
                                  ? "text-success bg-success/10"
                                  : "text-warning bg-warning/10"
                              }`}
                            >
                              {isApproved ? "approved" : "waiting"}
                            </span>
                          </div>
                          <p className="mt-1 text-[11.5px] leading-relaxed text-muted-strong font-normal">
                            {proposal.summary ||
                              proposal.rationale ||
                              "Proposed plan with atomic tasks."}
                          </p>
                          {Array.isArray(proposal.research) &&
                            proposal.research.length > 0 && (
                              <details className="plan-research mt-2">
                                <summary>
                                  Research · {proposal.research.length} finding
                                  {proposal.research.length === 1 ? "" : "s"}
                                </summary>
                                <ul>
                                  {proposal.research.map((finding: string, index: number) => (
                                    <li key={`${finding}-${index}`}>{finding}</li>
                                  ))}
                                </ul>
                              </details>
                            )}
                        </div>
                      </div>

                      {children.length > 0 && (
                        <ol className="mt-3 divide-y divide-border/50 border-y border-border/50">
                          {children.map((child, index) => (
                            <li
                              key={`${child.title}-${index}`}
                              className="flex gap-3 py-2.5 items-start"
                            >
                              <span className="w-5 shrink-0 pt-0.5 font-mono text-[10px] text-muted/60 font-semibold">
                                {String(index + 1).padStart(2, "0")}
                              </span>
                              <div className="min-w-0 flex-1">
                                <div className="flex items-center gap-2">
                                  <span className="truncate text-[12px] font-medium text-text">
                                    {child.title}
                                  </span>
                                  {child.effort != null && (
                                    <span className="font-mono text-[9.5px] text-muted/70 bg-surface px-1.5 py-0.5 rounded">
                                      {child.effort}h
                                    </span>
                                  )}
                                </div>
                                {child.description && (
                                  <p className="mt-0.5 text-[11px] leading-relaxed text-muted">
                                    {child.description}
                                  </p>
                                )}
                                {Array.isArray(child.acceptance_criteria) &&
                                  child.acceptance_criteria.length > 0 && (
                                    <p className="mt-1 font-mono text-[9.5px] text-muted/70">
                                      Acceptance: {child.acceptance_criteria.join(" · ")}
                                    </p>
                                  )}
                                {(child.test_command || child.target_files?.length > 0) && (
                                  <div className="mt-1 flex items-center gap-2 flex-wrap">
                                    {child.test_command && (
                                      <span className="font-mono text-[9px] bg-accent-soft text-accent-text px-1.5 py-0.2 rounded border border-accent/20">
                                        Gate: {child.test_command}
                                      </span>
                                    )}
                                    {child.target_files?.map((f: string) => (
                                      <span key={f} className="font-mono text-[9px] bg-surface text-muted px-1 py-0.2 rounded border border-border">
                                        {f}
                                      </span>
                                    ))}
                                  </div>
                                )}
                              </div>
                              {child.priority && (
                                <span className="self-center font-mono text-[9px] uppercase px-1.5 py-0.5 rounded bg-surface text-muted/70 font-semibold">
                                  {child.priority}
                                </span>
                              )}
                            </li>
                          ))}
                        </ol>
                      )}

                      {Array.isArray(proposal.risks) && proposal.risks.length > 0 && (
                        <div className="plan-risks mt-3">
                          <span className="font-mono text-[9.5px] uppercase tracking-wide text-warning font-semibold">
                            Risks
                          </span>
                          <ul>
                            {proposal.risks.map((risk: string, index: number) => (
                              <li key={`${risk}-${index}`}>{risk}</li>
                            ))}
                          </ul>
                        </div>
                      )}

                      {!isApproved && (
                        <dl className="execution-summary mt-3">
                          <dt>Build with</dt>
                          <dd>
                            {agent.selected?.name || agent.backend || "Choose an agent below"} /{" "}
                            {model || "CLI default"}
                          </dd>
                          <dt>Workspace</dt>
                          <dd>
                            Isolated worktree
                            {project?.git?.branch ? ` from ${project.git.branch}` : ""}
                          </dd>
                          <dt>Checks</dt>
                          <dd>
                            {agent.testCommand ||
                              project?.verification_command ||
                              "Not configured — choose a verification command in Build options"}
                          </dd>
                        </dl>
                      )}
                      {!isApproved && (
                        <div className="mt-3.5 flex items-center justify-end gap-2">
                          <button
                            type="button"
                            onClick={() => {
                              if (!inspectorOpen) onOpenInspector?.();
                              updateRouteState({ panel: "plan" });
                            }}
                            className="h-8 rounded-lg border border-border bg-surface/60 hover:bg-surface px-3 text-[12px] font-medium text-muted-strong hover:text-text transition-colors cursor-pointer"
                          >
                            Inspect Plan
                          </button>
                          <button
                            type="button"
                            onClick={handleApprovePlan}
                            disabled={startingRun || !agent.ready || Boolean(activeRun)}
                            className="h-8 rounded-lg bg-white hover:bg-zinc-200 px-4 text-[12px] font-semibold text-black transition-all disabled:opacity-40 shadow-xs cursor-pointer"
                          >
                            {startingRun ? "Starting…" : "Approve and Run"}
                          </button>
                          <button
                            type="button"
                            onClick={handleRejectPlan}
                            className="h-8 rounded-lg border border-border bg-card hover:bg-card-hover px-3 text-[12px] font-medium text-muted-strong hover:text-text transition-colors cursor-pointer"
                          >
                            Request Changes
                          </button>
                        </div>
                      )}
                    </section>
                  );
                }

                if (event.kind === "plan_approved") {
                  return (
                    <div
                      key={`${event.id}:${event.seq}`}
                      className="flex items-center gap-2 text-[11.5px] font-medium text-success"
                    >
                      <Icon name="check" size={13} className="shrink-0" />
                      <span>{event.text}</span>
                      <EventTime iso={event.created_at} />
                    </div>
                  );
                }

                if (event.kind === "merge") {
                  return (
                    <div
                      key={`${event.id}:${event.seq}`}
                      className="flex items-center gap-2 text-[11.5px] font-medium text-accent-text"
                    >
                      <Icon name="branch" size={12} className="shrink-0" />
                      <span>{event.text}</span>
                      <EventTime iso={event.created_at} />
                    </div>
                  );
                }

                return (
                  <div
                    key={`${event.id}:${event.seq}`}
                    className="text-[11.5px] leading-relaxed text-muted"
                  >
                    <span className="font-medium text-muted-strong">{event.author}</span>
                    <span className="mx-2 text-muted/40">·</span>
                    {event.text}
                    <span className="ml-2 font-mono text-[9px] text-muted/50">
                      {relativeTime(event.created_at)}
                    </span>
                  </div>
                );
              });
            })()}

            {showWorkingBubble && (
              <WorkingBubbleWithTimer
                active={isWorking}
                backend={activeRun?.provider || backend}
                statusText={workingStatusText}
                recentActivities={recentActivities}
                latestCommand={latestOutputInfo?.command}
                latestOutput={latestOutputInfo?.output}
                steps={activityEvents}
                stepCount={activityStepCount}
                onOpenFile={(path, line) => {
                  if (!inspectorOpen) onOpenInspector?.();
                  updateRouteState({ panel: "changes", file: path });
                  if (line != null) void openInEditor(path, line);
                }}
              />
            )}

            </div>
          )}

          {!loading && !loadError && latestRun && !activeRun && (latestRun.diff_stats?.files ?? 0) > 0 && (
            <DiffSummaryCard
              run={latestRun}
              onOpenDiff={openChanges}
              onCopy={(text) => handleCopyText(`diff-${latestRun.id}`, text)}
            />
          )}

          {!loading && !loadError && (latestRun || activityEvents.length > 0 || chatBusy || activeRun) && (() => {
            const stepCount = activityEvents.filter(
              (e) => e.kind === "tool_call" || e.kind === "file_change" || e.kind === "gate"
            ).length;
            const hasTimeline = Boolean(activeRun?.trace || latestRun?.trace);
            const isWorking = chatBusy || Boolean(activeRun);
            return (
              <details
                className="thread-details group mt-3"
                open={activityOpen}
                onToggle={(event) => setActivityOpen(event.currentTarget.open)}
              >
                <summary className="inline-flex items-center gap-2 px-1 py-0.5 rounded-md text-muted hover:text-text text-[11.5px] font-medium transition-colors cursor-pointer select-none">
                  <Icon name={isWorking ? "pulse" : "eye"} size={13} className={isWorking ? "text-accent-text" : "text-muted-strong"} />
                  <span>{isWorking ? "Working" : "Details"}</span>
                  <ElapsedTimeLabel active={isWorking} />
                  {(stepCount > 0 || activityEvents.length > 0) && (
                    <span className="ml-1 rounded bg-card px-1.5 py-0.2 text-[10px] font-mono text-muted-strong">
                      {stepCount > 0 ? `${stepCount} ${stepCount === 1 ? "step" : "steps"}` : activityEvents.length}
                    </span>
                  )}
                  <Icon
                    name="chevR"
                    size={11}
                    className={`ml-1 text-muted/60 transition-transform duration-150 motion-reduce:transition-none ${activityOpen ? "rotate-90" : ""}`}
                  />
                </summary>
                {activityOpen && (
                  <div className="thread-details-content space-y-3">
                    {(stepCount > 0 || isWorking) && (
                      <section aria-label="Steps">
                        <details className="thread-subdetails group/steps rounded-lg border border-border/50 bg-surface/20">
                          <summary className="flex cursor-pointer list-none items-center gap-1.5 px-2.5 py-1.5 text-[10.5px] font-medium uppercase tracking-wide text-muted hover:text-text transition-colors select-none [&::-webkit-details-marker]:hidden">
                            <Icon
                              name="chevR"
                              size={10}
                              className="transition-transform duration-150 motion-reduce:transition-none group-open/steps:rotate-90"
                            />
                            <Icon name="spark" size={11} />
                            <span>Steps</span>
                            <span className="ml-auto font-mono text-[10px] normal-case tracking-normal text-muted/70">
                              {stepCount}
                            </span>
                          </summary>
                          <div className="px-2.5 pb-2.5">
                            <StepExplorer
                              disclosure={false}
                              running={isWorking}
                              events={activityEvents}
                              intent={thread?.card?.title || ""}
                              onOpenFile={(path, line) => {
                                if (!inspectorOpen) onOpenInspector?.();
                                updateRouteState({ panel: "changes", file: path });
                                if (line != null) void openInEditor(path, line);
                              }}
                            />
                          </div>
                        </details>
                      </section>
                    )}
                    {hasTimeline && (
                      <section aria-label="Execution timeline">
                        <ExecutionTimeline trace={activeRun?.trace || latestRun?.trace} className="mb-0" />
                      </section>
                    )}
                    {latestRun && (
                      <RunSummaryCard
                        run={latestRun}
                        busy={runBusyId === latestRun.id || startingRun}
                        onVerify={() => handleVerifyRun(latestRun)}
                        onBuildOn={() => handleStartRun(latestRun.id)}
                      />
                    )}
                    {activityEvents.length > 0 && (
                      <section aria-label="Technical activity" className="thread-activity mt-0">
                        <details className="thread-subdetails group/activity">
                          <summary className="flex cursor-pointer list-none items-center gap-1.5 px-0.5 py-1 text-[10.5px] font-medium uppercase tracking-wide text-muted hover:text-text transition-colors select-none [&::-webkit-details-marker]:hidden">
                            <Icon
                              name="chevR"
                              size={10}
                              className="transition-transform duration-150 motion-reduce:transition-none group-open/activity:rotate-90"
                            />
                            <Icon name="terminal" size={11} />
                            <span>Technical activity</span>
                            <span className="ml-auto font-mono text-[10px] normal-case tracking-normal text-muted/70">
                              {activityEvents.length}
                            </span>
                          </summary>
                          <div className="mt-1 space-y-1">
                            {activityEvents.map((event) => {
                              const isGate = event.kind === "gate";
                              const rawLabel = isGate
                                ? checkState(event.data as any).label
                                : event.data?.name || event.text.slice(0, 100) || event.kind;
                              const label = typeof rawLabel === "string" ? rawLabel : JSON.stringify(rawLabel);
                              const lower = label.toLowerCase();
                              const isRead =
                                lower.includes("read") ||
                                lower.includes("inspect") ||
                                lower.includes("search") ||
                                lower.includes("find");
                              const isExec =
                                lower.includes("run") ||
                                lower.includes("bash") ||
                                lower.includes("terminal") ||
                                lower.includes("exec") ||
                                lower.includes("command");
                              const isFile =
                                lower.includes("write") ||
                                lower.includes("edit") ||
                                lower.includes("patch") ||
                                lower.includes("file");

                              return (
                                <details
                                  key={event.id}
                                  className="group/act rounded-md border border-border/40 bg-transparent"
                                >
                                  <summary className="flex cursor-pointer list-none items-center gap-2 px-2 py-1 text-[10.5px] font-mono text-muted hover:text-muted-strong [&::-webkit-details-marker]:hidden">
                                    <span className={isGate ? "text-success" : isExec ? "text-warning" : "text-muted"}>
                                      <Icon
                                        name={isGate ? "check" : isRead ? "eye" : isExec ? "terminal" : isFile ? "doc" : "spark"}
                                        size={11}
                                      />
                                    </span>
                                    <span className="min-w-0 flex-1 truncate">{label}</span>
                                    <span className="shrink-0 text-[10px] text-muted/60">
                                      <EventTime iso={event.created_at} />
                                    </span>
                                    <span
                                      className="shrink-0 text-[10px] text-muted/50 transition-transform group-open/act:rotate-90"
                                      aria-hidden="true"
                                    >
                                      ▸
                                    </span>
                                  </summary>
                                  <pre className="mx-2 mb-2 max-h-[220px] overflow-auto rounded border border-border/50 bg-bg/40 p-2 text-[10.5px] font-mono text-muted-strong">
                                    {event.text}
                                    {event.data ? `\n${JSON.stringify(event.data, null, 2)}` : ""}
                                  </pre>
                                </details>
                              );
                            })}
                          </div>
                        </details>
                      </section>
                    )}
                  </div>
                )}
              </details>
            );
          })()}
          <div ref={messagesEndRef} />
        </div>
      </div>
      </div>

      {isTerminalOpen && (
        <ThreadTerminalDrawer
          project={project}
          onClose={toggleTerminalDrawer}
        />
      )}

      <div className="thread-composer-dock">
        {actionStatus && (
          <div className="composer-action-note" role="status">
            <span>{actionStatus}</span>
            <button
              className="bark-icon-button"
              onClick={() => setActionStatus(null)}
              aria-label="Dismiss status"
            >
              <Icon name="x" size={12} />
            </button>
          </div>
        )}

        {!loading && !loadError && (latestRun || chatBusy || card) && (() => {
          const checks = latestRun ? checkState(latestRun.gate) : null;
          const statusLabel = chatBusy ? "Working" : activeRun ? runLabel(activeRun) : latestRun ? runLabel(latestRun) : "";
          const statusTone = !chatBusy && !activeRun ? checks?.tone : undefined;
          const isFailed = Boolean(!chatBusy && !activeRun && latestRun && (latestRun.status === "failed" || checks?.tone === "danger"));
          const branch = latestRun?.branch || card?.id || threadId || "";
          const hasFiles = Boolean(latestRun && latestRun.diff_stats.files > 0 && onReview);
          const canRetry = Boolean(
            latestRun &&
              ["failed", "interrupted", "cancelled"].includes(latestRun.status) &&
              !activeRun
          );
          return (
            <div className="thread-statusbar" role="status" aria-live="polite" aria-label="Thread status">
              <div className="thread-statusbar-left">
                {branch ? (
                  <span className="thread-statusbar-item" title={latestRun?.worktree || `Isolated worktree for ${branch}`}>
                    <Icon name="branch" size={12} />
                    <span className="thread-statusbar-mono">{branch}</span>
                  </span>
                ) : null}
                {statusLabel ? (
                  <span className={`thread-statusbar-item ${chatBusy || activeRun ? "is-active" : statusTone === "danger" || isFailed ? "is-danger" : statusTone === "success" ? "is-success" : statusTone === "warning" ? "is-warning" : ""}`}>
                    {(chatBusy || activeRun) ? <span className="chat-working-dot" aria-hidden="true" /> : (
                      <Icon name={statusTone === "success" ? "check" : statusTone === "danger" || isFailed ? "warn" : statusTone === "warning" ? "warn" : "pulse"} size={12} />
                    )}
                    <span>{statusLabel}</span>
                  </span>
                ) : null}
              </div>
              <div className="thread-statusbar-right">
                {hasFiles ? (
                  <button
                    className="thread-statusbar-action"
                    onClick={openChanges}
                    aria-label={`${latestRun!.diff_stats.files} ${latestRun!.diff_stats.files === 1 ? "file" : "files"} changed`}
                  >
                    <Icon name="code" size={12} />
                    <span>{latestRun!.diff_stats.files} {latestRun!.diff_stats.files === 1 ? "file" : "files"}</span>
                  </button>
                ) : null}
                {canRetry ? (
                  <button className="thread-statusbar-action" disabled={startingRun} onClick={() => handleStartRun(latestRun!.id)}>
                    <Icon name="refresh" size={12} />
                    <span>{/api key|invalid_api_key|unauthori[sz]ed|401|authentication|sign in|auth/i.test(latestRun!.error || "") ? "Retry after sign-in" : "Retry"}</span>
                  </button>
                ) : null}
              </div>
            </div>
          );
        })()}
        {latestRun?.error && !activeRun && !chatBusy && (
          <div className="composer-error" role="alert">
            <p>{latestRun.error}</p>
            {/api key|invalid_api_key|unauthori[sz]ed|401|authentication|sign in|auth/i.test(latestRun.error) && (
              <p className="mt-1 text-muted">
                This is a provider sign-in problem, not a code failure. Sign in to the selected
                provider (or choose a model you can access), then retry. Your worktree is preserved.
              </p>
            )}
          </div>
        )}
        {newOutput && (
          <button
            className="jump-to-latest"
            aria-label="Jump to latest messages"
            onClick={() => {
              stickToBottom.current = true;
              setNewOutput(false);
              messagesEndRef.current?.scrollIntoView({ behavior: "auto" });
            }}
          >
            Jump to latest
          </button>
        )}
        <QueuedMessagesPanel
          messages={queuedMessages}
          onSendNow={(id) => {
            const target = queuedMessages.find((m) => m.id === id);
            if (!target) return;
            setQueuedMessages((prev) => prev.filter((m) => m.id !== id));
            if (threadId) {
              void startThreadChat(threadId, {
                text: target.text,
                provider: agent.backend === "claude" ? "claude-code" : agent.backend,
                model: model.trim() || undefined,
                board: boardName,
              }).then(() => {
                void fetchThread(threadId, boardName).then((next) => {
                  if (next) setThread(next);
                });
              });
            }
          }}
          onEdit={(id) => {
            const target = queuedMessages.find((m) => m.id === id);
            if (!target) return;
            setQueuedMessages((prev) => prev.filter((m) => m.id !== id));
            composerRef.current?.setDraft(target.text);
          }}
          onDelete={(id) => {
            setQueuedMessages((prev) => prev.filter((m) => m.id !== id));
          }}
        />
        {pendingAgentQuestion && pendingAgentQuestion.eventId !== dismissedQuestionId && (
          <QuestionDock
            question={pendingAgentQuestion}
            busy={answeringQuestion}
            error={answerError}
            onSubmit={handleAnswerQuestion}
            onDismiss={() => setDismissedQuestionId(pendingAgentQuestion.eventId)}
          />
        )}
        <ThreadComposerContainer
          key={`${scope}:${threadId || "new"}`}
          ref={composerRef}
          scope={scope}
          threadKey={threadId || "new"}
          mode={chatMode}
          onModeChange={setChatMode}
          agent={agent}
          attachments={attachments}
          onAttachmentsChange={setAttachments}
          onSubmitText={handleSendMessage}
          showSuggestions={
            !latestRun?.error &&
            !sendError &&
            !displayEvents.some((event) => event.kind === "run_failed" && (!event.run_id || event.run_id.startsWith("chat_")))
          }
          onQueueText={(text) => {
            setQueuedMessages((prev) => [
              ...prev,
              {
                id: `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
                text,
                createdAt: new Date().toISOString(),
                mode: chatMode,
              },
            ]);
          }}
          onAction={handleComposerAction}
          busy={submitting || startingRun || Boolean(runBusyId)}
          error={sendError}
          active={chatBusy || Boolean(activeRun)}
          onStop={
            chatBusy
              ? handleStopChat
              : activeRun
              ? () => void handleStopRun(activeRun)
              : undefined
          }
        />
      </div>
    </section>
  );
}
