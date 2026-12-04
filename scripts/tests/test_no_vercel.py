#!/usr/bin/env python3
"""The site is GitHub Pages and downloads are GitHub Releases: nothing that
ships may point at Vercel (barkcli.vercel.app or a Vercel deploy step)."""
import pathlib, subprocess, sys

root = pathlib.Path(__file__).resolve().parents[2]
paths = [
    "barkcli-cli/src", "barkcli-core/src/commands", "barkcli-server/src", "web/src",
    "landing-next/src", "landing-next/public", "landing-next/next.config.ts", "landing-next/README.md",
    ".github/workflows", "README.md", "SECURITY.md",
    "barkcli-cli/Cargo.toml", "barkcli-core/Cargo.toml", "barkcli-server/Cargo.toml", "barkcli-tui/Cargo.toml",
]
out = subprocess.run(
    ["git", "grep", "-n", "-i", "-E", r"vercel\.app|vercel deploy|vercel --prod|deployed to vercel|VERCEL_TOKEN|vercel mirror|vercel deployment", "--", *paths],
    cwd=root, capture_output=True, text=True,
).stdout.strip()
if out:
    print("Vercel references in shipped files (use GitHub Pages / GitHub Releases):\n" + out)
    sys.exit(1)
print("no vercel ok")
