#!/usr/bin/env bash
# Exercise the automation block offline, including failures under optimized Python.
set -euo pipefail
script="$(dirname "${BASH_SOURCE[0]}")/smoke-app.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
sed -n '/^# Automation smoke/,/^# Onboarding smoke/p' "$script" > "$work/check.sh"
[[ $(grep -c '/api/project/onboard?' "$script") == 1 ]]
[[ $(grep -c '/api/contributions?' "$script") == 2 ]]
cat > "$work/stub.sh" <<'STUB'
set -euo pipefail
TMP="$PWD"; BASE=fixture; TOKEN=dummy
get() { curl "$BASE$1?token=$TOKEN"; }
curl() {
  local url="${!#}"
  case "$url" in
    fixture/api/schedules\?*)
      if [[ "$*" == *"-X POST"* ]]; then
        echo '{"id":"sched_fixture","enabled":true}' > entry
        cat entry
      elif [[ -f entry ]]; then
        if [[ "$mode" == foreign ]]; then echo '[{"id":"other"}]'; else printf '[%s]\n' "$(cat entry)"; fi
      else
        echo '[]'
      fi ;;
    fixture/api/schedules/sched_fixture\?*)
      [[ "$*" == *"-X DELETE"* ]] || exit 30
      if [[ "$mode" != stale ]]; then rm entry; fi
      echo '{"ok":true}' ;;
    fixture/api/schedules-run-due\?*)
      touch probed
      if [[ -f entry ]]; then touch dispatched; exit 31; fi
      if [[ "$mode" == badcount ]]; then echo '{"ok":true,"ran":1}'; else echo '{"ok":true,"ran":0}'; fi ;;
    *) exit 32 ;;
  esac
}
source ../check.sh
STUB
for mode in clean stale foreign badcount; do
  mkdir "$work/$mode"
  result=0
  (cd "$work/$mode" && PYTHONOPTIMIZE=1 mode="$mode" bash ../stub.sh) >"$work/$mode/log" 2>&1 || result=$?
  if [[ -e "$work/$mode/dispatched" ]]; then echo 'FAIL scheduled a provider run'; exit 1; fi
  case "$mode" in
    clean) [[ $result == 0 && -f "$work/$mode/probed" && ! -f "$work/$mode/entry" ]] ;;
    stale|foreign) [[ $result != 0 && ! -f "$work/$mode/probed" ]] ;;
    badcount) [[ $result != 0 && -f "$work/$mode/probed" ]] ;;
  esac
  echo "PASS $mode"
done
