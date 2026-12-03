import Link from "next/link";
import { SectionHead } from "./primitives";

const ARMS = [
  {
    harness: "Claude Code 2.1.311",
    score: "38.5% ± 3.8",
    note: "public leaderboard",
    href: "https://www.tbench.ai/leaderboard",
  },
  { harness: "DeepSeek Harness (dsh)", score: "not run yet", note: "no public result" },
  { harness: "barkcli native runtime", score: "not run yet", note: "frozen run pending" },
] as const;

const REPORTED = [
  "pass rate with a 95% confidence interval",
  "pass@5",
  "dollars per full run",
  "prompt-cache hit rate",
];

export function Proof() {
  return (
    <section id="benchmark" className="border-t border-rule" aria-labelledby="proof-title">
      <div className="mx-auto max-w-[1120px] px-6 py-20">
        <SectionHead label="proof" title="One model, three harnesses, one public benchmark">
          <p id="proof-title">
            Same model (DeepSeek V4.1 Flash, max effort) on Terminal-Bench 4.1: 66 tasks, 5 trials each, errors
            count as failures. We publish the manifest, every trajectory and the cost, whatever the result.
          </p>
        </SectionHead>

        <div className="mt-10 overflow-x-auto rounded-xl border border-rule">
          <table className="w-full text-left text-sm">
            <thead>
              <tr className="border-b border-rule font-mono text-[11px] uppercase tracking-wider text-fog">
                <th scope="col" className="px-5 py-3 font-normal">Harness</th>
                <th scope="col" className="hidden px-5 py-3 font-normal sm:table-cell">Model</th>
                <th scope="col" className="px-5 py-3 font-normal">TB 4.1 pass rate</th>
              </tr>
            </thead>
            <tbody>
              {ARMS.map((arm) => (
                <tr key={arm.harness} className="border-b border-rule last:border-0">
                  <th scope="row" className="px-4 py-4 font-medium text-paper sm:px-5">{arm.harness}</th>
                  <td className="hidden px-5 py-4 font-mono text-[13px] text-fog sm:table-cell">DeepSeek V4.1 Flash</td>
                  <td className="px-4 py-4 sm:px-5">
                    <span className={arm.score.startsWith("not") ? "font-mono text-[13px] text-fog" : "font-mono text-[15px] text-paper"}>
                      {arm.score}
                    </span>
                    {"href" in arm ? (
                      <a href={arm.href} className="block text-xs sm:ml-3 sm:inline text-fog underline decoration-rule underline-offset-4 hover:text-paper">
                        {arm.note}
                      </a>
                    ) : (
                      <span className="block text-xs text-fog/70 sm:ml-3 sm:inline">{arm.note}</span>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <div className="mt-6 flex flex-col justify-between gap-4 text-sm text-fog sm:flex-row sm:items-center">
          <p>
            Reported for every arm: {REPORTED.join(", ")}.
          </p>
          <Link href="/benchmark" className="shrink-0 text-paper underline decoration-rule underline-offset-4 hover:decoration-paper">
            Methodology
          </Link>
        </div>
      </div>
    </section>
  );
}
