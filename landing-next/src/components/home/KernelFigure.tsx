"use client";

import { useState } from "react";
import { SectionHead } from "./primitives";

type Part = { id: string; name: string; items: string[]; detail: string };

const KERNEL: Part = {
  id: "kernel",
  name: "barkcli-kernel",
  items: ["event log", "bus", "cancel scopes", "budget", "tool pipeline", "registry", "config"],
  detail:
    "The only state is an append-only SQLite event log. Every request to a model can be rebuilt from it, a crash resumes from the last event, and every tool call passes the same deny-first pipeline, sandbox first.",
};

const LEFT: Part[] = [
  {
    id: "providers",
    name: "Providers",
    items: ["Anthropic · DeepSeek", "OpenAI-compatible"],
    detail: "Streaming model adapters with prompt-cache layouts per provider. OpenRouter and Ollama ride the OpenAI-compatible adapter.",
  },
  {
    id: "tools",
    name: "Tools",
    items: ["bash", "read · edit · write", "search", "plan"],
    detail: "A persistent shell plus workspace-confined file tools. Large outputs spill to disk and are fetched on demand instead of flooding context.",
  },
  {
    id: "sandbox",
    name: "Sandbox",
    items: ["Seatbelt (macOS)", "bubblewrap (Linux)"],
    detail: "Deny by default: writes only inside the workspace and a private temp dir, no network unless asked, host sockets unreachable.",
  },
];

const RIGHT: Part[] = [
  {
    id: "context",
    name: "Context",
    items: ["masking", "compaction", "handoff"],
    detail: "Old tool output is masked in logged epochs before anything is summarized, so the cached prefix survives and costs stay low.",
  },
  {
    id: "memory",
    name: "Memory",
    items: ["core memory", "past-session search"],
    detail: "A small capped memory with provenance and file anchors, plus full-text search over this project's past sessions.",
  },
  {
    id: "surfaces",
    name: "Surfaces",
    items: ["CLI", "ACP server", "web app", "MCP"],
    detail: "The same kernel behind the terminal, editors that speak ACP, the desktop and web app, and MCP clients.",
  },
];

function PartCard({ part, side, active, onSelect }: { part: Part; side: "left" | "right"; active: boolean; onSelect: (id: string) => void }) {
  // A hairline from the card into the kernel: each plugin attaches to it.
  const connector =
    side === "left"
      ? "lg:after:left-full lg:after:ml-px"
      : "lg:after:right-full lg:after:mr-px";
  return (
    <button
      type="button"
      onMouseEnter={() => onSelect(part.id)}
      onFocus={() => onSelect(part.id)}
      onClick={() => onSelect(part.id)}
      aria-pressed={active}
      className={`relative w-full rounded-lg border px-4 py-3 text-left transition-colors lg:after:absolute lg:after:top-1/2 lg:after:h-px lg:after:w-8 lg:after:content-[''] ${connector} ${
        active ? "border-signal/60 bg-signal/[0.06] lg:after:bg-signal/70" : "border-rule bg-graphite hover:border-fog/40 lg:after:bg-rule"
      }`}
    >
      <span className="block text-sm font-medium text-paper">{part.name}</span>
      <span className="mt-1 block font-mono text-[11.5px] leading-relaxed text-fog">{part.items.join(" · ")}</span>
    </button>
  );
}

export function KernelFigure() {
  const all = [KERNEL, ...LEFT, ...RIGHT];
  const [active, setActive] = useState("kernel");
  const current = all.find((p) => p.id === active) ?? KERNEL;

  return (
    <section id="architecture" className="border-t border-rule" aria-labelledby="fig-title">
      <div className="mx-auto max-w-[1120px] px-6 py-20">
        <SectionHead label="[ fig. 1 ]" title="A small kernel. Everything else plugs in.">
          <p id="fig-title">
            The runtime is a Rust microkernel. Providers, tools, the sandbox, context and memory are plugins with one
            contract, so each can be tested, swapped or turned off on its own.
          </p>
        </SectionHead>

        <div className="mt-12 grid items-stretch gap-4 lg:grid-cols-[1fr_1.15fr_1fr] lg:gap-x-8">
          <div className="grid gap-3">
            {LEFT.map((p) => (
              <PartCard key={p.id} part={p} side="left" active={active === p.id} onSelect={setActive} />
            ))}
          </div>

          <button
            type="button"
            onMouseEnter={() => setActive("kernel")}
            onFocus={() => setActive("kernel")}
            onClick={() => setActive("kernel")}
            aria-pressed={active === "kernel"}
            className={`flex flex-col justify-center rounded-xl border p-6 text-left transition-colors ${
              active === "kernel" ? "border-signal/60 bg-signal/[0.05]" : "border-rule bg-graphite hover:border-fog/40"
            }`}
          >
            <span className="font-mono text-[13px] text-paper">{KERNEL.name}</span>
            <span className="mt-4 flex flex-wrap gap-1.5">
              {KERNEL.items.map((item) => (
                <span key={item} className="rounded border border-rule bg-ink px-2 py-1 font-mono text-[11px] text-fog">
                  {item}
                </span>
              ))}
            </span>
          </button>

          <div className="grid gap-3">
            {RIGHT.map((p) => (
              <PartCard key={p.id} part={p} side="right" active={active === p.id} onSelect={setActive} />
            ))}
          </div>
        </div>

        <p className="mt-6 min-h-[3.5rem] max-w-[720px] text-[15px] leading-relaxed text-fog" aria-live="polite">
          <span className="font-mono text-xs text-paper">{current.name}</span>
          <span className="mx-2 text-rule">—</span>
          {current.detail}
        </p>
      </div>
    </section>
  );
}
