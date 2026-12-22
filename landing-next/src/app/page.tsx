"use client";

import React, { useEffect, useId, useRef, useState } from "react";
import Link from "next/link";
import Image from "next/image";
import { Check, Copy, ArrowRight, Terminal } from "lucide-react";
import { Footer } from "@/components/Footer";
import { ScrollRegion } from "@/components/home/primitives";

const MAC_APP_INSTALL =
  "curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install-app.sh | sh";
const CLI_INSTALL =
  "curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh";

const NAV = [
  { href: "#pipeline", label: "Pipeline" },
  { href: "#agents", label: "Agents" },
  { href: "#memory", label: "Memory" },
];

const PROOF = [
  { label: "Plan before code", value: "Intent becomes a spec with acceptance criteria." },
  { label: "Isolated work", value: "Each agent runs in its own git worktree." },
  { label: "Gate over self-report", value: "A task is done only when tests pass." },
];

function InstallBlock() {
  const [tab, setTab] = useState<"app" | "cli">("app");
  const [copied, setCopied] = useState(false);
  const cmd = tab === "app" ? MAC_APP_INSTALL : CLI_INSTALL;
  const copy = () => {
    navigator.clipboard.writeText(cmd);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };
  return (
    <div className="w-full max-w-[640px]">
      <div className="flex items-center gap-4 mb-3 text-[12px] font-mono uppercase tracking-[0.12em]">
        <button
          type="button"
          onClick={() => setTab("app")}
          className={tab === "app" ? "text-paper" : "text-fog hover:text-paper transition-colors"}
        >
          macOS app
        </button>
        <button
          type="button"
          onClick={() => setTab("cli")}
          className={tab === "cli" ? "text-paper" : "text-fog hover:text-paper transition-colors"}
        >
          CLI
        </button>
      </div>
      <div className="flex items-center gap-3 rounded-2xl border border-white/10 bg-white/[0.04] px-4 py-3 backdrop-blur-sm">
        <span className="text-signal select-none" aria-hidden="true">$</span>
        <ScrollRegion
          as="code"
          label={tab === "app" ? "macOS app install command" : "CLI install command"}
          className="flex-1 whitespace-nowrap font-mono text-[12px] text-paper/85 [scrollbar-width:none]"
        >
          {cmd}
        </ScrollRegion>
        <button
          type="button"
          onClick={copy}
          className="shrink-0 rounded-lg p-2 text-fog hover:text-paper hover:bg-white/5 transition-colors"
          aria-label="Copy install command"
        >
          {copied ? <Check className="w-4 h-4 text-signal" /> : <Copy className="w-4 h-4" />}
        </button>
      </div>
      <p className="mt-3 text-[12px] text-fog">
        {tab === "app"
          ? "Installs Bark.app for Apple silicon. The local server is built in."
          : "Installs the barkcli binary. Works on macOS and Linux."}
      </p>
    </div>
  );
}

function Shot({
  src,
  alt,
  label,
  priority = false,
}: {
  src: string;
  alt: string;
  label: string;
  priority?: boolean;
}) {
  return (
    <div className="rounded-[24px] border border-white/10 bg-[#0f1012] p-2 shadow-[0_30px_100px_rgba(0,0,0,0.45)]">
      <div className="flex items-center gap-2 px-3 py-2 border-b border-white/6">
        <div className="flex gap-1.5">
          <span className="w-2.5 h-2.5 rounded-full bg-white/10" />
          <span className="w-2.5 h-2.5 rounded-full bg-white/10" />
          <span className="w-2.5 h-2.5 rounded-full bg-white/10" />
        </div>
        <span className="ml-2 font-mono text-[10px] uppercase tracking-[0.14em] text-fog">{label}</span>
      </div>
      <div className="overflow-hidden rounded-[16px] bg-[#0b0c0e]">
        <Image
          src={src}
          alt={alt}
          width={2880}
          height={1800}
          priority={priority}
          className="w-full h-auto block"
        />
      </div>
    </div>
  );
}

export default function Home() {
  const [menuOpen, setMenuOpen] = useState(false);
  const menuId = useId();
  const menuButtonRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    function onKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") {
        setMenuOpen(false);
        menuButtonRef.current?.focus();
      }
    }
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [menuOpen]);

  return (
    <div className="min-h-screen bg-ink text-paper selection:bg-signal/20">
      {/* Header & Nav */}
      <header className="fixed top-0 inset-x-0 z-50 border-b border-white/6 bg-ink/80 backdrop-blur-xl">
        <nav aria-label="Main" className="mx-auto max-w-[1240px] px-6">
          <div className="h-16 flex items-center justify-between gap-6">
            <Link href="/" className="flex items-center gap-2.5 shrink-0">
              <div className="w-8 h-8 rounded-lg bg-signal flex items-center justify-center">
                <svg viewBox="0 0 100 100" className="w-5 h-5" fill="none" stroke="white" strokeWidth="5.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d="M 30 25 C 42 18, 58 18, 70 25" />
                  <path d="M 30 25 C 16 27, 11 39, 12 51 C 13 60, 21 61, 27 53 C 30 48, 30 41, 30 35" />
                  <path d="M 70 25 C 84 27, 89 39, 88 51 C 87 60, 79 61, 73 53 C 70 48, 70 41, 70 35" />
                  <path d="M 30 43 C 26 56, 28 67, 35 74 C 41 79.5, 59 79.5, 65 74 C 72 67, 74 56, 70 43" />
                  <path d="M 43.5 55 C 47 52.5, 53 52.5, 56.5 55 C 55 59.5, 52 63, 50 64 C 48 63, 45 59.5, 43.5 55 Z" fill="white" stroke="none" />
                  <path d="M 50 64 L 50 70 M 44.5 70 C 47.5 72.5, 52.5 72.5, 55.5 70" strokeWidth="5" />
                </svg>
              </div>
              <span className="font-semibold tracking-tight text-[17px]">bark</span>
            </Link>

            <div className="hidden md:flex items-center gap-7 text-[13px] text-fog">
              {NAV.map((n) => (
                <a key={n.href} href={n.href} className="hover:text-paper transition-colors">
                  {n.label}
                </a>
              ))}
              <Link href="/docs" className="hover:text-paper transition-colors">Docs</Link>
            </div>

            <div className="flex items-center gap-2">
              <button
                ref={menuButtonRef}
                type="button"
                aria-expanded={menuOpen}
                aria-controls={menuId}
                aria-label="Toggle navigation menu"
                onClick={() => setMenuOpen((prev) => !prev)}
                className="inline-flex items-center gap-1.5 rounded-full border border-white/15 px-3.5 py-2 text-[13px] text-fog hover:text-paper hover:border-white/30 transition-colors md:hidden cursor-pointer"
              >
                <span>{menuOpen ? "Close" : "Menu"}</span>
              </button>
              <a
                href="#install"
                className="inline-flex items-center gap-2 rounded-full bg-paper text-ink px-4 py-2 text-[13px] font-medium hover:bg-white transition-colors"
              >
                Download
              </a>
            </div>
          </div>

          <div
            id={menuId}
            hidden={!menuOpen}
            className={menuOpen ? "border-t border-white/10 py-3 md:hidden" : "hidden"}
          >
            <div className="flex flex-col gap-1 text-[14px] text-fog">
              {NAV.map((n) => (
                <a
                  key={n.href}
                  href={n.href}
                  onClick={() => setMenuOpen(false)}
                  className="rounded-lg px-3 py-2 hover:bg-white/5 hover:text-paper transition-colors"
                >
                  {n.label}
                </a>
              ))}
              <Link
                href="/docs"
                onClick={() => setMenuOpen(false)}
                className="rounded-lg px-3 py-2 hover:bg-white/5 hover:text-paper transition-colors"
              >
                Docs
              </Link>
            </div>
          </div>
        </nav>
      </header>

      <main id="main-content" tabIndex={-1} className="pt-16">
        {/* Hero */}
        <section className="px-6 pt-20 md:pt-28 pb-10">
          <div className="mx-auto max-w-[1240px]">
            <p className="font-mono text-[11px] uppercase tracking-[0.18em] text-signal mb-6">
              The management layer for AI agents
            </p>
            <h1 className="max-w-[980px] text-[40px] leading-[1.06] tracking-[-0.035em] font-medium md:text-[72px] md:leading-[1.02]">
              Intent in.
              <br />
              <span className="text-paper/55">Merged work out.</span>
            </h1>
            <p className="mt-7 max-w-[680px] text-[17px] leading-[1.75] text-fog md:text-[19px]">
              barkcli turns what you want into a plan, runs agents in isolated git worktrees,
              checks the work with your tests, and hands back only what passes.
            </p>

            <div className="mt-10 flex flex-wrap items-center gap-4">
              <a
                href="#install"
                className="inline-flex items-center gap-2 rounded-full bg-signal px-6 py-3 text-[14px] font-medium text-ink hover:brightness-110 transition-all"
              >
                Install Bark
                <ArrowRight className="w-4 h-4" />
              </a>
              <a
                href="#pipeline"
                className="inline-flex items-center gap-2 rounded-full border border-white/12 px-6 py-3 text-[14px] font-medium text-paper hover:bg-white/5 transition-colors"
              >
                See how it works
              </a>
            </div>

            <div className="mt-14 grid gap-6 md:grid-cols-3 max-w-[980px]">
              {PROOF.map((p) => (
                <div key={p.label} className="border-t border-white/10 pt-4">
                  <p className="text-[13px] font-medium text-paper">{p.label}</p>
                  <p className="mt-2 text-[13px] leading-[1.7] text-fog">{p.value}</p>
                </div>
              ))}
            </div>
          </div>
        </section>

        {/* Hero screenshot */}
        <section className="px-6 pb-8 md:pb-16">
          <div className="mx-auto max-w-[1280px]">
            <Shot
              src="/screenshots/board-light.png"
              alt="Bark board view showing tasks moving from planned work to review"
              label="Bark app · real board view"
              priority
            />
            <p className="mt-4 text-center font-mono text-[11px] tracking-[0.08em] text-fog/80">
              Real screenshot from the Bark app.
            </p>
          </div>
        </section>

        {/* Pipeline */}
        <section id="pipeline" className="px-6 py-20 md:py-28 border-t border-white/6">
          <div className="mx-auto max-w-[1240px] grid gap-12 lg:grid-cols-[420px_1fr] lg:gap-16 items-start">
            <div>
              <p className="font-mono text-[11px] uppercase tracking-[0.18em] text-signal mb-5">Pipeline</p>
              <h2 className="text-[34px] leading-[1.1] tracking-[-0.03em] font-medium md:text-[52px]">
                A plan that builds itself.
              </h2>
              <p className="mt-6 text-[16px] leading-[1.85] text-fog">
                Write the intent in plain language. Bark turns it into a spec and agent-ready tasks,
                so work starts from a clear definition of “done” instead of a vague prompt.
              </p>
              <ul className="mt-8 space-y-4">
                {[
                  "Intent becomes a verifiable spec with acceptance criteria.",
                  "Tasks are scoped so an agent knows what to change.",
                  "Every step is visible — no hidden magic, just files and git.",
                ].map((t) => (
                  <li key={t} className="flex gap-3 text-[14px] leading-[1.75] text-paper/85">
                    <span className="mt-2 h-1.5 w-1.5 shrink-0 rounded-full bg-signal" />
                    <span>{t}</span>
                  </li>
                ))}
              </ul>
            </div>
            <Shot
              src="/screenshots/mind-dark.png"
              alt="Bark memory and project context view"
              label="Bark app · memory and context"
            />
          </div>
        </section>

        {/* Agents */}
        <section id="agents" className="px-6 py-20 md:py-28 border-t border-white/6">
          <div className="mx-auto max-w-[1240px] grid gap-12 lg:grid-cols-[1fr_420px] lg:gap-16 items-start">
            <div className="order-2 lg:order-1">
              <Shot
                src="/screenshots/brain-dark.png"
                alt="Bark codebase brain showing project structure"
                label="Bark app · codebase brain"
              />
            </div>
            <div className="order-1 lg:order-2">
              <p className="font-mono text-[11px] uppercase tracking-[0.18em] text-signal mb-5">Agents</p>
              <h2 className="text-[34px] leading-[1.1] tracking-[-0.03em] font-medium md:text-[52px]">
                Agents do the work. Tests decide.
              </h2>
              <p className="mt-6 text-[16px] leading-[1.85] text-fog">
                Each agent works in its own git worktree on the CLI you already use — Claude Code,
                Codex, or OpenCode. Bark runs the gate. If tests fail, it doesn’t merge.
              </p>
              <div className="mt-8 rounded-2xl border border-white/10 bg-white/[0.03] p-5 font-mono text-[12px] leading-[1.9] text-paper/80">
                <div className="text-fog">$ barkcli run "Add a health check endpoint" --yes</div>
                <div className="mt-3 text-terminal-ok">OK  intent planned into tasks</div>
                <div className="text-terminal-ok">OK  agent working in isolated worktree</div>
                <div className="text-terminal-ok">OK  gate passed (tests exit 0)</div>
                <div className="text-[#b7791f]">→   ready for review</div>
              </div>
              <p className="mt-4 text-[12px] text-fog">
                Gate over self-report: passing tests are the merge contract.
              </p>
            </div>
          </div>
        </section>

        {/* Memory / MCP */}
        <section id="memory" className="px-6 py-20 md:py-28 border-t border-white/6">
          <div className="mx-auto max-w-[1240px] grid gap-12 lg:grid-cols-[420px_1fr] lg:gap-16 items-start">
            <div>
              <p className="font-mono text-[11px] uppercase tracking-[0.18em] text-signal mb-5">Memory &amp; MCP</p>
              <h2 className="text-[34px] leading-[1.1] tracking-[-0.03em] font-medium md:text-[52px]">
                Bring your context to any agent.
              </h2>
              <p className="mt-6 text-[16px] leading-[1.85] text-fog">
                Bark keeps project memory and a living context file in the repo, and exposes it over MCP.
                Connect Claude, Codex, Cursor, or any MCP client so the agent works with real project state.
              </p>
              <div className="mt-8 rounded-2xl border border-white/10 bg-[#0f1012] overflow-hidden">
                <div className="px-4 py-3 border-b border-white/8 flex items-center gap-2">
                  <Terminal className="w-3.5 h-3.5 text-fog" />
                  <span className="font-mono text-[10px] uppercase tracking-[0.14em] text-fog">MCP setup</span>
                </div>
                <ScrollRegion
                  as="pre"
                  label="MCP server configuration JSON"
                  className="p-4 font-mono text-[12px] leading-[1.8] text-paper/85"
                >
{`{
  "mcpServers": {
    "barkcli": {
      "command": "barkcli",
      "args": ["mcp"]
    }
  }
}`}
                </ScrollRegion>
              </div>
              <p className="mt-4 text-[12px] text-fog">
                Project context lives in <code className="text-paper/80">project_context.md</code>. Memory, specs, and board state stay in the repo.
              </p>
            </div>
            <Shot
              src="/screenshots/calendar-light.png"
              alt="Bark app calendar view showing scheduled work"
              label="Bark app · calendar view"
            />
          </div>
        </section>

        {/* Install / CTA */}
        <section id="install" className="px-6 py-20 md:py-28 border-t border-white/6">
          <div className="mx-auto max-w-[1240px] grid gap-12 lg:grid-cols-[1fr_1fr] lg:gap-16 items-end">
            <div>
              <p className="font-mono text-[11px] uppercase tracking-[0.18em] text-signal mb-5">Get started</p>
              <h2 className="text-[34px] leading-[1.1] tracking-[-0.03em] font-medium md:text-[56px] max-w-[620px]">
                Try Bark on a real project.
              </h2>
              <p className="mt-6 max-w-[560px] text-[16px] leading-[1.85] text-fog">
                Install the app or the CLI, point it at a repo, and run one intent. Bark keeps the plan,
                the agent work, and the proof in your project.
              </p>
              <div className="mt-8 flex flex-wrap gap-5 text-[13px]">
                <Link href="/docs" className="text-paper underline decoration-white/20 underline-offset-4 hover:decoration-signal transition-colors">
                  Read the docs
                </Link>
                <a href="https://github.com/AkshatNaruka/barkcli" target="_blank" rel="noopener noreferrer" className="text-fog hover:text-paper transition-colors">
                  View source on GitHub
                </a>
              </div>
            </div>
            <div className="lg:justify-self-end w-full max-w-[640px]">
              <InstallBlock />
            </div>
          </div>
        </section>
      </main>

      <Footer />
    </div>
  );
}
