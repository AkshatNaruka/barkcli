"""Harbor installed-agent adapter for DeepSeek Harness (dsh).

UNVERIFIED API: BaseInstalledAgent method/parameter names come from Harbor docs
(docs.harborframework.com/agents/custom-agents.md) as summarized in research.
Confirm with `inspect.getsource(BaseInstalledAgent)` before the first run.
"""
from pathlib import Path

from harbor.agents.installed.base import BaseInstalledAgent, with_prompt_template  # confirm

DRIVER = (Path(__file__).parent / "dsh_driver.py").read_text(encoding="utf-8")


class DshAgent(BaseInstalledAgent):
    @staticmethod
    def name() -> str:
        return "dsh"

    async def install(self, environment) -> None:
        await self.exec_as_root(environment, "pip install --quiet deepseek-harness-sdk")
        await self.exec_as_root(environment, f"cat > /opt/dsh_driver.py <<'PY'\n{DRIVER}\nPY")

    @with_prompt_template
    async def run(self, instruction: str, environment, context) -> None:
        await self.exec_as_agent(
            environment,
            "python /opt/dsh_driver.py",
            stdin=instruction,
            env={"DSH_MODEL": self.model_name, "DEEPSEEK_API_KEY": self.env["DEEPSEEK_API_KEY"]},
        )
