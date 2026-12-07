"use client";

import { useState } from "react";
import Link from "next/link";
import {
  ArrowRight,
  Check,
  CheckCircle2,
  ChevronDown,
  Copy,
  Download,
  GitBranch,
  GitMerge,
  Layers,
  Lock,
  MessageSquare,
  Search,
  ShieldCheck,
  Smartphone,
  Terminal,
  TestTube,
  Cloud,
  Bot,
} from "lucide-react";
import { Footer } from "@/components/Footer";
import {
  ClaudeCodeLogo,
  CodexLogo,
  CursorLogo,
  OpenCodeLogo,
} from "@/components/AgentLogos";
import { LiveBoard } from "./LiveBoard";
import {
  FAQ,
  FEATURE_BLOCKS,
  HERO,
  PRICING,
} from "@/lib/siteSections";

const NAV = [
  { href: "#product", label: "Product" },
  { href: "#board", label: "Board" },
  { href: "#feedback", label: "Feedback loop" },
  { href: "#agents", label: "Agents" },
  { href: "#mobile", label: "Mobile" },
  { href: "#cloud", label: "Cloud" },
  { href: "#pricing", label: "Pricing" },
  { href: "/docs", label: "Docs" },
  { href: "/compare/clara", label: "Compare" },
];

const PIPELINE = [
  { icon: MessageSquare, title: "Intent", text: "Describe the outcome in plain language." },
  { icon: Layers, title: "Plan", text: "barkcli decomposes it into verifiable tasks." },
  { icon: GitBranch, title: "Worktree", text: "Each worker owns an isolated branch and claim scope." },
  { icon: TestTube, title: "Gate", text: "Your tests decide; self-reports never complete a task." },
  { icon: GitMerge, title: "Merge", text: "Passing branches merge in order with sealed receipts." },
];

const INSTALL_METHODS = [
  {
    title: "macOS app",
    command: "curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install-app.sh | sh",
    href: "https://github.com/AkshatNaruka/barkcli/releases/latest/download/Bark.dmg",
    action: "Download .dmg",
    icon: Download,
  },
  {
    title: "CLI (macOS / Linux)",
    command: HERO.install,
    href: "https://github.com/AkshatNaruka/barkcli/releases",
    action: "All releases",
    icon: Terminal,
  },
];

const SECTION_ICON: Record<string, typeof Bot> = {
  Orchestrator: Bot,
  Board: Layers,
  "Feedback loop": MessageSquare,
  Agents: Bot,
  Mobile: Smartphone,
  Cloud: Cloud,
};

function CopyCommand({ command }: { command: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      onClick={() => {
        void navigator.clipboard.writeText(command);
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1600);
      }}
      className="group flex w-full items-center gap-3 rounded-lg border border-white/10 bg-black/40 px-4 py-3 text-left font-mono text-[12px] text-white/70 transition-colors hover:border-white/25"
      aria-label="Copy install command"
    >
      <span className="truncate">$ {command}</span>
      {copied ? (
        <Check className="ml-auto h-4 w-4 shrink-0 text-[#46b585]" />
      ) : (
        <Copy className="ml-auto h-4 w-4 shrink-0 text-white/35 group-hover:text-white/70" />
      )}
    </button>
  );
}

function Eyebrow({ children }: { children: React.ReactNode }) {
  return (
    <p className="mb-3 font-mono text-[11px] font-semibold uppercase tracking-[0.18em] text-[#E5AA7A]">
      {children}
    </p>
  );
}

export function HomeSections() {
  const [openFaq, setOpenFaq] = useState<number | null>(0);

  return (
    <div className="min-h-screen w-full bg-[#060709] text-white selection:bg-[#B8845C]/30">
      {/* Nav */}
      <header className="sticky top-0 z-40 flex h-14 items-center justify-between border-b border-white/10 bg-[#060709]/85 px-5 backdrop-blur-xl md:px-10">
        <Link href="/" className="flex items-center gap-2 no-underline">
          <span className="grid h-7 w-7 place-items-center rounded-md bg-[#B8845C] text-sm font-bold text-white">
            b
          </span>
          <span className="text-sm font-semibold tracking-tight">barkcli</span>
        </Link>
        <nav className="hidden items-center gap-5 lg:flex" aria-label="Main navigation">
          {NAV.map((item) => (
            <Link
              key={item.href}
              href={item.href}
              className="text-[12px] text-white/55 transition-colors hover:text-white"
            >
              {item.label}
            </Link>
          ))}
        </nav>
        <Link
          href="#install"
          className="rounded-md border border-white/20 px-3 py-1.5 text-[12px] font-medium text-white transition-colors hover:bg-white/10"
        >
          Download
        </Link>
      </header>

      {/* Hero */}
      <section id="product" className="relative overflow-hidden border-b border-white/5 px-6 py-20 md:px-10 md:py-28">
        <div className="pointer-events-none absolute inset-0 bark-grid-pattern opacity-30" />
        <div className="pointer-events-none absolute left-1/4 top-10 h-96 w-96 rounded-full bg-[#B8845C]/10 blur-[140px]" />
        <div className="relative mx-auto max-w-6xl">
          <div className="mx-auto max-w-3xl text-center">
            <Eyebrow>{HERO.eyebrow}</Eyebrow>
            <h1 className="text-balance text-4xl font-semibold tracking-tight md:text-6xl">
              Stop babysitting agents.
              <br />
              <span className="bg-gradient-to-r from-[#F0CBA8] via-[#E5AA7A] to-[#B8845C] bg-clip-text text-transparent">
                Start merging verified work.
              </span>
            </h1>
            <p className="mx-auto mt-5 max-w-2xl text-base leading-relaxed text-white/55">
              {HERO.subtitle}
            </p>
            <div className="mx-auto mt-7 max-w-xl">
              <CopyCommand command={HERO.install} />
            </div>
            <div className="mt-6 flex flex-wrap items-center justify-center gap-3">
              <Link
                href="#install"
                className="inline-flex items-center gap-2 rounded-lg bg-[#B8845C] px-5 py-2.5 text-sm font-medium text-white hover:bg-[#a5764f]"
              >
                Download Bark
                <ArrowRight className="h-4 w-4" />
              </Link>
              <Link
                href="https://github.com/AkshatNaruka/barkcli"
                className="inline-flex items-center gap-2 rounded-lg border border-white/20 px-5 py-2.5 text-sm font-medium text-white hover:bg-white/10"
              >
                View on GitHub
              </Link>
            </div>
            <dl className="mt-10 flex flex-wrap justify-center gap-x-10 gap-y-4">
              {HERO.stats.map((stat) => (
                <div key={stat.label} className="text-center">
                  <dt className="font-mono text-2xl text-white">{stat.value}</dt>
                  <dd className="mt-1 text-[11px] uppercase tracking-wide text-white/40">
                    {stat.label}
                  </dd>
                </div>
              ))}
            </dl>
          </div>
          <div className="mt-14">
            <LiveBoard />
          </div>
        </div>
      </section>

      {/* Pipeline */}
      <section className="border-b border-white/5 px-6 py-20 md:px-10">
        <div className="mx-auto max-w-6xl">
          <Eyebrow>The loop</Eyebrow>
          <h2 className="text-3xl font-semibold tracking-tight md:text-4xl">
            Intent in. Verified work out.
          </h2>
          <div className="mt-10 grid gap-3 sm:grid-cols-2 lg:grid-cols-5">
            {PIPELINE.map((step, index) => (
              <div key={step.title} className="rounded-xl border border-white/10 bg-white/[0.02] p-5">
                <div className="flex items-center justify-between">
                  <step.icon className="h-5 w-5 text-[#E5AA7A]" />
                  <span className="font-mono text-[11px] text-white/30">
                    0{index + 1}
                  </span>
                </div>
                <h3 className="mt-4 text-sm font-semibold">{step.title}</h3>
                <p className="mt-2 text-[12px] leading-relaxed text-white/45">{step.text}</p>
              </div>
            ))}
          </div>
        </div>
      </section>

      {/* Feature blocks */}
      {FEATURE_BLOCKS.map((block, index) => {
        const Icon = SECTION_ICON[block.kicker] ?? Bot;
        const id = block.kicker.toLowerCase().replace(/\s+/g, "-");
        return (
          <section
            key={block.kicker}
            id={id}
            className={`border-b border-white/5 px-6 py-20 md:px-10 ${index % 2 ? "bg-white/[0.015]" : ""}`}
          >
            <div className="mx-auto grid max-w-6xl gap-8 lg:grid-cols-[1fr_360px] lg:items-center">
              <div>
                <Eyebrow>{block.kicker}</Eyebrow>
                <div className="flex flex-wrap items-center gap-3">
                  <h2 className="text-3xl font-semibold tracking-tight md:text-4xl">
                    {block.title}
                  </h2>
                  <span
                    className={`rounded-full border px-2 py-0.5 font-mono text-[10px] ${
                      block.state === "Today"
                        ? "border-[#46b585]/30 bg-[#46b585]/10 text-[#46b585]"
                        : block.state === "Partial"
                          ? "border-[#d99a2b]/30 bg-[#d99a2b]/10 text-[#d99a2b]"
                          : "border-white/15 text-white/45"
                    }`}
                  >
                    {block.state}
                  </span>
                </div>
                <p className="mt-4 max-w-2xl text-sm leading-relaxed text-white/55">
                  {block.body}
                </p>
                <ul className="mt-6 space-y-2.5">
                  {block.bullets.map((bullet) => (
                    <li key={bullet} className="flex items-start gap-2.5 text-[13px] text-white/60">
                      <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-[#46b585]" />
                      {bullet}
                    </li>
                  ))}
                </ul>
              </div>
              <div className="rounded-xl border border-white/10 bg-[#0d0d0f] p-6">
                <Icon className="h-6 w-6 text-[#E5AA7A]" />
                <p className="mt-5 font-mono text-[11px] uppercase tracking-widest text-white/35">
                  {block.kicker}
                </p>
                <p className="mt-2 text-sm leading-relaxed text-white/55">{block.body}</p>
                {block.kicker === "Agents" && (
                  <div className="mt-5 flex flex-wrap items-center gap-4 border-t border-white/5 pt-5">
                    <ClaudeCodeLogo className="h-5 w-5" />
                    <CodexLogo className="h-5 w-5" />
                    <OpenCodeLogo className="h-5 w-5" />
                    <CursorLogo className="h-5 w-5" />
                  </div>
                )}
                {block.kicker === "Board" && (
                  <div className="mt-5 border-t border-white/5 pt-5">
                    <Link
                      href={`${process.env.NEXT_PUBLIC_PAGES === "1" ? process.env.NEXT_PUBLIC_BASE_PATH || "" : ""}/app/`}
                      className="text-[12px] text-[#E5AA7A] hover:text-white"
                    >
                      Try the interactive demo →
                    </Link>
                  </div>
                )}
                {block.kicker === "Feedback loop" && (
                  <div className="mt-5 border-t border-white/5 pt-5">
                    <code className="font-mono text-[11px] text-white/45">
                      barkcli run &lt;card&gt; --resume
                    </code>
                  </div>
                )}
                {(block.kicker === "Mobile" || block.kicker === "Cloud") && (
                  <p className="mt-5 flex items-center gap-2 border-t border-white/5 pt-5 text-[11px] text-white/40">
                    <Lock className="h-3.5 w-3.5" />
                    Planned. Local work never requires it.
                  </p>
                )}
              </div>
            </div>
          </section>
        );
      })}

      {/* Pricing */}
      <section id="pricing" className="border-b border-white/5 px-6 py-20 md:px-10">
        <div className="mx-auto max-w-5xl">
          <div className="text-center">
            <Eyebrow>Pricing</Eyebrow>
            <h2 className="text-3xl font-semibold tracking-tight md:text-4xl">
              Free locally. Optional team layer.
            </h2>
            <p className="mt-3 text-sm text-white/45">
              No account or credit card for local work.
            </p>
          </div>
          <div className="mt-10 grid gap-4 md:grid-cols-2">
            {PRICING.map((plan) => (
              <div
                key={plan.name}
                className={`rounded-2xl border p-6 ${
                  plan.featured
                    ? "border-[#B8845C]/40 bg-[#B8845C]/[0.06]"
                    : "border-white/10 bg-white/[0.02]"
                }`}
              >
                <div className="flex items-center justify-between">
                  <h3 className="text-lg font-semibold">{plan.name}</h3>
                  {plan.featured && (
                    <span className="rounded-full bg-[#46b585]/10 px-2 py-0.5 font-mono text-[10px] text-[#46b585]">
                      available now
                    </span>
                  )}
                </div>
                <p className="mt-5 font-mono text-3xl text-white">{plan.price}</p>
                <p className="mt-1 text-[11px] text-white/40">{plan.cadence}</p>
                <p className="mt-2 text-[12px] text-white/45">{plan.note}</p>
                <ul className="mt-6 space-y-2">
                  {plan.features.map((feature) => (
                    <li key={feature} className="flex items-start gap-2 text-[12px] text-white/60">
                      <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[#46b585]" />
                      {feature}
                    </li>
                  ))}
                </ul>
                <Link
                  href={plan.href}
                  className={`mt-7 inline-flex items-center gap-2 rounded-lg px-4 py-2 text-sm font-medium ${
                    plan.featured
                      ? "bg-[#B8845C] text-white"
                      : "border border-white/20 text-white hover:bg-white/10"
                  }`}
                >
                  {plan.cta}
                  <ArrowRight className="h-4 w-4" />
                </Link>
              </div>
            ))}
          </div>
        </div>
      </section>

      {/* Install */}
      <section id="install" className="border-b border-white/5 px-6 py-20 md:px-10">
        <div className="mx-auto max-w-3xl">
          <Eyebrow>Install</Eyebrow>
          <h2 className="text-3xl font-semibold tracking-tight md:text-4xl">
            One binary. No server.
          </h2>
          <div className="mt-8 space-y-3">
            {INSTALL_METHODS.map((method) => (
              <div key={method.title} className="rounded-xl border border-white/10 bg-white/[0.02] p-4">
                <div className="mb-3 flex items-center gap-2">
                  <method.icon className="h-4 w-4 text-[#E5AA7A]" />
                  <h3 className="text-sm font-semibold">{method.title}</h3>
                  <a
                    href={method.href}
                    className="ml-auto text-[11px] text-[#E5AA7A] hover:text-white"
                  >
                    {method.action} →
                  </a>
                </div>
                <CopyCommand command={method.command} />
              </div>
            ))}
          </div>
          <p className="mt-5 font-mono text-[11px] text-white/35">
            Every release ships SHA256SUMS and is install-tested in CI.
          </p>
        </div>
      </section>

      {/* FAQ */}
      <section id="faq" className="px-6 py-20 md:px-10">
        <div className="mx-auto max-w-3xl">
          <Eyebrow>FAQ</Eyebrow>
          <h2 className="text-3xl font-semibold tracking-tight md:text-4xl">
            Frequently asked questions
          </h2>
          <div className="mt-8 divide-y divide-white/10 border-y border-white/10">
            {FAQ.map((item, index) => (
              <div key={item.question}>
                <button
                  type="button"
                  onClick={() => setOpenFaq(openFaq === index ? null : index)}
                  className="flex w-full items-center justify-between gap-4 py-4 text-left text-sm font-medium text-white/80"
                  aria-expanded={openFaq === index}
                >
                  {item.question}
                  <ChevronDown
                    className={`h-4 w-4 shrink-0 text-white/40 transition-transform ${
                      openFaq === index ? "rotate-180" : ""
                    }`}
                  />
                </button>
                {openFaq === index && (
                  <p className="pb-5 text-[13px] leading-relaxed text-white/50">{item.answer}</p>
                )}
              </div>
            ))}
          </div>
        </div>
      </section>

      {/* CTA */}
      <section className="px-6 pb-20 md:px-10">
        <div className="mx-auto max-w-3xl rounded-2xl border border-white/10 bg-white/[0.02] p-8 text-center md:p-12">
          <ShieldCheck className="mx-auto h-6 w-6 text-[#E5AA7A]" />
          <h2 className="mt-5 text-2xl font-semibold tracking-tight md:text-3xl">
            Verify the work, not the claim.
          </h2>
          <p className="mt-3 text-sm text-white/50">
            Install barkcli and let your agents earn the merge.
          </p>
          <div className="mt-7 flex flex-wrap justify-center gap-3">
            <Link
              href="#install"
              className="inline-flex items-center gap-2 rounded-lg bg-[#B8845C] px-5 py-2.5 text-sm font-medium text-white"
            >
              Install now
              <ArrowRight className="h-4 w-4" />
            </Link>
            <Link
              href="/docs"
              className="inline-flex items-center gap-2 rounded-lg border border-white/20 px-5 py-2.5 text-sm font-medium text-white hover:bg-white/10"
            >
              <Search className="h-4 w-4" />
              Read the docs
            </Link>
          </div>
        </div>
      </section>

      <Footer />
    </div>
  );
}
