import Link from "next/link";
import { CopyCommand, GITHUB, INSTALL_CLI, MAC_DMG } from "./primitives";

export function Install() {
  return (
    <section id="install" className="border-t border-rule" aria-labelledby="install-title">
      <div className="mx-auto grid max-w-[1120px] gap-10 px-6 py-20 lg:grid-cols-[minmax(0,5fr)_minmax(0,6fr)] lg:items-center">
        <div className="min-w-0">
          <p className="font-mono text-xs text-fog">install</p>
          <h2 id="install-title" className="mt-3 text-[28px] font-semibold leading-[1.15] tracking-[-0.02em] text-paper sm:text-[34px]">
            One binary. Your machine, your agents, your keys.
          </h2>
          <p className="mt-4 max-w-[28rem] text-[15px] leading-relaxed text-fog">
            No account and no cloud service. MIT licensed. Bring the coding agents you already use, or point the native
            agent at your own model API key.
          </p>
        </div>

        <div className="flex min-w-0 flex-col gap-5">
          <div>
            <p className="mb-2 text-[13px] text-fog">CLI (macOS and Linux)</p>
            <CopyCommand command={INSTALL_CLI} label="Install the barkcli CLI" />
          </div>
          <div>
            <p className="mb-2 text-[13px] text-fog">Then open the app in your project</p>
            <CopyCommand command="barkcli serve --open" label="Start the barkcli web app" />
          </div>
          <div className="flex flex-wrap gap-x-6 gap-y-2 pt-1 text-sm">
            <a href={MAC_DMG} className="text-paper underline decoration-rule underline-offset-4 hover:decoration-paper">
              Download the macOS app (.dmg)
            </a>
            <Link href="/docs/getting-started" className="text-fog hover:text-paper">
              Getting started guide
            </Link>
            <a href={GITHUB} className="text-fog hover:text-paper">
              Source
            </a>
          </div>
        </div>
      </div>
    </section>
  );
}
