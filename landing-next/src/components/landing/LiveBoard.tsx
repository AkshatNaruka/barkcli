"use client";

import Link from "next/link";
import { GitBranch, MessageSquare, ShieldCheck, CircleDot } from "lucide-react";

type Lane = {
  id: string;
  title: string;
  tone: string;
  cards: {
    title: string;
    id: string;
    agent: string;
    branch: string;
    status: string;
    detail: string;
  }[];
};

// Demo data mirrors barkcli's real status groups (needs_you / running / review /
// settled) and is explicitly labelled a simulation — no invented live metrics.
const LANES: Lane[] = [
  {
    id: "needs-you",
    title: "Needs you",
    tone: "text-[#E5AA7A]",
    cards: [
      {
        title: "Pick the final titlebar metrics",
        id: "#322",
        agent: "planner",
        branch: "bark/titlebar-metrics",
        status: "Input needed · 2m ago",
        detail: "An agent asked which metrics belong in the preview.",
      },
    ],
  },
  {
    id: "working",
    title: "Working",
    tone: "text-[#8ab4f8]",
    cards: [
      {
        title: "Tighten hero window border alignment",
        id: "working-1",
        agent: "worker",
        branch: "bark/window-border",
        status: "Editing file · 3m ago",
        detail: "Isolated worktree · gate pending",
      },
      {
        title: "Remove stale generated icon imports",
        id: "working-2",
        agent: "worker",
        branch: "bark/stale-icons",
        status: "Deleting file · 14m ago",
        detail: "Isolated worktree · 4/4 steps",
      },
    ],
  },
  {
    id: "review",
    title: "In review",
    tone: "text-[#d99a2b]",
    cards: [
      {
        title: "Verify preview environment variables",
        id: "#415",
        agent: "evaluator",
        branch: "bark/preview-env",
        status: "8/44 passed · 18m ago",
        detail: "Gate failed — feedback sent to owning worker",
      },
    ],
  },
  {
    id: "ready",
    title: "Ready to merge",
    tone: "text-[#46b585]",
    cards: [
      {
        title: "Ship Orchestrator logo in top navigation",
        id: "#326",
        agent: "worker",
        branch: "bark/topbar-logo",
        status: "Mergeable · 3h ago",
        detail: "Test gate passed · SHA-256 receipt sealed",
      },
    ],
  },
];

export function LiveBoard() {
  return (
    <div className="w-full rounded-2xl border border-white/10 bg-[#0d0d0f]/90 p-4 shadow-2xl shadow-black/60 backdrop-blur">
      <div className="mb-4 flex items-center justify-between border-b border-white/5 pb-3">
        <div className="flex items-center gap-2">
          <span className="h-2 w-2 rounded-full bg-[#46b585]" />
          <span className="font-mono text-[11px] uppercase tracking-widest text-white/50">
            bark · fleet board
          </span>
        </div>
        <span className="rounded-full border border-white/10 px-2 py-0.5 font-mono text-[10px] text-white/40">
          simulated walkthrough
        </span>
      </div>
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        {LANES.map((lane) => (
          <div key={lane.id} className="min-w-0">
            <div className="mb-2 flex items-center justify-between px-1">
              <h3 className={`truncate text-[12px] font-medium ${lane.tone}`}>
                {lane.title}
              </h3>
              <span className="font-mono text-[10px] text-white/30">
                {lane.cards.length}
              </span>
            </div>
            <div className="space-y-2">
              {lane.cards.map((card) => (
                <article
                  key={card.id}
                  className="group rounded-lg border border-white/10 bg-[#141416] p-3 transition-colors hover:border-white/20"
                >
                  <p className="text-[12px] font-medium leading-snug text-white/85">
                    {card.title}
                  </p>
                  <p className="mt-1 font-mono text-[10px] text-white/35">{card.id}</p>
                  <p className="mt-2 flex items-center gap-1.5 truncate font-mono text-[10px] text-white/45">
                    <GitBranch className="h-3 w-3 shrink-0" />
                    {card.branch}
                  </p>
                  <p className="mt-1.5 text-[10px] text-white/45">{card.status}</p>
                  <p className="mt-2 flex items-start gap-1.5 border-t border-white/5 pt-2 text-[10px] leading-snug text-white/35">
                    {lane.id === "needs-you" ? (
                      <MessageSquare className="mt-px h-3 w-3 shrink-0 text-[#E5AA7A]" />
                    ) : lane.id === "ready" ? (
                      <ShieldCheck className="mt-px h-3 w-3 shrink-0 text-[#46b585]" />
                    ) : (
                      <CircleDot className="mt-px h-3 w-3 shrink-0" />
                    )}
                    {card.detail}
                  </p>
                </article>
              ))}
            </div>
          </div>
        ))}
      </div>
      <div className="mt-4 flex items-center justify-between border-t border-white/5 pt-3">
        <p className="text-[11px] text-white/40">
          Lanes are derived from agent activity, checks, and receipts — not hand-updated.
        </p>
        <Link
          href="/compare/clara"
          className="font-mono text-[11px] text-[#E5AA7A] hover:text-white"
        >
          See the facts →
        </Link>
      </div>
    </div>
  );
}
