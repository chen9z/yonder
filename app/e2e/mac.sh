#!/bin/sh
# sh app/e2e/mac.sh: the Mac app in a real (unshown) window, on an hc core, a
# Yonder home and pretend agents of its own. Pictures come to /tmp/yonder-e2e.
# --release: as it is installed, for how quick it is.
set -eu
cd "$(dirname "$0")/.."
. ../env.sh
REAL=$HOME
HC=$(command -v hc || echo "$REAL/.local/bin/hc")
Y=$PWD/../target/debug/yonder
R=/var/tmp/herdc-test-desk
OUT=/tmp/yonder-e2e
(cd .. && cargo build -q -p yonder-cli)
unset HC_TERMINAL_ID HC_TERMINAL_SOCKET HC_SCOPE YONDER_BOT YONDER_WORKER
[ ! -x $R/bin/hc ] || $R/bin/hc server stop >/dev/null 2>&1 || true
rm -rf $R $OUT
mkdir -p $R/run $R/state $R/config/herdr-core/templates $R/home/.local/bin $R/home/work/notes $R/home/work/src $R/bin $R/yonder $OUT
cat > $R/bin/hc <<W
#!/bin/sh
unset HC_TERMINAL_ID HC_TERMINAL_SOCKET HC_SCOPE YONDER_BOT YONDER_WORKER
export HOME=$R/home HC_SESSION=test XDG_RUNTIME_DIR=$R/run XDG_STATE_HOME=$R/state XDG_CONFIG_HOME=$R/config SHELL=/bin/sh YONDER_HOME=$R/yonder YONDER_HC=$R/bin/hc
exec '$HC' "\$@"
W
chmod +x $R/bin/hc
ln -s $R/bin/hc $R/home/.local/bin/hc
ln -s $R/yonder $R/home/.yonder
trap '$R/bin/hc server stop >/dev/null 2>&1 || true' EXIT
mkdir -p $R/home/fake-bin
# (A login takes a moment, as a person's does.)
printf 'PATH="$HOME/fake-bin:$PATH"\n[ ! -t 0 ] || sleep 2\n' > $R/home/.profile
cat > $R/home/fake-bin/pi <<'P'
#!/bin/sh
[ "$1" = --list-models ] || exec sh "$HOME/new.sh"
printf 'provider  model    context  max-out  thinking  images\n'
printf 'fake model-x 400K 32K yes yes\nfake model-y 1M 32K yes no\nfake small 8K 2K no no\nlocal qwen/Qwen3.8-27B 220K 65K yes yes\nlocal Muse-Glimmer-1.5-30B 491K 32K yes yes\n'
P
chmod +x $R/home/fake-bin/pi
printf -- "---\nname: scout\ndescription: looks\ncommand: exec '%s' worker exec scout\n---\n" "$Y" > $R/config/herdr-core/templates/scout.md
# The pretend Pi of tests/app.rs, and a second with a session of its own.
awk '/^const FAKE_PI: &str = r#"/ { on = 1; sub(/^const FAKE_PI: &str = r#"/, "") } on && /"#;$/ { sub(/"#;$/, ""); print; exit } on' tests/app.rs > $R/one.sh
sed 's/_fake\.jsonl/_nova.jsonl/' $R/one.sh > $R/nova.sh
sed 's/_fake\.jsonl/_new.jsonl/' $R/one.sh > $R/home/new.sh
(cd $R/home/work && git init -q . && echo x > src/main.rs && echo x > README.md)
sips -s format png icon/mac.svg --out $OUT/icon.png >/dev/null
mkdir -p $R/home/vault/.obsidian $R/home/vault/wiki
printf -- '---\nstatus: draft\ndate: 2026-09-15\ntags: [a, b]\n---\n\n# 选哪一个\n\n先看 [[other|另一篇]]。\n\n## 对比\n\n| | 甲 | 乙 | 丙 |\n|---|---|---|---|\n| 做法 | 每次都从头读一遍，慢，但不会漏 | 只读变了的那些，快，要记住上次读到哪 | 两个都要，先读变了的，每天再从头读一遍 |\n\n## 结论\n\n选丙。\n\n## 接下来\n\n先试一周。\n' > $R/home/vault/wiki/linked.md

agent() { n=$1 at=$2; shift 2; $R/bin/hc run --json --bg --no-parent --no-notify --keep --name "$n" --cwd "$at" "$@" >/dev/null; }
yonder() { env -i HOME=$R/home PATH=$R/bin:/usr/bin:/bin:/usr/sbin:/sbin YONDER_HOME=$R/yonder YONDER_HC=$R/bin/hc XDG_CONFIG_HOME=$R/config XDG_RUNTIME_DIR=$R/run XDG_STATE_HOME=$R/state HC_SESSION=test "$@" >/dev/null; }
agent one $R/home/work -- sh $R/one.sh
agent two $R/home/work/notes -- sh -c "printf '\\033]7501;state=idle:app=codex\\033\\\\'; exec sleep 100000"
yonder "$Y" bot new nova --harness pi
agent nova $R/home/work --label yonder.bot=nova -- sh $R/nova.sh
yonder YONDER_BOT=nova "$Y" remind set '看看 gpu-box 还空着没有' --every 6h
yonder YONDER_BOT=nova "$Y" ask set '今晚停掉 gpu-box？' --why '空了 9 天' --option '停' --option '留着'

export CARGO_HOME="${CARGO_HOME:-$REAL/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$REAL/.rustup}"
HOME=$R/home SHELL=/bin/sh HC_SESSION=test XDG_RUNTIME_DIR=$R/run XDG_STATE_HOME=$R/state XDG_CONFIG_HOME=$R/config PATH=$R/bin:$PATH nsh test e2e/mac.test.ts --target macos --headless "$@"
