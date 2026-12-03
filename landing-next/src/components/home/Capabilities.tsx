import Link from "next/link";
import { FEATURES_DATA, claimFor } from "@/lib/features";
import { SectionHead } from "./primitives";

function firstSentence(text: string) {
  const m = text.match(/^(.+?[.!?])(\s|$)/);
  return m ? m[1] : text;
}

const STATUS_LABEL = { shipped: "shipped", partial: "partial", planned: "planned" } as const;

export function Capabilities() {
  const items = FEATURES_DATA.map((f) => ({ ...f, claim: claimFor(f.slug) }))
    // Shipped first; order is otherwise the catalogue's.
    .sort((a, b) => Number(b.claim.status === "shipped") - Number(a.claim.status === "shipped"));

  return (
    <section id="features" className="border-t border-rule" aria-labelledby="features-title">
      <div className="mx-auto max-w-[1120px] px-6 py-20">
        <SectionHead label="capabilities" title="What ships today, and what is still partial">
          <p id="features-title">
            Each entry is checked in CI against the code and tests behind it. The site build fails if a claim loses
            its evidence, and partial entries say what is missing on their page.
          </p>
        </SectionHead>

        <ul className="mt-10 grid gap-px overflow-hidden rounded-xl border border-rule bg-rule sm:grid-cols-2 lg:grid-cols-3">
          {items.map((f) => (
            <li key={f.slug} className="bg-ink">
              <Link href={`/features/${f.slug}`} className="group flex h-full flex-col p-5 transition-colors hover:bg-graphite">
                <span className="flex items-center justify-between gap-3">
                  <span className="text-[14.5px] font-medium text-paper">{f.title}</span>
                  <span
                    className={`rounded-full border px-2 py-0.5 font-mono text-[10.5px] ${
                      f.claim.status === "shipped" ? "border-signal/50 text-signal" : "border-rule text-fog"
                    }`}
                  >
                    {STATUS_LABEL[f.claim.status]}
                  </span>
                </span>
                <span className="mt-2 text-[13px] leading-relaxed text-fog">{firstSentence(f.description)}</span>
              </Link>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}
