#!/usr/bin/env node
// Records the real output of every CLI example on the feature pages, so the
// site never shows hand-typed output (the claims check enforces it).
//
// Usage: node scripts/record-feature-outputs.mjs [slug ...]   (default: all)
//   BARK=<path to barkcli>  defaults to ../target/debug/barkcli
//
// Each run happens in a fresh throwaway git repo with `barkcli init`, a demo
// board card and a scripted agent (no paid models). An example may declare
// `setup: [...]` shell commands to prepare state and `live: true` for
// long-running commands (their startup output is captured, then they stop).
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync, chmodSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..", "..");
const bark = process.env.BARK || join(repoRoot, "target", "debug", "barkcli");
const outPath = join(here, "..", "src", "lib", "recorded-outputs.json");
const featuresSource = readFileSync(join(here, "..", "src", "lib", "features.ts"), "utf8");
const today = new Date().toISOString().slice(0, 10);

/** Parse `{ slug: [ {cmd, setup?, live?} ] }` out of features.ts. */
export function examplesBySlug(source) {
  const out = {};
  for (const part of source.split(/(?=slug:\s*")/)) {
    const slug = part.match(/^slug:\s*"([^"]+)"/)?.[1];
    if (!slug) continue;
    const list = [];
    const ex = part.match(/cliExamples:\s*\[([\s\S]*?)\n\s*\],/);
    if (ex) {
      for (const obj of ex[1].split(/\n\s*\{/)) {
        const cmd = obj.match(/cmd:\s*"((?:[^"\\]|\\.)*)"/)?.[1]?.replace(/\\"/g, '"');
        if (!cmd) continue;
        const setup = [...(obj.match(/setup:\s*\[([\s\S]*?)\]/)?.[1] ?? "").matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => m[1].replace(/\\"/g, '"'));
        list.push({ cmd, setup, live: /live:\s*true/.test(obj) });
      }
    }
    out[slug] = list;
  }
  return out;
}

function sanitize(text, work) {
  return text
    .replace(/\x1b\[[0-9;]*m/g, "")
    .split(realpathSync(work)).join("<repo>")
    .split(work).join("<repo>")
    .replace(/\/(private\/)?(var|tmp)\/[^\s'"]*bark-rec-[^\s/'"]+/g, "<repo>")
    .trimEnd();
}

function freshRepo() {
  const work = mkdtempSync(join(tmpdir(), "bark-rec-"));
  const sh = (cmd) => execFileSync("sh", ["-c", cmd], { cwd: work, stdio: "pipe" });
  sh("git init -q -b main && git config user.email demo@example.com && git config user.name demo");
  writeFileSync(join(work, "README.md"), "# demo\n");
  writeFileSync(join(work, "package.json"), '{ "name": "demo", "version": "1.0.0", "scripts": { "test": "node test.js" } }\n');
  writeFileSync(join(work, "test.js"), 'console.log("ok");\n');
  writeFileSync(join(work, ".gitignore"), "node_modules/\n");
  const agent = join(work, ".agent.sh");
  writeFileSync(agent, '#!/bin/sh\necho "// health" >> health.js\necho "added health.js"\n');
  chmodSync(agent, 0o755);
  sh("git add -A && git commit -qm init");
  sh(`BARK_NO_AUTO_UPDATE=1 "${bark}" init >/dev/null 2>&1; git add -A; git commit -qm 'barkcli init' || true`);
  // A little realistic state for the examples to show.
  sh(`BARK_NO_AUTO_UPDATE=1 "${bark}" add "Add rate limiting to the API client" -p high >/dev/null 2>&1 || true`);
  sh(`BARK_NO_AUTO_UPDATE=1 "${bark}" add "Fix the login redirect loop" >/dev/null 2>&1 || true`);
  return { work, agent };
}

function runOne({ cmd, setup, live }) {
  const { work, agent } = freshRepo();
  const env = { ...process.env, NO_COLOR: "1", BARK_NO_AUTO_UPDATE: "1", BARKCLI_AGENT_CMD: agent, PATH: `${dirname(bark)}:${process.env.PATH}` };
  for (const s of setup) execFileSync("sh", ["-c", s], { cwd: work, env, stdio: "pipe" });
  return new Promise((done) => {
    const child = spawn("sh", ["-c", cmd], { cwd: work, env });
    let text = "";
    child.stdout.on("data", (d) => (text += d));
    child.stderr.on("data", (d) => (text += d));
    const timer = setTimeout(() => child.kill("SIGTERM"), live ? 4000 : 60000);
    child.on("close", () => {
      clearTimeout(timer);
      done(sanitize(text, work));
    });
  });
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const wanted = process.argv.slice(2);
  const all = examplesBySlug(featuresSource);
  const recorded = JSON.parse(readFileSync(outPath, "utf8"));
  for (const [slug, examples] of Object.entries(all)) {
    if (wanted.length && !wanted.includes(slug)) continue;
    for (const ex of examples) {
      if (!ex.cmd.startsWith("barkcli ")) continue;
      const output = await runOne(ex);
      recorded[ex.cmd] = { output, recordedAt: today };
      console.log(`recorded ${slug}: ${ex.cmd} (${output.split("\n").length} lines)`);
    }
  }
  const sorted = Object.fromEntries(Object.entries(recorded).sort(([a], [b]) => a.localeCompare(b)));
  writeFileSync(outPath, JSON.stringify(sorted, null, 2) + "\n");
}
