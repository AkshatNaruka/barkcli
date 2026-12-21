import Link from "next/link";
import { FEATURES_DATA, claimFor } from "@/lib/features";
import { MCP_TOOL_COUNT } from "@/lib/mcp";
import { Footer } from "@/components/Footer";

export const metadata = {
  title: "Features",
  description:
    "What barkcli ships: intent in, plans out, isolated worktrees, the test gate and a merge train — plus memory, threads, automations and the tools around them.",
};

/**
 * The features index is generated from `lib/features.ts`, the same source as
 * each feature page, so the two can never say different things. Every entry
 * there is backed by code and named tests in `lib/claims.json`.
 */
export default function FeaturesPage() {
  return (
    <div className="min-h-screen bg-[#0b0c0e] text-white selection:bg-[#f2a93b]/30 selection:text-white">
      <section className="px-6 pt-16 pb-10">
        <div className="mx-auto max-w-6xl">
          <p className="mb-4 font-mono text-xs uppercase tracking-widest text-[#f5bd63]">Features</p>
          <h1 className="max-w-3xl text-4xl font-bold tracking-tight md:text-5xl">
            Everything around the agent loop
          </h1>
          <p className="mt-5 max-w-2xl text-lg leading-relaxed text-white/60">
            barkcli turns intent into plans, runs each task in its own worktree, gates it on your tests and merges what
            passes. These are the pieces that support that loop. Each page shows real output recorded from barkcli.
          </p>
        </div>
      </section>

      <main id="main-content" tabIndex={-1} className="mx-auto max-w-6xl space-y-16 px-6 pb-28">
        <section aria-label="All features" className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
          {FEATURES_DATA.map((feature) => (
            <Link
              key={feature.slug}
              href={`/features/${feature.slug}`}
              className="group flex flex-col rounded-xl border border-white/10 bg-white/[0.02] p-5 transition-colors hover:border-[#f2a93b]/40"
            >
              <span className="font-mono text-[11px] uppercase tracking-wider text-white/45">{feature.category}</span>
              <span className="mt-2 flex items-center gap-2 text-base font-semibold text-white">
                {feature.title}
                {claimFor(feature.slug).status !== "shipped" && (
                  <span className="rounded border border-white/10 px-1.5 py-0.5 text-[10px] uppercase tracking-wide text-white/50">
                    {claimFor(feature.slug).status}
                  </span>
                )}
              </span>
              <span className="mt-2 text-sm leading-relaxed text-white/60">{feature.description}</span>
              <ul className="mt-4 space-y-1.5 text-xs text-white/55">
                {feature.capabilities.slice(0, 3).map((capability) => (
                  <li key={capability} className="flex gap-2">
                    <span aria-hidden="true" className="text-[#f2a93b]">·</span>
                    <span>{capability.replace(/`/g, "")}</span>
                  </li>
                ))}
              </ul>
              <span className="mt-auto pt-4 font-mono text-xs text-[#f5bd63] group-hover:underline">Read more →</span>
            </Link>
          ))}
        </section>

        <section className="rounded-2xl border border-white/10 bg-white/[0.02] p-8 md:p-10">
          <p className="mb-3 font-mono text-xs uppercase tracking-widest text-[#f5bd63]">Where you use it</p>
          <h2 className="mb-6 text-2xl font-bold md:text-3xl">One repository, several ways in</h2>
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
            {[
              ["macOS app", "Bark.app for Apple silicon, with the server built in."],
              ["Web app", "`barkcli serve --open` runs the same app in your browser."],
              ["Command line", "Every board, run and memory command, with --json output where scripts need it."],
              ["Terminal UI", "`barkcli tui` for boards in the terminal."],
              ["VS Code", "A board editor for *.board files inside VS Code."],
              [`${MCP_TOOL_COUNT} MCP tools`, "`barkcli mcp` exposes boards, specs, tasks and memory to MCP-capable agents."],
            ].map(([title, body]) => (
              <div key={title} className="rounded-xl border border-white/10 p-5">
                <div className="mb-2 text-sm font-semibold text-[#f5bd63]">{title}</div>
                <p className="text-xs leading-relaxed text-white/60">{body.replace(/`/g, "")}</p>
              </div>
            ))}
          </div>
        </section>

        <section className="rounded-2xl border border-amber-500/20 bg-amber-500/[0.02] p-8 md:p-10">
          <p className="mb-3 font-mono text-xs uppercase tracking-widest text-amber-400">Roadmap · not built yet</p>
          <h2 className="mb-3 text-2xl font-bold md:text-3xl">Multiplayer relay</h2>
          <p className="max-w-2xl leading-relaxed text-white/70">
            barkcli is local and account-free today; teams share boards through git. A peer-to-peer relay for live
            collaboration is being designed and is not available yet.
          </p>
        </section>
      </main>

      <Footer />
    </div>
  );
}
