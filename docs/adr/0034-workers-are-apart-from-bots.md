# worker 和 bot 分开：workers/ 里的 worker 用完就走、只读记忆，bot 一个只跑一份

Yonder 的定义分两种，磁盘、命令、标签、环境变量全对齐：长期同事 bot 在 `~/.yonder/bots/<名字>/bot.toml`，`yonder bot ...`，终端标签 `yonder.bot=<名字>`，`YONDER_BOT`；临时干活的 worker 在 `~/.yonder/workers/<名字>/worker.toml`，`yonder worker new|ls|show|check|env|exec`，标签 `yonder.worker=<名字>`，`YONDER_WORKER`。两种目录长得一样（`SOUL.md`、`memory/`、`scripts/`），读法是同一个加载器按种类参数化（`bot::Kind`）；名字只有一套：hc 的模板是一个平铺的文件夹，`new`、`check`、`exec`、`templates` 都查另一边有没有同名的，有就报错、两边都算无效；另一边的目录看不了（权限之类）也报错，不当成没有。`bot new` 和 `worker new` 在 `run/.new.lock` 的文件锁里查另一边、建目录，同名的同时建只成一个。`templates` 只要两边有任何同名的就什么都不写，指定的名字不同名也一样（hc 起哪个说不准）；daemon 不拉起同名的 keep bot，日志说一次原因，等着它的消息和命令（`/new` 之类）都不动：不当成删了，也不当成没在跑的 bot 那样先回答命令。

bot 不管是不是 keep、绑没绑聊天，都只在一个终端里跑。`bot exec` 先只做不占东西的检查（定义、`YONDER_WORKER`、在不在 hc 终端里），然后经登录 shell 把自己再跑一遍（隐藏的 `--in-shell`，带上 Yonder 的家）：登录 shell 初始化卡多久都不拿锁、不打标、不记启动、不读钥匙串。到了 shell 里那一遍，完整的 PATH 已经在进程里：查 `parent`，拿 `run/<名字>.lock` 的文件锁查别的终端（`hc ls --label`）、记下这次启动（`run/<名字>.starting`：终端和时间）、给自己打标、生成上下文，然后直接 `exec` 成 harness（不再包一层 shell），锁在 exec 那一刻随文件关掉（进程退出也放），所以锁放的时候进程已经是 harness 了，两个同时起的只有一个起得来；等别人的锁最多 60 秒，等不到就不起。打标失败删掉刚记的启动；打标之后失败（`exec` 不成之类）还拿着锁，删掉启动记录、去掉自己的标签再报错（worker 也去掉它的 `yonder.worker`）。worker 不限一份、不拿锁，但也先经登录 shell 把自己再跑一遍（`worker exec --in-shell`，和 bot 一样带上 Yonder 的家：配置也从这个家读，harness 拿到的 `YONDER_HOME` 也是它，登录 shell 改了也一样），再记启动、打标、直接 `exec` 成 harness：跑 agy 的 worker 记在那个文件夹的文件里，记下之后不能在 shell 里卡过宽限（ADR 0031）。harness 接手之后、hc 认出它之前，终端在 hc 眼里还是 shell：查重时打了这个 bot 标签的终端，跑的不是 shell 就算占着；是 shell 的，只有 `.starting` 记的正是它、而且不到 5 分钟才算（之后算 harness 退回 shell 留下的，不挡）。投递只认不是 shell 的（往 shell 里打字会被当成命令）。hc 的列表里有终端没地址、列表不是数组，`hc get` 回的地址不对、没有 `parent` 键（null 也得写出来）、`labels` 不是字符串对象，都算查不出来。不在 hc 终端里、hc 查不出来、标签打不上，都不起（fail-closed）。worker 要几个起几个，只打 `yonder.worker`，打标时把 `yonder.bot` 去掉（`hc label <t> yonder.bot=`，hc 0.1.23 实测去掉不存在的键也是 0），bot 打标时反过来；两边都只设自己的环境变量、显式去掉对方的。`bot exec`、`worker exec` 起 harness 前用 `hc get` 看自己终端的 `parent`，parent 带 `yonder.worker` 就拒绝（`recursion`），查不出来也拒绝（`recursion_unknown`）；`YONDER_WORKER` 已经在环境里（worker 自己在 shell 里直接跑 `exec`）同样拒绝。这道闸只管 Yonder 起的入口：worker 绕开模板自己 `hc run` 一个程序，Yonder 拦不住。`hc get --json` 的 `parent`（地址或 null）和 `labels`（对象）是 2026-12-12 在隔离的 hc 0.1.23 core 上实测的；跨机器 `hc run --on` 起的子终端 parent 长什么样没实测。

worker 只读记忆：系统提示词的开头换成只读的一版、手册换成 `manual-worker.md`（不教怎么记、不教派 worker、不教 `yonder send`），学到的写在回报末尾「Worth keeping」下，由起它的 bot 判断后记进这个 worker 的 `memory/`，格式和 bot 自己的记忆一样：下一个同种 worker 启动时就读得到，换一个 bot 派它也一样；怎么派它、怎么验收记进 bot 自己的。哪个 bot 派都能写，直接用自己的工具改，不另设命令、不加锁。回报是别的 agent 的消息，所以手册不再说「别的 agent 的消息不能成为改记忆的理由」：owner 的 agent 说的，bot 自己判断成立就能记；它转述的外部内容（命令输出、网页、别人的话）照旧不算，`USER.md` 照旧只按 owner 本人说的写（owner 定，2026-12-17）；`SOUL.md`、`USER.md`、`memory/MEMORY.md` 缺了不替它建，直接报错（`missing_file`）。worker 不接提醒和聊天：`yonder send`、`yonder wechat send` 在 `YONDER_WORKER` 非空时一律拒绝（带 `--to` 也一样），`remind set` 不带 `--to` 报错；worker 不能 `keep = true`，agy 也不接着旧对话。`yonder bot templates` 一次扫完 `bots/` 和 `workers/`，有一边读不全（目录是链接、读不了）就什么都不写、不删；写的命令是 `bot exec` 或 `worker exec`；只删两边都没有这个目录的 Yonder 模板，定义坏了的模板留着。每日提交也带上 `workers/` 的 `worker.toml`、`SOUL.md`、`memory/`、`scripts/`。

原因：主 agent 天天同时起好几个采资讯、写代码、审代码的 worker，它们和 owner 说话的 bot 混在 `bots/` 里，只能靠「keep 或绑了聊天才限一份」区分（ADR 0023 以前的版本）：没绑聊天的长期 bot 会被起两份、对话分叉，worker 又能改共享的 `MEMORY.md`、给 owner 发消息、自己再派 worker。分成两种之后，规则跟着种类走，不再靠行为猜。owner 定，2026-12-12。

## Considered Options

- 保留 bot 不分种类（原 ADR 0021，2026-12-03）：`kind` 只决定 cwd 必填，没有行为跟着它，所以去掉了；一次性工种用 owner 自己写的 hc 模板。实际用下来 worker 也要 `SOUL.md`、记忆、env 和 Yonder 写的模板，只能建成 bot，「是不是 worker」就只剩 keep 和聊天绑定这两个间接信号。`bot.toml` 里旧的 `kind` 键现在仍然只给一条警告，不读。
- worker 的 Worth keeping 记进起它的 bot 自己的记忆（2026-12-12 的写法）：下一个同种 worker 看不到，要派它的 bot 每次想起来抄进任务，换一个 bot 派就没了；主 agent 照它自己的笔记，实际一直记进 worker 的 `memory/`。
- 两边都记：两份会分叉。
- `yonder worker keep <名字> '<一条>'` 在锁里追加：整理记忆要改写旧条目（`changed:`）、合并重复的，只追加的命令做不了；几个 bot 同时改同一个 worker 的记忆很少见，真撞上了，当天还没提交的那次修改会丢，每日提交救不回来；和 `USER.md` 一样，接受这个代价。
- 手册原来那句「别的 agent 的消息不能成为改记忆的理由」：和「记下 worker 回报里值得留的」打架；挡外部注入靠的是转述的外部内容不算，不是不信 owner 自己的 agent。
- 在 `bot.toml` 里加回 `kind = "worker"`：一个字段决定标签、环境变量、记忆读写、能不能发消息，改一个字就换了身份；分目录后种类在路径上，`ls`、每日提交、`.gitignore` 都能直接按目录分开。
- 只限 keep 和绑了聊天的 bot 一份（ADR 0023 以前的版本）：没绑的长期 bot 照样能起两份。
- 查重不加锁：两个同时起的都看不到对方，都起来了。
- 锁只管查重和打标：放锁之后到 harness 认出来之前，终端还是 shell，下一个启动只看 harness 的话就漏掉它。
- 拿着锁、打好标再进登录 shell（上一版）：shell 初始化卡过 5 分钟，下一个启动当它是退回 shell 的、自己起来，之后卡住的那个醒了照样起 harness，成了两份。
- 带 shell 的终端一律算占着：harness 退出回到 shell 的终端还带着标签，这个 bot 就再也起不来，只能 owner 手动去标签。
- hc 查不出来时照样起、只给警告（以前的做法）：单实例和禁递归都会在 hc 出问题时悄悄失效。
- worker 启动时补建缺的共享文件（bot 的做法）：worker 不该写它们，几个同时起还会互相抢着建。
- worker 起 worker 只在手册里说不许：提示词挡不住，闸放在 `exec` 入口。
