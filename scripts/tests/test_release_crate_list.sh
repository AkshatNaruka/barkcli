#!/usr/bin/env bash
# Every workspace member must be version-bumped by auto_release_on_master.sh,
# otherwise path+version deps (e.g. barkcli-cli -> barkcli-kernel) stop resolving.
set -euo pipefail
cd "$(dirname "$0")/../.."
fail=0
for m in $(python3 -c "import tomllib;print(' '.join(tomllib.load(open('Cargo.toml','rb'))['workspace']['members']))"); do
  if ! grep -q "\"$m/Cargo.toml\"" scripts/auto_release_on_master.sh; then
    echo "missing from auto_release bump list: $m"; fail=1
  fi
done
exit $fail
