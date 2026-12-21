import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createRequire } from "node:module";
import Module from "node:module";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const extensionDir = path.resolve(__dirname, "..");
const require = createRequire(import.meta.url);
const esbuild = require("esbuild");

function loadBoardEditorModule() {
  const buildDir = fs.mkdtempSync(path.join(os.tmpdir(), "barkcli-board-editor-test-"));
  const outfile = path.join(buildDir, "boardEditor.cjs");

  esbuild.buildSync({
    entryPoints: [path.join(extensionDir, "src", "boardEditor.ts")],
    bundle: true,
    external: ["vscode"],
    format: "cjs",
    platform: "node",
    outfile,
  });

  const vscodeMock = {
    Uri: {
      joinPath: (...parts) => ({ toString: () => parts.map(String).join("/") }),
      file: (fsPath) => ({ fsPath, toString: () => `file://${fsPath}` }),
    },
    workspace: {
      onDidChangeTextDocument: () => ({ dispose() {} }),
      applyEdit: () => Promise.resolve(true),
      openTextDocument: () => Promise.resolve({ lineCount: 1 }),
    },
    window: {
      showTextDocument: () => Promise.resolve({ revealRange() {} }),
    },
    WorkspaceEdit: class {
      replace() {}
    },
    Range: class {},
    ViewColumn: { Beside: 2 },
  };

  const originalLoad = Module._load;
  Module._load = function patchedLoad(request, parent, isMain) {
    if (request === "vscode") {
      return vscodeMock;
    }
    return originalLoad.call(this, request, parent, isMain);
  };

  try {
    const mod = require(outfile);
    return {
      ...mod,
      cleanup: () => fs.rmSync(buildDir, { recursive: true, force: true }),
    };
  } finally {
    Module._load = originalLoad;
  }
}

function createFakeBoardHarness(boardFilePath) {
  let messageHandler = null;
  const postedMessages = [];

  const context = {
    extensionUri: { toString: () => "file:///mock-ext" },
  };

  const document = {
    uri: {
      fsPath: boardFilePath,
      toString: () => `file://${boardFilePath}`,
    },
    getText: () => "",
    positionAt: () => ({ line: 0, character: 0 }),
  };

  const webviewPanel = {
    webview: {
      options: {},
      html: "",
      cspSource: "vscode-webview:",
      asWebviewUri: (uri) => uri.toString(),
      postMessage: (msg) => postedMessages.push(msg),
      onDidReceiveMessage: (handler) => {
        messageHandler = handler;
        return { dispose() {} };
      },
    },
    onDidDispose: () => ({ dispose() {} }),
  };

  return {
    context,
    document,
    webviewPanel,
    postedMessages,
    getMessageHandler: () => messageHandler,
  };
}

test("isValidBoardName enforces barkcli-server sanitize_name allowlist", () => {
  const mod = loadBoardEditorModule();
  try {
    const { isValidBoardName } = mod;

    // Valid board names
    for (const valid of ["dev", "phase4", "my_board-1.0", "A.b_c-9", "a".repeat(64)]) {
      assert.equal(isValidBoardName(valid), true, `expected "${valid}" to be valid`);
    }

    // Invalid board names
    const invalidCases = [
      "",
      " ",
      "a".repeat(65),
      ".hidden",
      "trailing.",
      "foo..bar",
      "../escape",
      "dir/board",
      "dir\\board",
      "my board",
      "demo;touch canary_marker;",
      "demo$(touch canary_marker)",
      "demo`touch canary_marker`",
      "demo|cat /etc/passwd",
      "demo&id",
      "demo\nid",
    ];
    for (const invalid of invalidCases) {
      assert.equal(isValidBoardName(invalid), false, `expected "${invalid}" to be invalid`);
    }
  } finally {
    mod.cleanup();
  }
});

test("syncContext rejects metacharacter .board filenames without spawning a shell or executing commands", async () => {
  const mod = loadBoardEditorModule();
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "barkcli-sync-injection-"));
  const fakeBinDir = fs.mkdtempSync(path.join(os.tmpdir(), "barkcli-fake-bin-"));
  const logFile = path.join(tmpDir, "barkcli-invocations.log");
  const canaryFile = path.join(tmpDir, "canary_marker");
  const prevPath = process.env.PATH;

  try {
    // Install a fake `barkcli` binary on PATH to detect any invocation at all.
    const fakeBarkcli = path.join(fakeBinDir, "barkcli");
    fs.writeFileSync(
      fakeBarkcli,
      `#!/usr/bin/env node\nconst fs = require("fs");\nfs.appendFileSync(${JSON.stringify(logFile)}, JSON.stringify(process.argv.slice(2)) + "\\n");\n`,
      { mode: 0o755 }
    );
    process.env.PATH = `${fakeBinDir}${path.delimiter}${prevPath ?? ""}`;

    const maliciousBoardPath = path.join(tmpDir, "demo;touch canary_marker;.board");
    fs.writeFileSync(maliciousBoardPath, "name: demo\n");

    const { BoardEditorProvider } = mod;
    const { context, document, webviewPanel, getMessageHandler } =
      createFakeBoardHarness(maliciousBoardPath);

    const provider = new BoardEditorProvider(context);
    await provider.resolveCustomTextEditor(document, webviewPanel, {});
    const messageHandler = getMessageHandler();
    assert.equal(typeof messageHandler, "function");

    messageHandler({ type: "syncContext" });

    assert.equal(
      fs.existsSync(canaryFile),
      false,
      "canary_marker must NOT be created when board filename contains shell metacharacters"
    );
    assert.equal(
      fs.existsSync(logFile),
      false,
      "barkcli must NOT be invoked for invalid board names"
    );
  } finally {
    process.env.PATH = prevPath;
    mod.cleanup();
    fs.rmSync(tmpDir, { recursive: true, force: true });
    fs.rmSync(fakeBinDir, { recursive: true, force: true });
  }
});

test("syncContext invokes barkcli directly via execFileSync with exact argv for valid board names", async () => {
  const mod = loadBoardEditorModule();
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "barkcli-sync-valid-"));
  const fakeBinDir = fs.mkdtempSync(path.join(os.tmpdir(), "barkcli-fake-bin-"));
  const logFile = path.join(tmpDir, "barkcli-invocations.log");
  const prevPath = process.env.PATH;

  try {
    const fakeBarkcli = path.join(fakeBinDir, "barkcli");
    fs.writeFileSync(
      fakeBarkcli,
      `#!/usr/bin/env node\nconst fs = require("fs");\nfs.appendFileSync(${JSON.stringify(logFile)}, JSON.stringify({ cwd: process.cwd(), argv: process.argv.slice(2) }) + "\\n");\n`,
      { mode: 0o755 }
    );
    process.env.PATH = `${fakeBinDir}${path.delimiter}${prevPath ?? ""}`;

    const validBoardPath = path.join(tmpDir, "my_board-1.0.board");
    fs.writeFileSync(validBoardPath, "name: my_board-1.0\n");

    const { BoardEditorProvider } = mod;
    const { context, document, webviewPanel, getMessageHandler } =
      createFakeBoardHarness(validBoardPath);

    const provider = new BoardEditorProvider(context);
    await provider.resolveCustomTextEditor(document, webviewPanel, {});
    const messageHandler = getMessageHandler();
    assert.equal(typeof messageHandler, "function");

    messageHandler({ type: "syncContext" });

    assert.equal(fs.existsSync(logFile), true, "barkcli should be invoked for valid board names");
    const records = fs
      .readFileSync(logFile, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line));
    assert.equal(records.length, 1);
    assert.deepEqual(records[0].argv, ["context", "sync", "--board", "my_board-1.0", "--quiet"]);
    assert.equal(fs.realpathSync(records[0].cwd), fs.realpathSync(tmpDir));
  } finally {
    process.env.PATH = prevPath;
    mod.cleanup();
    fs.rmSync(tmpDir, { recursive: true, force: true });
    fs.rmSync(fakeBinDir, { recursive: true, force: true });
  }
});

test("syncContext swallows ENOENT gracefully when barkcli is not on PATH", async () => {
  const mod = loadBoardEditorModule();
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "barkcli-sync-enoent-"));
  const emptyBinDir = fs.mkdtempSync(path.join(os.tmpdir(), "barkcli-empty-bin-"));
  const prevPath = process.env.PATH;

  try {
    process.env.PATH = emptyBinDir;
    const validBoardPath = path.join(tmpDir, "dev.board");
    fs.writeFileSync(validBoardPath, "name: dev\n");

    const { BoardEditorProvider } = mod;
    const { context, document, webviewPanel, getMessageHandler } =
      createFakeBoardHarness(validBoardPath);

    const provider = new BoardEditorProvider(context);
    await provider.resolveCustomTextEditor(document, webviewPanel, {});
    const messageHandler = getMessageHandler();

    assert.doesNotThrow(() => {
      messageHandler({ type: "syncContext" });
    });
  } finally {
    process.env.PATH = prevPath;
    mod.cleanup();
    fs.rmSync(tmpDir, { recursive: true, force: true });
    fs.rmSync(emptyBinDir, { recursive: true, force: true });
  }
});
