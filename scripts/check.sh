#!/bin/sh
# Everything that runs without a phone: clippy and the tests of the crates
# and of the app (headless, against isolated cores). `--times N` runs the
# tests N times, to catch the flaky.
set -e
cd "$(dirname "$0")/.."
. ./env.sh
python3 scripts/test-apk.py
times=1
[ "${1:-}" = --times ] && times=$2
cargo clippy -q --all-targets -- -D warnings &
crates=$!
(cd app && cargo clippy -q --all-targets -- -D warnings)
wait $crates
i=0
while [ $i -lt "$times" ]; do
  i=$((i + 1))
  echo "tests, run $i of $times"
  # The two workspaces share nothing: the app's tests (the longest) run
  # beside the crates', their output after.
  # The app's tests read conversations with the yonder built here.
  cargo build -q -p yonder-cli
  app_log=$(mktemp)
  # They mostly wait (for a core, a line, an agent): more at once than cores.
  (cd app && RUST_TEST_THREADS=32 cargo test -q) >"$app_log" 2>&1 &
  app=$!
  crates=0
  cargo test -q || crates=$?
  apps=0
  wait $app || apps=$?
  cat "$app_log"
  rm -f "$app_log"
  [ $crates -eq 0 ] && [ $apps -eq 0 ] || exit 1
done
echo "all good"
