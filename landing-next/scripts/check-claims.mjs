#!/usr/bin/env node
// Fails the site build when a feature claim is not backed by real code and tests.
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const STATUSES = new Set(["shipped", "partial", "planned"]);
const MILESTONES = new Set(["M0", "M1", "M2", "M3", "M4", "M5"]);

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
  const errors = checkClaims({ repoRoot, featuresSource, claims });
  if (errors.length) {
    console.error(`claims check failed (${errors.length}):\n- ${errors.join("\n- ")}`);
    process.exit(1);
  }
  console.log(`claims check passed (${Object.keys(claims).length} features)`);
}
