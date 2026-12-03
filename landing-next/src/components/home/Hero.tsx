import Link from "next/link";
import { CopyCommand, GITHUB, INSTALL_CLI, MAC_DMG } from "./primitives";
import { RunReplay } from "./RunReplay";
import { RECORDED_RUN } from "@/lib/recorded-run";

export function Hero() {
  return (
    <section className="mx-auto max-w-[1120px] px-6 pb-20 pt-16 sm:pt-24" aria-labelledby="hero-title">
      <div className="grid items-start gap-12 lg:grid-cols-[minmax(0,5fr)_minmax(0,7fr)] lg:gap-14">
        <div className="min-w-0 lg:pt-6">
          <h1 id="hero-title" className="text-[40px] font-semibold leading-[1.04] tracking-[-0.035em] text-paper sm:text-[54px]">
            The management layer for AI&nbsp;agents
          </h1>
          <p className="mt-6 max-w-[30rem] text-[17px] leading-relaxed text-fog">
            Describe the work. barkcli plans it, runs your coding agents in isolated git worktrees, lets your
            tests decide what passes, and merges only that.
          </p>

          <div className="mt-9 max-w-[30rem]">
            <CopyCommand command={INSTALL_CLI} label="Install the barkcli CLI" />
            <div className="mt-4 flex flex-wrap items-center gap-x-6 gap-y-2 text-sm">
              <Link href="/docs/getting-started" className="font-medium text-paper underline decoration-rule underline-offset-4 transition-colors hover:decoration-paper">
                Get started
              </Link>
              <a href={GITHUB} className="text-fog transition-colors hover:text-paper">
                Source on GitHub
              </a>
              <a href={MAC_DMG} className="text-fog transition-colors hover:text-paper">
                macOS app (.dmg)
              </a>
            </div>
          </div>

          <p className="mt-10 max-w-[30rem] border-l border-rule pl-4 text-[13px] leading-relaxed text-fog/80">
            The log is a real run, recorded {RECORDED_RUN.recordedAt}. A script played the coding agent so it costs
            nothing to reproduce:{" "}
            <a href={`${GITHUB}/blob/master/landing-next/scripts/record-demo.sh`} className="text-fog underline decoration-rule underline-offset-4 hover:text-paper">
              record-demo.sh
            </a>
            .
          </p>
        </div>

        <RunReplay />
      </div>
    </section>
  );
}
