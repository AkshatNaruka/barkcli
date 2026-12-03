"use client";

import { useState } from "react";
import { RECORDED_RUN } from "@/lib/recorded-run";

const STEP_MS = 230;

/**
 * The hero's signature: a real `barkcli run` replayed as the ordered log it
 * is. `seq` is the line's position in the transcript; the kind column names
 * the stage. Lines settle in once, in order (no motion when reduced).
 */
export function RunReplay() {
  const [take, setTake] = useState(0);
  const { lines, summary } = RECORDED_RUN;
  const doneDelay = lines.length * STEP_MS + 120;

  return (
    <figure className="overflow-hidden rounded-xl border border-rule bg-graphite shadow-[0_24px_60px_-30px_rgba(0,0,0,0.8)]">
      <div className="flex items-center justify-between gap-4 border-b border-rule px-4 py-2.5">
        <p className="truncate font-mono text-[12px] text-fog">
          <span className="text-paper">run log</span>
          <span className="mx-2 text-rule">/</span>
          {RECORDED_RUN.command}
        </p>
        <button
          type="button"
          onClick={() => setTake((t) => t + 1)}
          className="shrink-0 rounded px-2 py-0.5 font-mono text-[11px] text-fog transition-colors hover:text-paper"
        >
          Replay
        </button>
      </div>

      <ol key={take} className="px-1 py-3 font-mono text-[11.5px] leading-[1.75] sm:px-2 sm:text-[12.5px]" aria-label="Recorded barkcli run, in order">
        {lines.map((line, i) => (
          <li
            key={i}
            className="log-line grid grid-cols-[2rem_1fr] items-baseline gap-2 rounded px-2 hover:bg-white/[0.025] sm:grid-cols-[2.6rem_4.6rem_1fr]"
            style={{ animationDelay: `${i * STEP_MS}ms` }}
          >
            <span className="select-none text-right tabular-nums text-fog/45">{String(i + 1).padStart(3, "0")}</span>
            <span className={`hidden sm:inline ${line.kind === "gate" || line.kind === "merge" ? "text-signal" : "text-fog/70"}`}>{line.kind}</span>
            <span className="min-w-0 break-words text-paper/90">{line.text}</span>
          </li>
        ))}
      </ol>

      <figcaption
        key={`s${take}`}
        className="log-line flex flex-wrap items-center gap-x-5 gap-y-1 border-t border-rule px-4 py-3 font-mono text-[12px] text-fog"
        style={{ animationDelay: `${doneDelay}ms` }}
      >
        <span>
          <span className="text-paper">{summary.completed}/{summary.tasks}</span> tasks merged
        </span>
        <span>
          gate <span className="text-paper">{summary.gate}</span> · {summary.testsPassed} passed
        </span>
        <span>
          {summary.diff.files} files <span className="text-paper">+{summary.diff.additions}</span>
        </span>
        <span>{summary.seconds}s</span>
      </figcaption>
    </figure>
  );
}
