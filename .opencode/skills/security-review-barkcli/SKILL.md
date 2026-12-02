---
name: security-review-barkcli
description: Security checklist for barkcli changes: local server auth and tokens, origin/host checks, secrets storage, license/telemetry claims, installer and release signing, skill and MCP supply chain, and sandboxing. Use this skill whenever a task touches barkcli-server auth, settings or API keys, install scripts, release workflows, skills.lock or skills install, MCP config, the license module, or whenever someone asks "is this safe".
---

# Security review for barkcli

barkcli's local API can start agents and run commands, so unauthenticated access is effectively local code execution. Review every change against this list.

## Server
- Token **always required**, even on loopback. Random 256-bit, stored 0600 in the user config dir; browsers receive an HttpOnly, SameSite=Strict cookie via a one-time exchange. Never print tokens or put them in URLs or logs.
- Keep Origin and Host validation (DNS rebinding). Test with hostile Host and Origin headers.
- Non-loopback bind requires an explicit flag and a visible warning.
- Every route has a scope (read / write / exec); a test iterates the route table and asserts enforcement.

## Secrets
- Create files with mode 0600 at creation (`OpenOptions::mode`), do not chmod afterwards.
- Prefer the OS keychain; inject into an agent only the keys that provider needs.
- Run `util::redact` on transcripts, raw logs and receipts.

## Execution
- Gate and agent code run sandboxed with a scrubbed environment (see exec-and-process-safety). Flag runs with `sandbox: none`.
- Protected paths (gate config, CI, tests) need human review.

## Distribution
- No `curl | sh` without checksum verification that **fails closed**.
- Release builds: Developer ID signing and notarization, no `|| true` on signing steps, signed checksums (cosign), provenance attestation.
- Claims match reality: do not say "codesigned" for ad-hoc signing.

## Supply chain
- `skills.lock` pins commit SHAs (never `latest`); installing or updating a skill shows the diff and asks for confirmation.
- Third-party MCP servers are off by default and listed in settings with their commands.
- CI: `cargo deny`, `cargo audit`, dependency review.

## Product integrity
- The project is MIT and "no accounts". There must be no license-key gate, hidden telemetry, or plaintext unlock keys in CI. If you find one, remove it and tell the maintainer.

## Output format
List findings as `severity / file:line / issue / fix`, highest first, and include the test that proves the fix.
