# AGENTS.md

Yonder：跑在自己电脑上的个人 agent 底座。agent 跑在 herdr-core（`hc`）里，多机器、多 CLI、agent 互发消息是 herdr 现成的；Yonder 只补它没有的：提醒（各投各的 bot）、等一件事（`yonder wait`）、把 owner 交出去的事跟到了结（`yonder job`）、bot 和 worker 的定义（`bots/`、`workers/`）和 `SOUL.md` / `USER.md` / `memory/MEMORY.md`（经 hc 模板和 `yonder bot exec` 放进系统提示词），个人微信（owner 在微信里和 bot 说话，`yonder wechat`），以及手机 app 和 tailnet 上的网页（`yonder serve`）。不做什么、为什么这样做见 `docs/adr/`。

## 代码地图

- `crates/yonder-cli`：二进制 `yonder`，后台进程是 `yonder daemon`；给 bot 看的用法在 `src/manual.md`；集成测试 `tests/cli.rs`，假 hc `tests/fake-hc.sh`。
- `crates/yonder-core`：台账、提醒（worker 做的在 `shifts.rs`，`docs/adr/0070`）、等（`waits.rs`，`docs/adr/0062`）、投递、bot、worker 和 `bot exec`、`worker exec`、微信；hc 只经 `hc.rs`，iLink 只经 `wechat.rs`。
- `crates/yonder-model`：共享类型和投递信封。
- `crates/herdc-*`：手机 app 的连接、协议、终端、引擎和测试工具（`herdc-testkit` 起隔离的 hc core）；`herdc-transcript` 把各家 harness 的会话读成对话，`yonder feed`（`yonder-core/src/feed.rs`）在电脑上用它，把行发给手机和网页（`docs/adr/0039`；网页在 `yonder-core/src/web.rs`，页面是 `web/index.html`，`docs/adr/0040`）。
- `app/`：Android app，独立 workspace，不依赖 `yonder-*`。
- `mac/`：Mac app，把网页放进一个窗口（`docs/adr/0064`）。
- `docs/adr/`：架构决定，一篇一个，写为什么。
- `GLOSSARY.md`：术语，一个词一个意思；代码、手册、ADR 用词以它为准。

## 命令

```sh
. ./env.sh               # 先 source：工具链路径
./scripts/check.sh       # clippy + 根 workspace 和 app/ 的全部测试，最后一行 all good
sh app/apk.sh --debug    # 调试签名的 APK；不带 --debug 用正式签名
```

不要另建 target 目录或 worktree；构建前后看一眼磁盘。

## 第一性原理

设计和加东西之前，从要解决的问题推，不从现成的做法或手边的代码推：

1. 先用一句话说清要达到什么，再问什么能直接证明达到了。能真做一次就真做，不另写一套去猜它成不成（`docs/adr/0070`：登记前查 worker 起不起得来，不如让它现在就跑一次）。
2. 每多一个分类、开关、状态或检查，都要说出去掉它会坏什么；说不出，或者已有的那条路也能碰到，就不加。
3. 结果相同的情况走同一条路：起不来、崩了、模型连不上，对 owner 都是没做成，附上原因就行，不各设一套，也不用后备悄悄盖过去。
4. 发现做多了就删，刚写完的也删；ADR 里留一句为什么。

## 工程规则

1. 代码即文档（`docs/adr/0001`）：做什么以代码和测试为准，不另写规格；非必要不加注释。难撤销、不看背景会奇怪、确实有过取舍的决定，在同一次提交里写一篇 ADR（`docs/adr/NNNN-slug.md`，一段话说背景、决定和原因；放弃过的方案写进 Considered Options）；决定变了就写新的、删旧的。
2. 长期存在的状态（投递、回答、微信绑定）任何非终态都要有出路：超时、重启、对方消失时会走到哪一态要写清楚；迟到的结果不能覆盖已经更新的状态。规则分散在几处时，收拢成一个显式状态机（参照 `firing.rs` 的投递、`replies.rs` 的回答：每次改都带着「从」的状态）。
3. hc 只在 `crates/yonder-core/src/hc.rs` 里调用，其他模块用它的接口；测试用假 hc 或 `herdc-testkit` 的隔离 core，不碰真实的 herdr-core。
4. 不凭记忆断言第三方（hc、`security`、NSH、launchd）的行为：查源码或实测；没实测的就跟 owner 说没实测，不当成事实写进代码。
5. 改界面要截图，逐张看过再提交。
6. 不为了过测试改断言；改断言要说明理由。
7. 密钥不进命令行参数、不进日志、不进提示词；加密失败就报错，不退回明文。
8. 提示词（手册、SOUL、记忆、提醒）不写防御性的规则：不为没发生过的事立禁令，不重复别处已经说过的（手册、USER.md、harness 自己会做的），不用「严禁」「一律」压模型。出了错先改诱因，常常是我们自己的示范或流程；示范改对了，就不再补一条规则（见 `docs/adr/0037`）。

## 做到底

owner 交代的改动，从动手到用上都由你接着做，中间不停下来问「要不要继续」「要不要推」：

1. 大改动先用五行以内说清怎么做、怎么算做完，说完接着做；界面的大改先出一张截图给 owner 看方向。
2. 交付前自己验：`./scripts/check.sh` 最后一行是 `all good`；改了 app 的，截图看过，手机连着就在真机上走一遍。
3. 都过了就提交、推送；改了 app 的，`app/build-number` 加一，用正式签名包覆盖安装到手机，装完打开一次（覆盖安装会停掉旧进程，不打开就收不到通知）；改了 `yonder` 的，换掉装着的二进制并重启 daemon。
4. 最后汇报一次：改成了什么样（附前后对比）、怎么验的、哪些没验。

删数据、花钱、改写已推送的历史、要卸载重装 app 的，先问。

## 公开仓库

仓库是公开的。代码、注释、测试、文档里不出现个人信息：家目录绝对路径、真实机器名、Tailscale 主机、域名、真实 agent 名、会话 id。示例名用 nova（主 agent）、gpu-box、homelab、ops、trainer，路径用 `/tmp/example` 或临时目录。

提交和推送前跑 `python3 scripts/privacy.py`，要输出 `nothing personal`、退出 0。它查现在的文件（真实路径、机器名、agent 名、项目名；`docs/`、`README.md`、`GLOSSARY.md` 和本文件另查 owner 的名字和账号），还没推到 origin 的提交加了什么、提交说明，以及不是测试用的 token（测试只用 `tok-synthetic-*`）。要加词就加在它里面。
