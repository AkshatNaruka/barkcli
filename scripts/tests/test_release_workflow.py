#!/usr/bin/env python3
"""Pins the release workflow to the assets the website installers download."""
import pathlib, re, sys

root = pathlib.Path(__file__).resolve().parents[2]
wf = (root / ".github/workflows/release.yml").read_text()
errors = []

def need(cond, msg):
    if not cond:
        errors.append(msg)

def needs_of(job):
    m = re.search(rf"\n  {job}:\n(?:    .*\n|\n)*?    needs: \[?([^\]\n]*)\]?\n", wf)
    return {s.strip() for s in m.group(1).split(",")} if m else None

need(re.search(r"\nconcurrency:\n  group: release-\$\{\{[^\n]*\}\}\n  cancel-in-progress: false\n", wf) is not None,
     "release.yml needs a per-version concurrency group that never cancels a running release")
need("vercel" not in wf.lower(), "release.yml must not publish to Vercel (downloads are GitHub Releases only)")
need("x86_64-pc-windows-msvc" not in wf, "Windows CLI build must be removed (out of scope v1)")
need("build-windows-app:" not in wf, "Windows app job must be removed")
for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "x86_64-apple-darwin", "aarch64-apple-darwin"]:
    need(f"target: {target}" in wf, f"CLI build for {target} missing")
need("package-dmg.sh" in wf, "macOS app job must run desktop/scripts/package-dmg.sh")
for asset in ["Bark.dmg", "Bark-macOS.tar.gz", "install.sh", "install-app.sh", "SHA256SUMS"]:
    need(f"artifacts/{asset}" in wf, f"release must attach {asset}")
need((needs_of("checksums") or set()) >= {"build", "build-macos-app"}, "checksums must need build and build-macos-app")
need(needs_of("release") == {"build", "checksums", "build-macos-app"}, "release must need exactly build, checksums, build-macos-app")
need(re.search(r"\n  build-linux-app:\n(?:    .*\n)*?    continue-on-error: true", wf) is not None, "Linux desktop app must be non-blocking")
need(needs_of("install-smoke") == {"release"}, "install-smoke must run after release")
need("BARKCLI_VERSION" in wf and "barkcli\" --version" in wf, "install-smoke must install the pinned tag and check the version")

auto = (root / ".github/workflows/auto-release-on-merge.yml").read_text()
need("actions: write" in auto, "auto-release job needs actions: write to dispatch release.yml")
script = (root / "scripts/auto_release_on_master.sh").read_text()
need("gh workflow run release.yml" in script, "auto-release must dispatch release.yml (tag pushes by GITHUB_TOKEN start nothing)")

if errors:
    print("\n".join(errors)); sys.exit(1)
print("release workflow ok")
