#!/usr/bin/env bash
# Retired GitHub runner images make jobs cancel instantly with zero steps
# (macos-13 retired; macos-14 cancelled every master run in 2026-12).
set -euo pipefail
cd "$(dirname "$0")/../.."
fail=0
for label in macos-13 macos-14 windows-2019 ubuntu-20.04; do
  if grep -nE "(runs-on|os): *${label}([^0-9-]|$)" .github/workflows/*.yml; then
    echo "retired runner label in workflows: ${label}"; fail=1
  fi
done
exit $fail
