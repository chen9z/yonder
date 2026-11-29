# AGENTS.md

Yonder：跑在自己电脑上的个人 agent 底座。agent 跑在 herdr-core（`hc`）里，多机器、多 CLI、agent 互发消息是 herdr 现成的；Yonder 只补它没有的：提醒（各投各的 bot）、bot 的定义和 `SOUL.md` / `MEMORY.md`（经 hc 模板和 `yonder bot exec` 放进系统提示词），以及手机 app（`docs/spec.md` 1.1）。规格见 `docs/spec.md`。

## 代码地图

- `crates/yonder-model`：共享类型和信封 v1，只依赖 serde、serde_json（Android 也编它）。
- `crates/yonder-core`：存储（`ledger.db`）、配置、提醒规则、检查执行、投递状态机、hc 调用（`hc.rs`）、bot 定义（`bot.rs`）、`bot exec` 的上下文、hc 模板和 harness 参数（`exec.rs`）、钥匙串里的 bot env（`keychain.rs`）。
- `crates/yonder-cli`：一个二进制 `yonder`（`src/bin/yonder/`），常驻后台是它的子命令 `yonder daemon`（`daemon_cmd.rs`，原来的 `yonderd`）；集成测试在 `tests/cli.rs`，假 hc 是 `tests/fake-hc.sh`。
- `crates/herdc-*`：app 用的 SSH、协议、终端、引擎（`herdc-engine/src/tools/transcript.rs` 把 pi、Claude Code、codex 的会话文件读成对话）和测试工具（`herdc-testkit` 起隔离的 hc core）；桌面版连本机不走 SSH，起 `hc connect`（`herdc-ssh/src/local.rs`）。
- `app/`：NSH app，独立 workspace，同一份代码出 Android 和 macOS 版；只能依赖 `yonder-model`；桌面版的窗口（名册 + 主区）在 `app/src/shell.rs`，总管（`lead = true` 的 bot）在 `lead.rs`，bot 的主区和终端三级在 `bot_view.rs`，对话里的事件卡片（提醒、交接、别的 agent 发来的）在 `timeline.rs`，右栏（等你处理、正在干活、提醒）在 `panel.rs`，头像在 `avatar.rs`。
- `docs/spec.md`：规格；`docs/DESIGN.md`：手机 app 的界面和交互。

## 命令

```sh
. ./env.sh               # 先 source：工具链路径
./scripts/check.sh       # clippy + 根 workspace 和 app/ 的全部测试，最后一行 all good
sh app/macos.sh          # 打 ad hoc 签名的 Yonder.app，最后一行是它的路径
sh app/apk.sh --debug    # 调试签名的 APK；不带 --debug 用正式签名
```

不要另建 target 目录或 worktree；构建前后看一眼磁盘。

## 工程规则

1. `docs/spec.md` 是唯一依据。改范围、命令、架构时，和代码在同一次提交里更新它；实测得出的结论写回它的「待验证」一节（从待验证挪到已实测，写明依据）。
2. 长期存在的状态（投递、提醒、bot 运行状态）任何非终态都要有出路：超时、重启、对方消失时会走到哪一态要写清楚；迟到的结果不能覆盖已经更新的状态。规则分散在几处时，收拢成一个显式状态机（参照 `docs/spec.md` 的投递状态机）。
3. hc 只在 `crates/yonder-core/src/hc.rs` 里调用，其他模块用它的接口；测试用假 hc 或 `herdc-testkit` 的隔离 core，不碰真实的 herdr-core。
4. 不凭记忆断言第三方（hc、`security`、NSH、launchd）的行为：查源码或实测；没实测的写进 `docs/spec.md` 的「待验证」。
5. 改界面要截图，逐张看过再提交。
6. 不改验收命令、不为了过测试改断言；改断言要说明理由。
7. 密钥不进命令行参数、不进日志、不进提示词；加密失败就报错，不退回明文。

## 公开仓库

仓库是公开的。代码、注释、测试、文档里不出现个人信息：家目录绝对路径、真实机器名、Tailscale 主机、域名、真实 agent 名、会话 id。示例名用 nova（主 agent）、gpu-box、homelab、ops、trainer，路径用 `/tmp/example` 或临时目录。

提交前跑这两条，都要退出 1（没有命中）：

```sh
git grep -inE '(/User[s]/che[n]|/home/che[n]|workmachin[e]|echoni[l]|tailscale\.[a-z0-9-]+|\bcind[y]\b|\ble[o]\b|\bott[o]\b|\bopen-je[v]\b|\bstrat[a]\b|\bninfe[r]\b)' -- 'crates/yonder-*' 'app/' 'docs/spec.md' 'AGENTS.md'
git grep -inE '(\bche[n]\b|mac ?min[i]|\bubunt[u]\b|\bag[y]\b|antigravit[y]|chen9[z]/|/User[s]/)' -- 'docs/spec.md' 'AGENTS.md'
```

每个词最后一个字母加了方括号，匹配的东西不变，只是这两行不会命中它们自己。
