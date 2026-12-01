# AGENTS.md

Yonder：跑在自己电脑上的个人 agent 底座。agent 跑在 herdr-core（`hc`）里，多机器、多 CLI、agent 互发消息是 herdr 现成的；Yonder 只补它没有的：提醒（各投各的 bot）、bot 的定义和 `SOUL.md` / `MEMORY.md`（经 hc 模板和 `yonder bot exec` 放进系统提示词），个人微信（owner 在微信里和 bot 说话，`yonder wechat`），以及手机 app。不做什么、为什么这样做见 `docs/adr/`。

## 代码地图

- `crates/yonder-model`：共享类型和信封 v1，只依赖 serde、serde_json。
- `crates/yonder-core`：存储（`ledger.db`）、配置、提醒规则、检查执行、投递状态机、hc 调用（`hc.rs`）、bot 定义（`bot.rs`）、`bot exec` 的上下文、hc 模板和 harness 参数（`exec.rs`）、钥匙串里的 bot env（`keychain.rs`）、个人微信（`wechat.rs` 调 iLink，`links.rs` 存绑定，`listen.rs` 是 daemon 的监听，`inbox.rs` 存 owner 发来的图片和文件，`commands.rs` 是微信里的 `/new`、`/stop` 这类命令，`replies.rs` 从 pi、codex 的会话文件里取这一轮的回答发回微信）。
- `crates/yonder-cli`：一个二进制 `yonder`（`src/bin/yonder/`），常驻后台是它的子命令 `yonder daemon`（`daemon_cmd.rs`，原来的 `yonderd`）；集成测试在 `tests/cli.rs`，假 hc 是 `tests/fake-hc.sh`。
- `crates/herdc-*`：app 用的 SSH、协议、终端、引擎（`herdc-engine/src/tools/transcript.rs` 把 pi、Claude Code、codex 的会话文件读成对话）和测试工具（`herdc-testkit` 起隔离的 hc core）。
- `app/`：NSH app，独立 workspace，只出 Android 版（桌面直接用 Herdr）；不依赖 Yonder 的 crate；首页（首页对话、Agents、Spaces）在 `app/src/home.rs`，首页对话（设置里选的 bot，按 `yonder.bot` 标签认）在 `lead.rs`，Agents 列表和对话页（`talk_page`）在 `agents.rs`，对话（读 pi、Claude Code、codex 的会话）在 `chat.rs`。
- `docs/adr/`：架构决定（ADR），一篇一个决定，写为什么。

## 命令

```sh
. ./env.sh               # 先 source：工具链路径
./scripts/check.sh       # clippy + 根 workspace 和 app/ 的全部测试，最后一行 all good
sh app/apk.sh --debug    # 调试签名的 APK；不带 --debug 用正式签名
```

不要另建 target 目录或 worktree；构建前后看一眼磁盘。

## 工程规则

1. 代码即文档（`docs/adr/0001`）：做什么以代码和测试为准，不另写规格；非必要不加注释。难撤销、不看背景会奇怪、确实有过取舍的决定，在同一次提交里写一篇 ADR（`docs/adr/NNNN-slug.md`，一段话说背景、决定和原因；放弃过的方案写进 Considered Options）；决定变了就写新的、删旧的。
2. 长期存在的状态（投递、提醒、bot 运行状态）任何非终态都要有出路：超时、重启、对方消失时会走到哪一态要写清楚；迟到的结果不能覆盖已经更新的状态。规则分散在几处时，收拢成一个显式状态机（参照 `firing.rs` 的投递、`replies.rs` 的回答：每次改都带着「从」的状态）。
3. hc 只在 `crates/yonder-core/src/hc.rs` 里调用，其他模块用它的接口；测试用假 hc 或 `herdc-testkit` 的隔离 core，不碰真实的 herdr-core。
4. 不凭记忆断言第三方（hc、`security`、NSH、launchd）的行为：查源码或实测；没实测的就跟 owner 说没实测，不当成事实写进代码。
5. 改界面要截图，逐张看过再提交。
6. 不改验收命令、不为了过测试改断言；改断言要说明理由。
7. 密钥不进命令行参数、不进日志、不进提示词；加密失败就报错，不退回明文。

## 公开仓库

仓库是公开的。代码、注释、测试、文档里不出现个人信息：家目录绝对路径、真实机器名、Tailscale 主机、域名、真实 agent 名、会话 id。示例名用 nova（主 agent）、gpu-box、homelab、ops、trainer，路径用 `/tmp/example` 或临时目录。

提交和推送前跑 `python3 scripts/privacy.py`，要输出 `nothing personal`、退出 0。它查现在的文件（真实路径、机器名、agent 名、项目名；`docs/`、`README.md` 和本文件另查 owner 的名字和账号），还没推到 origin 的提交加了什么、提交说明，以及不是测试用的 token（测试只用 `tok-synthetic-*`）。要加词就加在它里面。
