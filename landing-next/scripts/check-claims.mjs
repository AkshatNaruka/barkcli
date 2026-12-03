#!/usr/bin/env node
// Fails the site build when a feature claim is not backed by real code and tests.
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const STATUSES = new Set(["shipped", "partial", "planned"]);
const MILESTONES = new Set(["M0", "M1", "M2", "M3", "M4", "M5"]);

// Phrases the claims audit (docs/claims-audit.md) disproved. They must not
// reappear anywhere in site sources or the README.
export const BANNED_PHRASES = [
  "git-backed contribution",
  "backed by git.",
  "automatically discovers subsystems",
  "publishes github releases",
  "--role builder",
  "builder, tester",
  "tamper-proof",
  "self-improving",
  "cryptographic sha-256",
  "cryptographic execution proof",
  "ephemeral, session, working",
  "pty sessions",
  "dispatch tester",
  "structural architecture graph discovering",
  "hovering over any step reveals",
  "creates tagged github releases",
];

export function checkBannedPhrases(files) {
  const errors = [];
  for (const { file, text } of files) {
    const lower = text.toLowerCase();
    for (const phrase of BANNED_PHRASES) {
      if (lower.includes(phrase)) errors.push(`${file}: contains disproven claim "${phrase}" (see docs/claims-audit.md)`);
    }
  }
  return errors;
}

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (/\.(tsx?|mdx?)$/.test(name)) out.push(p);
  }
  return out;
}

export function checkClaims({ repoRoot, featuresSource, claims }) {
  const errors = [];
  const slugs = [...featuresSource.matchAll(/slug:\s*"([^"]+)"/g)].map((m) => m[1]);
  for (const slug of slugs) {
    if (!claims[slug]) errors.push(`${slug}: no claim entry in claims.json`);
  }
  for (const [slug, claim] of Object.entries(claims)) {
    if (!slugs.includes(slug)) errors.push(`${slug}: claim exists but slug is not in features.ts`);
    if (!STATUSES.has(claim.status)) {
      errors.push(`${slug}: invalid status '${claim.status}'`);
      continue;
    }
    const code = claim.code ?? [];
    const tests = claim.tests ?? [];
    if (claim.status !== "planned" && code.length === 0) errors.push(`${slug}: ${claim.status} needs at least one code path`);
    if (claim.status === "shipped" && tests.length === 0) errors.push(`${slug}: shipped needs at least one test`);
    if (claim.status === "partial" && !claim.gap) errors.push(`${slug}: partial needs a 'gap' describing what is missing`);
    if (claim.status === "planned" && !MILESTONES.has(claim.milestone)) errors.push(`${slug}: planned needs milestone M0-M5`);
    for (const p of code) {
      if (!existsSync(join(repoRoot, p))) errors.push(`${slug}: code path does not exist: ${p}`);
    }
    for (const t of tests) {
      const file = join(repoRoot, t.file);
      if (!existsSync(file)) {
        errors.push(`${slug}: test file does not exist: ${t.file}`);
      } else if (!readFileSync(file, "utf8").includes(t.name)) {
        errors.push(`${slug}: test '${t.name}' not found in ${t.file}`);
      }
    }
  }
  return errors;
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const here = dirname(fileURLToPath(import.meta.url));
  const repoRoot = resolve(here, "..", "..");
  const featuresSource = readFileSync(join(here, "..", "src", "lib", "features.ts"), "utf8");
  const claims = JSON.parse(readFileSync(join(here, "..", "src", "lib", "claims.json"), "utf8"));
  const sources = [...walk(join(here, "..", "src")), join(repoRoot, "README.md")]
    .filter((p) => !p.endsWith("claims.json"))
    .map((p) => ({ file: p.slice(repoRoot.length + 1), text: readFileSync(p, "utf8") }));
  const errors = [...checkClaims({ repoRoot, featuresSource, claims }), ...checkBannedPhrases(sources)];
  if (errors.length) {
    console.error(`claims check failed (${errors.length}):\n- ${errors.join("\n- ")}`);
    process.exit(1);
  }
  console.log(`claims check passed (${Object.keys(claims).length} features)`);
}
