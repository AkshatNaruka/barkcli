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
  // Site-wide sweep (launch Task 18): unsupported platforms, broken install
  // paths, unmeasured figures and commands that do not exist.
  "platform-windows",
  "macos, linux, windows",
  "linux, and windows",
  "install.ps1",
  "brew tap akshatnaruka/barkcli",
  "o(1)",
  "git add .board",
  "signed native bark.app",
  "zero configuration",
  "in 10 seconds",
  "about 10 seconds",
  "\"10 seconds\"",
  "instant (local)",
  "100k+ token",
  "100% offline",
  "100% private",
  "works fully offline",
  "barkcli agent register",
  "barkcli brain check",
  "bidirectional sync",
  "auto-close issues",
  // The site is GitHub Pages; downloads are GitHub Releases.
  "barkcli.vercel.app",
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

/** Split features.ts into per-slug blocks (text from one `slug:` to the next). */
function featureBlocks(featuresSource) {
  const parts = featuresSource.split(/(?=slug:\s*")/);
  const blocks = {};
  for (const part of parts) {
    const m = part.match(/^slug:\s*"([^"]+)"/);
    if (m) blocks[m[1]] = part;
  }
  return blocks;
}

/**
 * Feature pages show only recorded CLI output (scripts/record-feature-outputs.mjs):
 * no hand-written `output:` in features.ts, and every `barkcli …` example on a
 * shipped page has a recorded entry.
 */
export function checkRecordedOutputs(featuresSource, claims, recorded) {
  const errors = [];
  for (const [slug, block] of Object.entries(featureBlocks(featuresSource))) {
    if (/cliExamples[\s\S]*?\boutput\s*:/.test(block)) {
      errors.push(`${slug}: hand-written output in cliExamples — record it instead (scripts/record-feature-outputs.mjs ${slug})`);
    }
    if (claims[slug]?.status !== "shipped") continue;
    const cmdRe = /cmd:\s*(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)')/g;
    const matches = [...block.matchAll(cmdRe)];
    for (const [i, m] of matches.entries()) {
      const cmd = (m[1] ?? m[2]).replace(/\\(["'])/g, "$1");
      // This example's own text: up to the next example's `cmd:`.
      const own = block.slice(m.index, i + 1 < matches.length ? matches[i + 1].index : undefined);
      const skipped = /unrecorded:\s*(?:"[^"\s][^"]*"|'[^'\s][^']*')/.test(own);
      if (cmd.startsWith("barkcli ") && !recorded[cmd] && !skipped) {
        errors.push(`${slug}: no recorded output for \`${cmd}\` (run scripts/record-feature-outputs.mjs ${slug})`);
      }
    }
  }
  return errors;
}

/** Launch gate: every feature on the site is shipped. */
/** The README names every feature title shown on the site (case-insensitive). */
export function checkReadmeFeatures(readme, featuresSource) {
  const lower = readme.toLowerCase();
  return [...featuresSource.matchAll(/slug:\s*"[^"]+",\s*title:\s*"([^"]+)"/g)]
    .map((m) => m[1])
    .filter((title) => !lower.includes(title.toLowerCase()))
    .map((title) => `README does not mention "${title}" — add it to the feature list (README.md ↔ features.ts)`);
}

export function checkLaunch(claims) {
  return Object.entries(claims)
    .filter(([, c]) => c.status !== "shipped")
    .map(([slug, c]) => `${slug}: not shipped (${c.status}) — launch requires every feature shipped`);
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
  const recordedPath = join(here, "..", "src", "lib", "recorded-outputs.json");
  const recorded = existsSync(recordedPath) ? JSON.parse(readFileSync(recordedPath, "utf8")) : {};
  const errors = [
    ...checkClaims({ repoRoot, featuresSource, claims }),
    ...checkBannedPhrases(sources),
    ...checkRecordedOutputs(featuresSource, claims, recorded),
    ...checkReadmeFeatures(readFileSync(join(repoRoot, "README.md"), "utf8"), featuresSource),
    ...(process.argv.includes("--launch") ? checkLaunch(claims) : []),
  ];
  if (errors.length) {
    console.error(`claims check failed (${errors.length}):\n- ${errors.join("\n- ")}`);
    process.exit(1);
  }
  console.log(`claims check passed (${Object.keys(claims).length} features)`);
}
