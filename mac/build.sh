#!/bin/sh
# The Mac app (docs/adr/0073), signed for this Mac only: mac/out/Yonder.app.
# --install: into ~/Applications, where macOS lets it notify.
set -eu
# nsh packages with its own profile, `runner`: whole-program optimization, 4
# minutes for any change. Without it, 15 seconds, and 9 MB more.
export CARGO_PROFILE_RUNNER_LTO=off CARGO_PROFILE_RUNNER_CODEGEN_UNITS=16 CARGO_PROFILE_RUNNER_INCREMENTAL=true
# Panic messages name their source files: this machine's paths stay out.
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$HOME=~"
cd "$(dirname "$0")/../app"
. ../env.sh
HERDC_BUILD=${HERDC_BUILD:-$(cat build-number)}
HERDC_COMMIT=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
export HERDC_BUILD HERDC_COMMIT
rm -rf ../mac/out
mkdir -p ../mac/out
"${NSH:-nsh}" package --target macos --id "${YONDER_MAC_ID:-dev.yonder.mac}" --name "${YONDER_MAC_NAME:-Yonder}" --build "$HERDC_BUILD" --sign - -o ../mac/out
if [ "${1:-}" = --install ]; then
  mkdir -p "$HOME/Applications"
  rm -rf "$HOME/Applications/Yonder.app"
  cp -R ../mac/out/Yonder.app "$HOME/Applications/Yonder.app"
fi
