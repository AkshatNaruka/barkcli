#!/usr/bin/env bash
# Usage: bench/scripts/run_arm.sh <claude-code|dsh> <dataset-id> <model>
# Align flags with `harbor run --help` (see bench/README.md "Verify APIs") before first use.
set -euo pipefail
arm="$1"; dataset="$2"; model="$3"
case "$dataset" in *4.1*) echo "refusing: 4.1 datasets are reserved for the single M5 frozen run" >&2; exit 2 ;; esac
out="bench/results/$(date -u +%Y%m%dT%H%M%SZ)-${arm}"
mkdir -p "$out"
case "$arm" in
  claude-code)
    ANTHROPIC_BASE_URL="https://api.deepseek.com/anthropic" ANTHROPIC_AUTH_TOKEN="${DEEPSEEK_API_KEY:?}" \
    harbor run -d "$dataset" -a claude-code -m "$model" -k 3 -e modal --effort max -o "$out" ;;
  dsh)
    harbor run -d "$dataset" -a barkcli_bench.dsh_agent:DshAgent -m "$model" -k 3 -e modal \
      --ae DEEPSEEK_API_KEY="${DEEPSEEK_API_KEY:?}" -o "$out" ;;
  *) echo "unknown arm: $arm" >&2; exit 2 ;;
esac
echo "results in $out"
