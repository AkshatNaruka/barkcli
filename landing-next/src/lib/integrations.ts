import { MCP_TOOL_COUNT } from "@/lib/mcp";

export interface Integration {
  slug: string;
  name: string;
  description: string;
  icon: string;
  logo?: string;
  brandColor?: string;
  setupSteps: string[];
  features: string[];
  configExample: string;
}

export const integrations: Integration[] = [
  {
    slug: "github",
    name: "GitHub",
    description: "Push cards to GitHub Issues and import open issues as cards. Boards live in your GitHub repo as YAML files.",
    icon: "$",
    setupSteps: [
      "Initialize barkcli in your repo",
      "Tasks are already in your GitHub repo as YAML files",
      "Set GITHUB_TOKEN (or GH_TOKEN)",
      "barkcli sync --push creates issues for cards not yet synced; barkcli sync --pull imports open issues",
    ],
    features: [
      "Push cards as GitHub Issues (one-way per command, labelled synced)",
      "Import open GitHub Issues as cards",
      "Boards versioned in the same repo as the code",
      "Run barkcli in GitHub Actions after installing it",
    ],
    configExample: '# .github/workflows/barkcli.yml\nname: Barkcli Sync\non:\n  push:\n    paths:\n      - "*.board"\njobs:\n  sync:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - run: curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh\n      - run: ~/.local/bin/barkcli sync --push\n        env:\n          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}',
  },
  {
    slug: "gitlab",
    name: "GitLab",
    description: "Use barkcli with GitLab repos. Tasks live in your repo, independent of the git host.",
    icon: "GL",
    setupSteps: [
      "Initialize barkcli in your GitLab repo",
      "Commit the *.board files",
      "Tasks sync via git push/pull",
      "Use CI/CD for automation",
    ],
    features: [
      "Git-host agnostic — works with any git provider",
      "Boards travel with git push/pull",
      "Run barkcli in GitLab CI after installing it",
    ],
    configExample: '# .gitlab-ci.yml\nbarkcli-check:\n  script:\n    - curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh\n    - ~/.local/bin/barkcli validate\n  only:\n    changes:\n      - "*.board"',
  },
  {
    slug: "neovim",
    name: "Neovim",
    description: "Manage tasks from Neovim with barkcli's full CLI. Terminal-native workflow.",
    icon: "CI",
    setupSteps: [
      "Install barkcli binary",
      "Use :terminal in Neovim",
      "Run barkcli commands directly",
      "Optionally use barkcli tui in a split",
    ],
    features: [
      "Full CLI access from Neovim",
      "Terminal UI in a split window",
      "No plugin required",
      "Works with any Neovim setup",
    ],
    configExample: '" Add to your init.lua\nvim.keymap.set("n", "<leader>bl", function()\n  vim.cmd("terminal barkcli list")\nend)\n\nvim.keymap.set("n", "<leader>bt", function()\n  vim.cmd("terminal barkcli tui")\nend)',
  },
  {
    slug: "tmux",
    name: "tmux",
    description: "Run barkcli TUI in a tmux pane. Persistent task board across sessions.",
    icon: ">_",
    setupSteps: [
      "Start a tmux session",
      "Create a new pane for barkcli",
      "Run barkcli tui",
      "Navigate with vim keys",
    ],
    features: [
      "Persistent task board across SSH sessions",
      "Split pane alongside your code",
      "Session persistence",
      "Works over SSH",
    ],
    configExample: '# Add to .tmux.conf\nbind-key B split-window -h "barkcli tui"\nbind-key b split-window -v "barkcli list"',
  },
  {
    slug: "opencode",
    name: "OpenCode",
    description:
      "Integrate barkcli with OpenCode via MCP so an OpenCode session can read tasks, claim work, update progress, and run orchestration cycles from inside your repo.",
    icon: "AI",
    logo: "/logos/opencode.svg",
    brandColor: "#f2a93b",
    setupSteps: [
      "Install barkcli and run `barkcli init` in your repo",
      "Add barkcli as an MCP server in your OpenCode config",
      "OpenCode reads tasks and code context via MCP tools",
      "OpenCode creates, assigns, and completes tasks",
    ],
    features: [
      `${MCP_TOOL_COUNT} MCP tools — task, board, memory, specs, orchestration`,
      "Agent can read full task context from the codebase",
      "Automatic task creation from prompts",
      "Code context and symbol search for the agent",
    ],
    configExample: '{\n  "mcpServers": {\n    "barkcli": {\n      "command": "barkcli",\n      "args": ["mcp"]\n    }\n  }\n}',
  },
  {
    slug: "claude-code",
    name: "Claude Code",
    description:
      "Connect barkcli to Claude Code via MCP so Claude can read your board, link tasks to code, manage memory and specs, and report progress — all with full project context.",
    icon: "AI",
    logo: "/logos/claude-code.svg",
    brandColor: "#D97757",
    setupSteps: [
      "Install barkcli and run `barkcli init` in your repo",
      "Add barkcli as an MCP server to Claude Code settings",
      "Claude reads tasks and specs from .board/",
      "Claude creates, links, and completes tasks via MCP",
    ],
    features: [
      "Full task and spec context for Claude",
      "Automatic task creation from prompts",
      "Code context mapping and symbol search",
      "Session tracking and handoff between agents",
    ],
    configExample: '{\n  "mcpServers": {\n    "barkcli": {\n      "command": "barkcli",\n      "args": ["mcp"]\n    }\n  }\n}',
  },
  {
    slug: "cursor",
    name: "Cursor",
    description:
      "Use barkcli alongside Cursor. Tasks live in your repo and Cursor's AI gets full task context through MCP while you manage boards from the terminal.",
    icon: "E",
    logo: "/logos/cursor.svg",
    brandColor: "#71717A",
    setupSteps: [
      "Install barkcli binary and run `barkcli init`",
      "Configure barkcli as an MCP server in Cursor",
      "Tasks and specs visible to Cursor's AI",
      "Manage tasks from terminal or Cursor chat",
    ],
    features: [
      "Tasks as context for Cursor AI",
      "MCP integration in Cursor settings",
      "Code context and symbol search",
      "Works alongside Cursor's codebase indexing",
    ],
    configExample: '// .cursor/mcp.json\n{\n  "mcpServers": {\n    "barkcli": {\n      "command": "barkcli",\n      "args": ["mcp"]\n    }\n  }\n}',
  },
];

export function getIntegrationBySlug(slug: string): Integration | undefined {
  return integrations.find((i) => i.slug === slug);
}
