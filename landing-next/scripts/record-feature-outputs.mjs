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
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, chmodSync, realpathSync } from "node:fs";
import { tmpdir, homedir, userInfo } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..", "..");
const bark = process.env.BARK || join(repoRoot, "target", "debug", "barkcli");
const outPath = join(here, "..", "src", "lib", "recorded-outputs.json");
const featuresSource = readFileSync(join(here, "..", "src", "lib", "features.ts"), "utf8");
const today = new Date().toISOString().slice(0, 10);

/** Index just past the bracket that closes the one at `open`, skipping strings. */
function closeBracket(src, open) {
  const pairs = { "[": "]", "{": "}" };
  const stack = [];
  for (let i = open; i < src.length; i++) {
    const c = src[i];
    if (c === '"' || c === "'" || c === "`") {
      for (i++; i < src.length && src[i] !== c; i++) if (src[i] === "\\") i++;
      continue;
    }
    if (pairs[c]) stack.push(pairs[c]);
    else if (c === stack[stack.length - 1]) {
      stack.pop();
      if (!stack.length) return i + 1;
    }
  }
  return src.length;
}

/** Top-level `{…}` objects inside an array literal's text. */
function topObjects(arrayText) {
  const objs = [];
  for (let i = 1; i < arrayText.length; i++) {
    const c = arrayText[i];
    if (c === '"' || c === "'" || c === "`") {
      for (i++; i < arrayText.length && arrayText[i] !== c; i++) if (arrayText[i] === "\\") i++;
    } else if (c === "{") {
      const end = closeBracket(arrayText, i);
      objs.push(arrayText.slice(i, end));
      i = end - 1;
    }
  }
  return objs;
}

/** Decode the inside of a JS string literal (escapes like \\n, \\", \\\\). */
const unquote = (s) => {
  try {
    return JSON.parse('"' + s.replace(/\\'/g, "'").replace(/(^|[^\\])"/g, '$1\\"') + '"');
  } catch {
    return s.replace(/\\(["'\\])/g, "$1");
  }
};
// A JS string literal in either quote style: group 1 (double) or 2 (single).
const STR = /"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'/;
const strValue = (m) => unquote(m[1] ?? m[2]);

/** Parse `{ slug: [ {cmd, setup?, live?} ] }` out of features.ts. */
export function examplesBySlug(source) {
  const out = {};
  for (const part of source.split(/(?=slug:\s*")/)) {
    const slug = part.match(/^slug:\s*"([^"]+)"/)?.[1];
    if (!slug) continue;
    const list = [];
    const at = part.search(/cliExamples:\s*\[/);
    if (at >= 0) {
      const open = part.indexOf("[", at);
      for (const obj of topObjects(part.slice(open, closeBracket(part, open)))) {
        const cm = obj.match(new RegExp("cmd:\\s*(?:" + STR.source + ")"));
        if (!cm) continue;
        const cmd = strValue(cm);
        const setupAt = obj.search(/setup:\s*\[/);
        let setup = [];
        if (setupAt >= 0) {
          const so = obj.indexOf("[", setupAt);
          setup = [...obj.slice(so, closeBracket(obj, so)).matchAll(new RegExp(STR.source, "g"))].map(strValue);
        }
        const ex = { cmd, setup, live: /live:\s*true/.test(obj) };
        if (/unrecorded:\s*["']/.test(obj)) ex.unrecorded = true;
        list.push(ex);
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
    // Never publish the recording machine's home directory or user name
    // (tables can wrap a path across cells, so scrub the pieces too).
    .split(homedir()).join("~")
    .replace(/\/Users\/|\/home\//g, "/")
    .split(userInfo().username).join("you")
    .replace(/\/(private\/)?(var|tmp)\/[^\s'"]*bark-rec-[^\s/'"]+/g, "<repo>")
    .trimEnd();
}

function freshRepo() {
  // A stable folder name ("demo") so outputs never show a random temp name.
  const work = join(mkdtempSync(join(tmpdir(), "bark-rec-")), "demo");
  mkdirSync(work);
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
      if (!ex.cmd.startsWith("barkcli ") || ex.unrecorded) continue;
      const output = await runOne(ex);
      recorded[ex.cmd] = { output, recordedAt: today };
      console.log(`recorded ${slug}: ${ex.cmd} (${output.split("\n").length} lines)`);
    }
  }
  const sorted = Object.fromEntries(Object.entries(recorded).sort(([a], [b]) => a.localeCompare(b)));
  writeFileSync(outPath, JSON.stringify(sorted, null, 2) + "\n");
}
