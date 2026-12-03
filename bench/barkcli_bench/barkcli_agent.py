"""Harbor installed-agent adapter for barkcli's native agent.

UNVERIFIED API: BaseInstalledAgent names follow the Harbor docs as summarized in
research; confirm with `inspect.getsource(BaseInstalledAgent)` (bench/README.md
"Verify APIs") before the first run. The agent runs inside the task container,
which is itself the sandbox, so barkcli's OS sandbox is disabled explicitly.

Binary: build a static Linux binary first, e.g.
  rustup target add x86_64-unknown-linux-musl
  cargo build --release -p barkcli --target x86_64-unknown-linux-musl
and point BARKCLI_LINUX_BINARY at it.
"""
import os
from pathlib import Path

from harbor.agents.installed.base import BaseInstalledAgent, with_prompt_template  # confirm


class BarkcliAgent(BaseInstalledAgent):
    @staticmethod
    def name() -> str:
        return "barkcli"

    async def install(self, environment) -> None:
        binary = Path(os.environ["BARKCLI_LINUX_BINARY"])
        await self.upload(environment, binary, "/usr/local/bin/barkcli")  # confirm upload helper name
        await self.exec_as_root(environment, "chmod +x /usr/local/bin/barkcli")

    @with_prompt_template
    async def run(self, instruction: str, environment, context) -> None:
        await self.exec_as_agent(
            environment,
            "barkcli agent run --headless --no-sandbox --cwd /app --effort max "
            f"--model {self.model_name} --db /tmp/barkcli/events.sqlite \"$BARKCLI_TASK\"",
            env={"DEEPSEEK_API_KEY": self.env["DEEPSEEK_API_KEY"], "BARKCLI_TASK": instruction},
        )
