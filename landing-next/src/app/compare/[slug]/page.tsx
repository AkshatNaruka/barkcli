import Link from "next/link";
import { notFound } from "next/navigation";
import type { Metadata } from "next";
import { Breadcrumbs } from "@/components/breadcrumbs";
import { ScrollRegion } from "@/components/home/primitives";
import { generatePageMetadata, faqJsonLd, breadcrumbJsonLd } from "@/lib/seo";
import { comparisons, getComparisonBySlug } from "@/lib/comparisons";

interface PageProps {
  params: Promise<{ slug: string }>;
}

export async function generateStaticParams() {
  return comparisons.map((c) => ({ slug: c.slug }));
}

export async function generateMetadata({ params }: PageProps): Promise<Metadata> {
  const { slug } = await params;
  const comp = getComparisonBySlug(slug);
  if (!comp) return {};

  return generatePageMetadata({
    title: `barkcli vs ${comp.name} — Comparison`,
    description: comp.description,
    path: `/compare/${slug}`,
  });
}

export default async function ComparisonPage({ params }: PageProps) {
  const { slug } = await params;
  const comp = getComparisonBySlug(slug);
  if (!comp) notFound();

  return (
    <>
      <Breadcrumbs
        items={[
          { label: "Compare", href: "/compare" },
          { label: comp.name, href: `/compare/${slug}` },
        ]}
      />

      <h1 className="mb-4 text-4xl font-bold tracking-tight">{comp.tagline}</h1>

      {/* Answer-first block: self-contained, 40-60 words, extractable by AI engines. */}
      <section aria-labelledby="compare-summary" className="mb-10 rounded-xl border border-white/10 bg-white/5 p-6">
        <h2 id="compare-summary" className="mb-2 text-lg font-semibold">
          Short answer
        </h2>
        <p className="max-w-3xl text-base leading-relaxed text-white/70">
          {comp.slug === "clara"
            ? "barkcli and Clara both keep project work inside a git repository. Clara is a Markdown board with a linked project wiki; barkcli is a Rust management layer that adds SHA-256 verification receipts, test-gated merges, pre-execution sandboxing, and bidirectional ACP. Pick Clara for a lightweight wiki-style board; pick barkcli when verifiable agent output matters."
            : comp.verdict}
        </p>
        {comp.verifiedAt && (
          <p className="mt-3 text-xs text-white/40">Facts last verified: {comp.verifiedAt}</p>
        )}
      </section>

      <p className="mb-12 text-lg text-white/60">{comp.description}</p>

      {/* Feature Comparison Table */}
      <div className="mb-12">
        <h2 className="mb-4 text-2xl font-bold">Feature Comparison</h2>
        <ScrollRegion
          as="div"
          label={`Feature comparison between barkcli and ${comp.name}`}
          className="rounded-xl border border-white/10"
        >
          <table className="w-full text-left text-sm">
            <thead>
              <tr className="border-b border-white/10 bg-white/5">
                <th className="p-4 font-semibold">Feature</th>
                <th className="p-4 font-semibold">barkcli</th>
                <th className="p-4 font-semibold">{comp.name}</th>
              </tr>
            </thead>
            <tbody>
              {comp.features.map((feature) => (
                <tr key={feature.feature} className="border-b border-white/10 last:border-0">
                  <td className="p-4 text-white/80">{feature.feature}</td>
                  <td className="p-4 text-white/60">{feature.barkcli}</td>
                  <td className="p-4 text-white/60">{feature.competitor}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </ScrollRegion>
      </div>

      {/* Advantages */}
      <div className="mb-12 grid gap-6 sm:grid-cols-2">
        <div className="rounded-xl border border-white/10 bg-white/5 p-6">
          <h3 className="mb-4 text-lg font-semibold text-green-400">
            Why Choose barkcli
          </h3>
          <ul className="space-y-2">
            {comp.barkcliAdvantages.map((adv) => (
              <li key={adv} className="flex items-start gap-2 text-white/60">
                <span className="text-green-400">✓</span>
                {adv}
              </li>
            ))}
          </ul>
        </div>
        <div className="rounded-xl border border-white/10 bg-white/5 p-6">
          <h3 className="mb-4 text-lg font-semibold text-blue-400">
            Why Choose {comp.name}
          </h3>
          <ul className="space-y-2">
            {comp.competitorAdvantages.map((adv) => (
              <li key={adv} className="flex items-start gap-2 text-white/60">
                <span className="text-blue-400">✓</span>
                {adv}
              </li>
            ))}
          </ul>
        </div>
      </div>

      {/* Verdict */}
      <div className="mb-12 rounded-xl border border-white/10 bg-white/5 p-6">
        <h2 className="mb-4 text-xl font-semibold">Verdict</h2>
        <p className="mb-4 text-white/60">{comp.verdict}</p>
        <div className="grid gap-4 sm:grid-cols-2">
          <div>
            <h3 className="mb-1 text-sm font-semibold text-green-400">
              Best for barkcli
            </h3>
            <p className="text-sm text-white/50">{comp.bestForBarkcli}</p>
          </div>
          <div>
            <h3 className="mb-1 text-sm font-semibold text-blue-400">
              Best for {comp.name}
            </h3>
            <p className="text-sm text-white/50">{comp.bestForCompetitor}</p>
          </div>
        </div>
      </div>

      {/* Extractable Q&A for AI search engines */}
      {(() => {
        const faqs = [
          { question: `Is barkcli better than ${comp.name}?`, answer: comp.verdict },
          {
            question: `Where does ${comp.name} keep the project board?`,
            answer:
              comp.features.find((feature) => /storage|data/i.test(feature.feature))?.competitor ||
              "In the repository, beside the code.",
          },
          {
            question: "Which tool gives stronger proof that an agent's work passed the gate?",
            answer: comp.barkcliAdvantages[0],
          },
        ];
        return (
          <>
            <section className="mb-12" aria-labelledby="compare-faq">
              <h2 id="compare-faq" className="mb-4 text-2xl font-bold">
                Frequently asked questions
              </h2>
              <dl className="space-y-5">
                {faqs.map((faq) => (
                  <div key={faq.question}>
                    <dt className="font-semibold text-white/80">{faq.question}</dt>
                    <dd className="mt-1 text-sm leading-relaxed text-white/60">{faq.answer}</dd>
                  </div>
                ))}
              </dl>
            </section>
            <script
              type="application/ld+json"
              dangerouslySetInnerHTML={faqJsonLd(faqs)}
            />
            <script
              type="application/ld+json"
              dangerouslySetInnerHTML={breadcrumbJsonLd([
                { name: "Compare", url: "/compare" },
                { name: comp.name, url: `/compare/${comp.slug}` },
              ])}
            />
          </>
        );
      })()}

      {comp.sources && comp.sources.length > 0 && (
        <section className="mb-12" aria-labelledby="compare-sources">
          <h2 id="compare-sources" className="mb-4 text-xl font-semibold">
            Sources
          </h2>
          <ul className="list-inside list-disc space-y-2 text-sm text-white/60">
            {comp.sources.map((source) => (
              <li key={source.url}>
                <a className="underline decoration-white/30 hover:text-white" href={source.url}>
                  {source.label}
                </a>
              </li>
            ))}
          </ul>
        </section>
      )}

      <div className="flex gap-4">
        <Link
          href="/compare"
          className="rounded-lg border border-white/10 bg-white/5 px-4 py-2 text-sm text-white transition-colors hover:bg-white/10"
        >
          ← All Comparisons
        </Link>
        <Link
          href="/docs/getting-started"
          className="rounded-lg bg-white px-4 py-2 text-sm font-semibold text-black transition-colors hover:bg-white/90"
        >
          Try barkcli Free →
        </Link>
      </div>
    </>
  );
}
