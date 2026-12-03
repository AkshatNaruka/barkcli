import { SectionHead } from "./primitives";
import { RECORDED_RUN } from "@/lib/recorded-run";

const { summary } = RECORDED_RUN;

// Order matters here — this is the path every change takes — so the steps are numbered.
const STEPS = [
  {
    name: "Intent",
    body: "One sentence becomes a card on your board.",
    artifact: "card add-a-token-bucket-rate-limiter…",
  },
  {
    name: "Plan",
    body: "The card is split into tasks, each with acceptance criteria.",
    artifact: `${summary.tasks} tasks decomposed`,
  },
  {
    name: "Worktree",
    body: "Each task runs in its own git worktree, so agents never touch your checkout.",
    artifact: "bark/task-6b7c0ac2…",
  },
  {
    name: "Gate",
    body: "Your test command decides. Exit 0 or it does not land.",
    artifact: `${summary.gate} · ${summary.testsPassed} passed`,
  },
  {
    name: "Merge train",
    body: "Passing branches merge in order; a conflict goes back for a rebase attempt. Each merge leaves a receipt.",
    artifact: "rcpt_3e5d8ddf6161",
  },
];

export function Pipeline() {
  return (
    <section id="pipeline" className="border-t border-rule" aria-labelledby="pipeline-title">
      <div className="mx-auto max-w-[1120px] px-6 py-20">
        <SectionHead label="management layer" title="Agents do the work. Your tests decide what ships.">
          <p id="pipeline-title">
            barkcli runs Claude Code, Codex, OpenCode or its own native agent the same way. Each step below shows
            what the recorded run above produced at that point.
          </p>
        </SectionHead>

        <ol className="mt-12 grid gap-px overflow-hidden rounded-xl border border-rule bg-rule sm:grid-cols-2 lg:grid-cols-5">
          {STEPS.map((step, i) => (
            <li key={step.name} className="flex flex-col bg-ink p-5">
              <span className="font-mono text-xs text-fog">{String(i + 1).padStart(2, "0")}</span>
              <h3 className="mt-3 text-[15px] font-medium text-paper">{step.name}</h3>
              <p className="mt-2 flex-1 text-[13.5px] leading-relaxed text-fog">{step.body}</p>
              <code className="mt-5 block truncate rounded border border-rule bg-graphite px-2.5 py-1.5 font-mono text-[11.5px] text-paper/85" title={step.artifact}>
                {step.artifact}
              </code>
            </li>
          ))}
        </ol>
      </div>
    </section>
  );
}
