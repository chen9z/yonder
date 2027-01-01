# Yonder

跑在自己电脑上的个人 agent 底座。agent 跑在 [herdr](https://github.com/herdrdev/herdr-app) 里：多台机器、多种 CLI（pi、codex、Claude Code、agy）、agent 之间互发消息，herdr 都已经有了。Yonder 只补它没有的：

- **bot**：`~/.yonder/bots/<名字>/` 里的 `bot.toml`（目录、harness、模型、env、vars）、`SOUL.md`（它是谁，owner 说了才改）和 `memory/`（它的记忆，自己随时改，入口 `memory/MEMORY.md`，[Agent Memory Repo](https://github.com/AgentMemoryRepo/agentmemoryrepo) 格式）；所有 bot 共用的 `~/.yonder/USER.md` 记 owner 是谁、要什么，哪个 bot 都能改。hc 从 Yonder 写的模板起它，`SOUL.md`、`USER.md`、`MEMORY.md` 放进它的系统提示词；每个 bot 只在一个终端里跑。Yonder 的家是 git 仓库时，daemon 每天 23:50 提交一次 `bots/`、`workers/` 和 `USER.md`。
- **worker**：`~/.yonder/workers/<名字>/` 里的 `worker.toml`，其余同 bot；bot 派它干一件事，要几个起几个，记忆只读，学到的写进回报；不接聊天，也不能再起 worker 或 bot。
- **提醒**：每条提醒属于一个 bot，到点由后台的 `yonder daemon` 投进那个 bot 的终端；写明 `--by <worker>` 的，直接起一个新 worker 去做，有结果或没做成才告诉 bot（`docs/adr/0070`）。
- **等**：bot 要等一件不知道几点会来的事（合并、发版、机器恢复），登记一条命令就下班；daemon 隔一阵跑一次，等到了、到期了或一直查不了，才叫醒它。
- **收件箱**：要 owner 定的事（请示、bot 出错停下、消息积压）和 bot 做完的结果，在每个对话的输入框上面露一条，点开就能看、能答，看过就没了；手机、Mac、网页是同一份，有新的手机就通知。bot 不用专门汇报，Yonder 从对话里读它最后说的话。定时任务、bot 在等什么、worker 在设置里。
- **个人微信**：bot 绑定个人微信，owner 在微信里说的话投进它的终端，pi、codex、agy 那一轮的回答自动发回；收发文字、图片和文件，`/new`、`/stop` 这类命令在微信里直接用。
- **手机 app**（Android）：经 SSH 连上电脑的 herdr，每个 bot 一行，点进去就是和它的对话，没在跑的一键起；也能看所有 agent、接着在终端里干活。
- **网页**：`config.toml` 里写 `[web] listen = "<tailscale ip -4>:4200"`，daemon 就在 tailnet 上提供一个页面：在跑的 agent（bot 在前），点开是对话，能发消息、停止、看每一步；输入框上面是收件箱，能答请示；再写一行 `lead = "<bot>"`，它就一直排在列表最上面；手机、平板、别的电脑的浏览器都能开。不要令牌，连得上 tailnet 的就当是你。
- **Mac app**：和手机是同一个 app，桌面上另排一遍：左边是 bot 和各项目里的 agent，中间是对话或它的终端，文件、改动开在右边，设置占满窗口；⌘K 什么都能找。`sh mac/build.sh --install` 装到 `~/Applications`。

代码即文档：做什么看代码和测试，为什么这样做看 [`docs/adr/`](docs/adr/)。

## 构建和安装（macOS）

```sh
. ./env.sh                        # 工具链路径，按自己的机器改
./scripts/check.sh                # clippy 和全部测试，最后一行 all good
cargo build --release -p yonder-cli
install -m 755 target/release/yonder ~/.local/bin/yonder
yonder ctl service-plist          # launchd 的 plist：放进 ~/Library/LaunchAgents 后 launchctl 载入
yonder bot new nova --harness pi  # 一个 bot；之后 yonder bot templates 写 hc 模板
yonder wechat link nova           # 可选：扫码绑定个人微信
```

需要 [herdr-core](https://releases.herdr.dev)（`hc`）和 Rust。bot 的 env（密钥）用 `yonder bot env set` 存进登录钥匙串，不是密钥的变量连值写进 `vars`。

## 手机 app

需要 [NSH](https://crates.io/crates/nsh-core) 0.12.0（PATH 里的 `nsh` 不是这个版本时，用环境变量 `NSH` 指定）、Android SDK/NDK 和 JDK 21（路径在 `env.sh`）。只支持 Android（arm64，Android 9 及以上），界面有中文和英文。

```sh
sh app/apk.sh --debug             # 调试签名：app/.nsh/out/Yonder.apk
sh app/apk.sh --install           # 正式签名，并装到连着的手机上
```

不加 `--debug` 时用正式密钥签名：密钥在 `~/.config/herdc/release.jks`（可用 `HERDC_KEYSTORE` 换路径），密码从 macOS 钥匙串的 `herdc-release-keystore` 读。缺了任何一样就停下，不会退回调试签名。

## 目录

| 路径 | 内容 |
|---|---|
| `crates/yonder-cli` | 二进制 `yonder`，后台进程是它的 `yonder daemon` |
| `crates/yonder-core` | 台账、提醒、投递、hc 调用、bot、微信 |
| `crates/yonder-model` | 共享类型和投递信封 |
| `crates/herdc-*` | app 用的 SSH、herdr-core 协议、终端仿真、引擎、测试工具，以及会话解析（`herdc-transcript`，电脑上的 `yonder feed` 用它）；`herdc-model` 沿用 herdr-app 的代码（Apache-2.0，见 `app/NOTICE`） |
| `app/` | NSH app（独立 workspace） |
| `scripts/` | `check.sh`（clippy 和测试）、`privacy.py`（提交前查个人信息） |
| `e2e/` | 真机上用的 adb 小工具、终端滚动的性能采样 |
