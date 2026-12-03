import { SectionHead } from "./primitives";

const RULES = [
  {
    title: "Every entry says where it came from",
    body: "The session, the git commit and the time it was written. Memory is a log of changes, never a rewrite.",
  },
  {
    title: "Stale entries retire themselves",
    body: "Entries point at the files they describe. When a file is gone, the entry leaves the next session's memory and is reported as stale.",
  },
  {
    title: "It stays small",
    body: "Core memory is capped at 6,000 characters. A new entry that does not fit is refused with a hint to update or retire an old one.",
  },
  {
    title: "Untrusted text cannot write to it",
    body: "Install-a-script instructions and similar injections are rejected, and a session that touched the network cannot write memory at all.",
  },
];

// The real event shape (kernel `memory/delta`), with example values.
const EVENT = `{
  "kind": "memory/delta",
  "payload": {
    "op": "add",
    "id": "m_7f3a",
    "kind": "lesson",
    "text": "Gate runs pytest from the repo root.",
    "anchors": ["pyproject.toml", "tests/test_bucket.py"],
    "session": "agent-1733241600",
    "commit": "cf2339d"
  }
}`;

export function Memory() {
  return (
    <section id="memory" className="border-t border-rule" aria-labelledby="memory-title">
      <div className="mx-auto max-w-[1120px] px-6 py-20">
        <div className="grid gap-12 lg:grid-cols-[minmax(0,6fr)_minmax(0,5fr)] lg:gap-16">
          <div>
            <SectionHead label="memory" title="Memory you can audit">
              <p id="memory-title">
                Agents remember what they learned in this project, and you can see exactly what, from where, and
                whether it still holds.
              </p>
            </SectionHead>
            <dl className="mt-10 grid gap-x-8 gap-y-7 sm:grid-cols-2">
              {RULES.map((rule) => (
                <div key={rule.title}>
                  <dt className="text-[14.5px] font-medium text-paper">{rule.title}</dt>
                  <dd className="mt-1.5 text-[13.5px] leading-relaxed text-fog">{rule.body}</dd>
                </div>
              ))}
            </dl>
          </div>

          <figure className="self-start overflow-hidden rounded-xl border border-rule bg-graphite">
            <figcaption className="border-b border-rule px-4 py-2.5 font-mono text-[12px] text-fog">
              one memory write, as stored
            </figcaption>
            <pre className="overflow-x-auto px-4 py-4 font-mono text-[12px] leading-[1.7] text-paper/90">{EVENT}</pre>
            <p className="border-t border-rule px-4 py-3 text-[12.5px] leading-relaxed text-fog">
              Whether memory helps is measured, not assumed: the benchmark reports how often memory turns a passing
              task into a failing one.
            </p>
          </figure>
        </div>
      </div>
    </section>
  );
}
