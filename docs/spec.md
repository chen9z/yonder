# Yonder 规格

本文是 Yonder 的唯一依据：范围、命令、架构以这里为准，改动时和代码同一次提交更新。
写法：已经在代码里的写「已实现」，还没做的写「计划（包名）」；材料和代码不一致时按代码写，并记进最后一节。
`docs/DESIGN.md` 记的是手机 app 的界面和交互细节，和本文不冲突时照它；冲突时以本文为准。

示例名：主 bot 叫 nova，常驻 bot 叫 trainer、ops，机器叫 gpu-box、homelab，路径用 `/tmp/example`。

## 1. 范围

Yonder 是跑在自己电脑上的、herdr 之上的一层薄薄的 agent 底座。agent 本身跑在 herdr-core（`hc`）的终端里，多机器、多种 CLI、agent 之间互发消息都是 herdr 现成的；人在桌面上直接用 Herdr，在手机上用 Yonder 的 Android app。Yonder 只做 herdr 没有的部分：

| 部件 | 是什么 | 状态 |
|---|---|---|
| `yonder` | 唯一的二进制。命令行：提醒、后台进程状态、bot 的定义、hc 模板、日志 | 已实现 |
| `yonder daemon` | 后台进程（原来单独的二进制 `yonderd`，Y1 并进 `yonder`）：提醒到点、跑带检查的提醒、把每条投进它所属 bot 的终端 | 已实现 |
| 微信 | `yonder wechat`：bot 绑定个人微信（扫码），daemon 把 owner 在微信里说的投进 bot 的终端；pi、codex 这一轮的最后回答由 daemon 发回，别的 harness 的 bot 用 `yonder wechat send` 回；收发图片和文件；见 2.7 | 已实现（I1 第一版，私聊：文字、图片、文件） |
| 存储 | SQLite `ledger.db`（WAL） | 已实现 |
| bot | 用户定义的 agent：`bot.toml`（机器、cwd、harness、model、env）、`SOUL.md`（它是谁）、`MEMORY.md`（它记住的），后两个由它自己改；hc 从 Yonder 写的模板起它，起来时把这两个文件放进系统提示词 | 已实现（S1） |
| App | NSH app 的 Android 版：在手机上看、接着干活 | 维护（S1 起不再出 macOS 版，见 6 节） |

不做：

- 不调大模型，不自己当 agent harness；agent 一律由 `hc` 跑。
- 不重复 herdr 已有的：不自己起停、暂停、重置 bot（hc 和 Herdr 做），不做任务台账、交接、「总管」，不做桌面客户端（桌面直接用 Herdr，2026-11-29 定，S1 删除）。手机首页第一个页签对着哪个 bot 是手机自己的设置，不是 Yonder 的「总管」（第 6 节「首页对话」）。
- 不往 bot 的工作目录写东西：身份和记忆在 `~/.yonder/bots/<名字>/`，经系统提示词带给它（S1，取代以前往工作目录推 `AGENTS.md`）。
- 不做记忆搜索、记忆自动整理，改 `SOUL.md`、`MEMORY.md` 不要审批（2026-11-29 定）。
- 远端机器上的 bot：S1 只做本机，远端的 `SOUL.md` / `MEMORY.md` 怎么回写待定（见 9.2）。
- 之后再做：个人助理接 Telegram / Discord（I1 第一版先接个人微信，2026-11-30 定），多个 bot 编成组互相沟通（不是最高优先级），见第 8 节。

### 1.1 需求和分工（2026-11-29 定）

herdr 已经满足大部分需求，Yonder 在它上面补这几件：

1. 手机上访问、接着干活：Android app（已有）。
2. 多台机器、多个 CLI 工具：herdr 已支持，Yonder 不做。
3. 多个 CLI agent 协作：`hc send` 已支持（收到的是 `<hc from="…">…</hc>`），Yonder 不另造通信原语。
4. 启动 CLI 工具时带上一段上下文（`SOUL.md`、`MEMORY.md`），agent 运行中可以直接改它们、持续改进：S1，见 2.6。
5. 多个 agent 编成组、互相配置沟通：之后，不是最高优先级。
6. 某个 bot 当个人助理，接聊天软件：第一版接个人微信（2026-11-30 定，见 2.7），哪个 bot 接由绑定决定；Telegram、Discord 之后。

提醒保留：每条提醒属于一个 bot，到点投进那个 bot 自己的终端（2.2、2.3）。

公开仓库：代码、注释、测试、文档里不出现个人信息（家目录绝对路径、真实机器名、Tailscale 主机、域名、真实 agent 名、会话 id）。个人的东西只放在仓库外的配置文件里。

## 2. 领域模型

类型在 `yonder-model`（只依赖 serde、serde_json），存取和规则在 `yonder-core`。时间一律存 UTC `YYYY-MM-DDTHH:MM:SSZ`。

### 2.1 任务（S1 删除）

`yonder task` 和任务模型 S1 删掉了（herdr 和各 agent 自己管手上的活）。台账里的 `tasks` 表留着不用（迁移只追加）。

### 2.2 提醒（已实现）

- id `R-0001`；`content` 最长 4096 字节，超长报 `bad_input`。
- 三种：一次性（`--in`、`--at`）、周期（`--every`：`5m`、`2h`、`1d`、`daily@09:00`、`weekly:1@09:00`）、带检查（`--every` 加 `--check`）。
- 状态：`active` → `fired`（一次性到点）、`cancelled`（取消）、`expired`（检查到期）；`fired`、`cancelled`、`expired` 都是终态。周期提醒到点后仍是 `active`，下次时间往后挪。
- 带检查的提醒：设置时当场跑一次命令，失败就不建；成功存输出（trim 后）的 SHA-256 作基线，不存原文。之后每次到点跑一次：哈希变了就投递 `check_changed`；连续失败 3 次投递一次 `check_failing`，成功后清零；`--once` 时第一次变化后停；检查期限默认 7 天，最长 90 天或 `forever`，到期投递 `check_expired` 并转 `expired`。
- `snooze` 把下次时间推到「现在 + 时长」。
- 归属（S1，迁移第 8 步加 `reminders.bot`）：每条提醒属于一个 bot，到点投给它。`yonder remind set` 的 `--to <bot>` 指定；没写时用环境变量 `YONDER_BOT`（`bot exec` 给 bot 的进程设的，所以 bot 在自己终端里设的提醒归它自己）；都没有报 `no_bot: say which bot it is for; add --to <bot> (in a bot's terminal it is that bot)`。bot 必须在 `bots/` 里有合法定义，否则照 B1 报 `not_found`、`bad_name` 或 `bot_invalid`，不建。`remind ls` 多一列 bot，`--json` 多 `bot`（`yonder_model::Reminder::bot`；迁移前建的提醒是 `null`）。

### 2.3 投递（已实现，S1 改成各投各的 bot）

`yonderd` 每一条触发记一行投递，和推进提醒写在同一个事务里，`(reminder_id, trigger_kind, due_at)` 唯一，所以同一次触发只记一次。owner 在微信里说的话也记成投递（`trigger_kind` 是 `message`，没有提醒，`(bot, message_id)` 唯一，见 2.7），走同一个状态机。投递自己记着投给哪个 bot（`deliveries.bot`，迁移第 9 步加，以前的从它的提醒抄过来）。投给那个 bot 的终端：`hc ls --json --label yonder.bot=<名字>` 里第一个活着的（这个标签由 `bot exec` 在终端起来时打上，见 2.6）。状态机：

| 从 | 到 | 条件 |
|---|---|---|
| `pending` | `sending` | 找到那个 bot 的终端，开始 `hc send` |
| `sending` | `sent` | `hc send` 成功 |
| `sending` | `pending` | hc 在打字前就拒绝（错误 kind 在白名单里，见第 4 节），或进程没起来 |
| `sending` | `lost` | 其他任何失败、超时、被信号打断；可能已经送到，所以不再重发 |
| `pending` | `lost` | 单条就超过一批的上限（256 KiB）；或那个 bot 的 `bots/<名字>/bot.toml` 没了（永远没人收，S1） |
| `sending`（重启时遗留） | `lost` | 上次发到一半 yonderd 退出了 |
| `pending`（迁移第 8 步时还在的） | `lost` | 以前都投给「总管」，迁移后没有归属，不知道该投给谁 |

原则是「最多送一次」：可能送到过的不重发，记成 `lost`，`yonder ctl status` 显示 lost 的数量。bot 定义着但没在跑（没有带它标签的活终端）时投递留在 `pending`，下一轮再试，不替它起终端；原因每个 bot 只在变了时往 `yonderd.log` 写一行 `not delivered to <bot>: …`。没有归属的提醒（迁移前建的）到点只发本机通知，不记投递。

### 2.4 信封 v1（已实现）

写进 bot 终端的格式：一行头 `[yonder key=value ...]`，然后正文。例：

```text
[yonder kind=remind id=R-0003 trigger=check_changed due=2026-11-26T16:21:25Z]
文件变了
Check output now:
<payload untrusted="true" source="check_output">
b
</payload>
```

外部内容（检查输出）一律放进 `<payload untrusted="true">`；正文里行首的 `[yonder` 转义成 `\[yonder`，`</payload>` 转义成 `<\/payload>`，头里的值把空白和方括号换成 `_`，外部内容伪造不了信封头。

### 2.5 bot（定义已实现，B1）

bot 定义放在 `<home>/bots/<名字>/`，名字限 `^[a-z][a-z0-9-]{0,31}$`，必须和目录名一致。`bot.toml`：

```toml
name        = "trainer"           # 必填
description = "GPU 训练"          # 必填，一句话
kind        = "persistent"        # persistent | oneoff，必填
machine     = "local"             # local 或 hc 机器名，默认 local
cwd         = "~/bots/trainer"    # persistent 必填；oneoff 可空（在终端起来的地方干活）
harness     = "codex"             # codex | pi | claude | 其他字符串，必填
model       = ""                  # 可空
args        = []                  # 可空
memory_id   = "trainer"           # 可空，见「记忆」一节
env         = ["EXAMPLE_API_KEY"] # 可空，只写变量名
labels      = ["herdr.space=sp1", "where=homelab / ops"]  # 可空，终端的额外标签（B6）
```

- L1 加过的 `lead` 字段 S1 删了：旧文件里还写着时是未知字段，`bot check` 报警告。

- `env` 的名字限 `^[A-Z_][A-Z0-9_]*$`，拒绝系统变量和 Yonder 自己的：`PATH HOME SHELL USER LOGNAME PWD TMPDIR TERM LANG TZ`，以及 `YONDER_`、`LC_`、`DYLD_`、`LD_` 开头的。同名写两次是警告。值只存在钥匙串里，起 bot 时注入（见 2.6）；不进 `bot.toml`、不进提示词、不进日志。
- `labels`（B6）：字符串数组，每项 `key=value`，在第一个 `=` 处分开（value 里可以再有 `=`）。`bot exec` 在终端起来时先给它打 `yonder.bot=<名字>`，再按这里的顺序打上每一项（一次 `hc label`，见 2.6）。规则，违反的都是 error：没有 `=`、key 或 value 为空；key 不符合 `^[a-z0-9][a-z0-9._-]{0,63}$`；key 以 `yonder.` 开头（Yonder 自己用）；value 有控制字符（换行、制表也算）或超过 256 字节（空格和 `/` 可以）；同一个 key 写两次；超过 16 项；不是字符串数组。error 都以 `labels` 开头，写出出错的那一项（按转义显示，换行写成 `\n`），如 `labels "a=line\nbreak": the value has a control character`；超过 16 项写 `labels has 17 items, more than 16`。`bot show` 多一行 `labels`（`k=v, k=v`，没有时 `-`），`--json` 的 `labels` 是字符串数组（定义 invalid 时没有这个字段）。标签存在 `yonder-core` 的 `bot::Bot::labels`，不在 `yonder-model` 的 `BotDef` 里（B6 不改 `yonder-model`），所以 `bot ls --json` 也带 `labels`，`BotDef` 的序列化不变。
- 未知字段：`bot check` 报警告，不失败（以后加字段时旧版本还能读）。
- 校验（`crates/yonder-core/src/bot.rs`）：error 是 toml 语法错（带行号）、没有 `bot.toml`、必填字段缺了或为空、字段类型不对、名字格式不对、`name` 和目录名不一致、`kind` 不是 `persistent` / `oneoff`、persistent 没有 `cwd`、`env` 名字不合法、`labels` 不合法；有 error 的定义算 `invalid`，不能用。warning 是未知字段、`env` 重复、`description` 还是 `bot new` 写的占位（`TODO: ` 开头）。
- 读定义永远不会整体失败：一个坏定义只让它自己 `invalid`，不挡别的。`bots/` 下不是目录的、`.` 开头的都不算 bot。
- bot 目录和 `bot.toml` 不能是符号链接：是的话（或 `bot.toml` 不是普通文件）这个 bot 标 `invalid` 并写明原因，不读链接指向的东西，`bot ls` 照样列出它、不挡别的。`bots/` 本身是符号链接时 `bot ls/show/check/new` 都报 `symlink`。`bot new` 的三个文件都是排他创建，那里已经有东西（文件或链接）就报错，不覆盖。
- `cwd` 必须是绝对路径或以 `~/` 开头，否则是 error（`~` 本身、`~user/...`、`work/x` 都不行）。
- `bot new` 只生成文件（`bot.toml`、空的 `SOUL.md` 和 `MEMORY.md`），`SOUL.md`、`MEMORY.md` 由 bot 自己改，Yonder 不改它们的内容；`bot exec` 只在它们不在时建一个空的（排他创建）。bot 目录里别的文件 Yonder 可以写（2026-12-01 定：比如给没有系统提示词参数的 harness 放它会读的规则文件），自己写的要能认出来（像 hc 模板的 `generated-by: yonder` 标记），不覆盖不是自己写的。生成的 `bot.toml` 字段都在顶层，没有表，所以在文件末尾追加一行（如 `cwd = ...`）就是加一个字段；`cwd` 等可选字段以注释给出。不带 `--harness` 时 `harness` 为空，`bot check` 会报 error。
- 同目录的文件（S1）：`SOUL.md`（它是谁：角色、性格、怎么干活、不做什么）、`MEMORY.md`（学到的、要记住的：owner 的偏好、决定和原因、教训、东西在哪；是索引，细节可以放旁边的别的文件）。两个都是 bot 自己的，它随时直接改，不用审批。以前的 `template.md`、`AGENTS.md` 不再读（`bot show` 也不列）。
- bot 是不是在跑看 hc：带 `yonder.bot=<名字>` 标签的活终端。台账不记运行状态（S1 删了 B3 的 `bot_runs` 等表的用法，表留着）。

### 2.6 bot 启动：hc 模板和 `bot exec`（已实现，S1）

代码在 `crates/yonder-core/src/exec.rs`、`crates/yonder-cli/src/bin/yonder/main.rs` 的 `templates`、`bot_exec`。bot 一律由 hc 起：Yonder 给每个本机 bot 写一个 hc 模板，Herdr 里、`hc run <名字>`、手机 app 里起它都走这个模板，起起来的终端里跑 `yonder bot exec <名字>`，由它带上上下文变成 harness。

**`yonder bot templates [<名字>...]`**：

- 位置：`~/.config/herdr-core/templates/<名字>.md`（hc 0.1.22 只读这里，不看 `XDG_CONFIG_HOME`，实测）。目录没有就建。
- 内容只有 frontmatter（hc 把模板正文和 task 拼成第一条消息，上下文不放这里，见下）：

  ```text
  ---
  name: ops
  description: homelab ops
  generated-by: yonder
  command: exec '<这个 yonder 的绝对路径>' bot exec ops
  ---
  ```

  设了 `YONDER_HOME`、`YONDER_KEYCHAIN_SERVICE` 时，`command` 写成 `exec env YONDER_HOME='…' YONDER_KEYCHAIN_SERVICE='…' '<yonder>' bot exec <名字>`（终端里是 hc core 的环境，不是这个 shell 的）。值都按 sh 单引号转义。`description` 里的换行换成空格。
- `generated-by: yonder` 这一行是 Yonder 写的标记（hc 不认识的 frontmatter 键照样能用，实测）。已有的文件有这个标记才覆盖；没有标记、或是符号链接、不是普通文件，就不动，输出 `<名字>: not written: <路径> is not Yonder's (left alone; move it away to let Yonder write one)`，记为没完成。写的时候先写同目录的 `<名字>.md.yonder-new` 再改名。
- 每个 bot 一行：`written` / `updated` / `unchanged`，后面是路径；`machine` 不是 `local` 的输出 `<名字>: skipped, <名字> runs on <机器>: …`（S1 只做本机）；不合法、找不到的输出 `error: <名字>: <原因>`。不给名字时，还把带标记、但已经没有这个本机 bot 的模板删掉（`<名字>: removed <路径>, no such bot here`）。有没写成的，stderr 一行 `templates_incomplete: <名字们>; see the lines above`，退出 1。
- `bot new` 之后要跑一次（`bot new` 的提示里写了）；改了 `description` 也要再跑。

**`yonder bot exec <名字>`**（内部，模板的 `command`；`--help` 里标明）：

1. 读定义，要合法，否则 `bot_invalid`；`machine` 不是 `local` 报 `not_here: <名字> runs on <机器>: Yonder starts bots on this computer only, for now`，退出 1。
2. 按 `env` 逐个从钥匙串取值（`find-generic-password -w`，值在 stdout，不在 argv），缺一个就报 `env_missing: <变量>` 退出 1、不起 harness。
3. 读 `bots/<名字>/SOUL.md`、`MEMORY.md`，不在就排他建一个空的。拼上下文（`exec::context`，英文）：`# You are <名字>`、`description`、一段话说这两个文件是它自己的（给出绝对路径）、随时直接改、不用问谁、下面是启动时的内容、改了下次启动才读到（pi 其实开新会话就重新读，但这句照旧，owner 2026-11-30 定）；oneoff 的 `MEMORY.md` 那行改说它一次只干一件事、不记，值得记的写进回报；persistent 的 `MEMORY.md` 超过 64 KiB（`exec::MEMORY_LIMIT`，按字节，K1）时，这段话后面加一句它有多少 KiB、超了，这次会话先自己瘦身（删过时的、合并重复的、细节挪到旁边的文件、`MEMORY.md` 只当索引）。之后按 harness 分两种（`exec::reads_files`）：
   - pi：然后 `---`、`yonder manual` 的全文、`---`，最后一行 `## SOUL.md`（后面接的是 pi 自己读的 `SOUL.md`，见第 5 步）。不放两个文件的内容。
   - 别的：然后 `## SOUL.md`、`## MEMORY.md` 各放当前内容（空的写 `(empty)`），最后是 `yonder manual` 的全文。

   写到 `<home>/run/<名字>.md`（目录 0700，文件 0600，每次先删再排他创建）。不放任何 env 值。
4. 在 hc 终端里（有 `HC_TERMINAL_ID`）时，`hc label $HC_TERMINAL_ID yonder.bot=<名字> <labels 各项>`。hc 照第 4 节找（`YONDER_HC`、配置的 `hc.bin`、PATH）；都没有、PATH 里也没有 `hc` 时，用装在 `~/.local/bin/hc` 的，再不行 `/opt/homebrew/bin/hc`（`exec::installed_hc`；herdc-ssh 找远端 herdr-core 也是先 PATH 再 `~/.local/bin`）。不问登录 shell：试过 `$SHELL -lic 'command -v hc'`，在真实 hc 终端里 10 秒内没有结果（在自己的进程组里跑的交互 zsh 停在终端上，推测是 SIGTTOU，没细查），测试里没有终端所以测不出来。hc 终端里是 core 的短 PATH（`/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`，实测），没有 hc；daemon 能找到是因为 plist 带了 `YONDER_HC`。失败或不在 hc 终端里只在 stderr 警告（`its terminal is not labelled (…); reminders for it will not find it` / `not in an hc terminal; …`），照样起。
5. 拼 harness 的参数（`exec::harness_argv`）：harness；codex 自动加 `--no-daemon`（`args` 里有就不重复；hc 要求 codex 带它，否则命令跑到 hc 外面）；model（codex `-m`，pi、claude `--model`）；上下文：pi 给四次 `--append-system-prompt`：上下文文件、`SOUL.md`、文字 `## MEMORY.md`、`MEMORY.md`（pi 1.7.0 源码：这个参数可以给多次，是存在的文件就读文件、不是就当文字，几段之间空一行；开新会话时重新读；两个文件第 3 步已经保证在），claude `--append-system-prompt-file <文件>`，codex `-c developer_instructions=<TOML 字符串>`（内容直接放进参数，控制字符写成 `\uXXXX`）；最后是 `args`。别的 harness 不知道怎么给 model 和系统提示词，各警告一行、不传。三家的写法都实测过（见 9.1）。
6. 经登录 shell 跑（`exec::LOGIN_EXEC`：`/bin/sh -c 'exec "${SHELL:-/bin/sh}" -lic '\''exec "$@"'\'' yonder-bot "$@"' yonder-bot <argv…>`，harness 在用户 shell 的 PATH 里找；程序和每个参数都是单独的参数，不拼进脚本），环境加上 env 的值、`YONDER_BOT=<名字>`、有 `memory_id` 时 `NMEM_AGENT_ID`；persistent 切到 `cwd`（`~/` 按 `$HOME` 展开），oneoff 留在终端起来的地方。`exec` 成功就不返回；失败报 `exec_failed`。
- pi 每次开新会话从文件重新读 `SOUL.md`、`MEMORY.md`（微信里的 `/new` 就是这样，2.7），bot 改了不用重启；上下文文件本身（manual、`MEMORY.md` 超限的那句）只在 `bot exec` 时写，所以 64 KiB 的检查还是只在启动时做。文件在会话中途被删掉的话，pi 会把路径当文字放进去（没试）。claude、codex 只在启动时拿到一份：bot 改了，下次启动才生效。上下文太大时 codex 的参数会很长（macOS 一条命令的参数上限约 1 MiB）；`MEMORY.md` 超过 64 KiB 时启动就叫它瘦身（第 3 步，K1）。

**`yonder bot check --live`**：B1 的校验之后再查：在本机（不是本机就报 `not_here` 那句）、persistent 的 `cwd` 是目录、harness 是登录 shell 找得到的程序（一次 `hc exec -- /bin/sh -c '"${SHELL:-/bin/sh}" -lic '\''command -v "$1"'\'' yonder-bot "$1" || exit 11' yonder-bot <harness>`，11 就是找不到）。

**`yonder bot env set <名字> <变量>`**（B3a）：值从 stdin 读（终端里不回显），只能是声明过的 env，写进登录钥匙串（service 默认 `dev.yonder.bots`，`YONDER_KEYCHAIN_SERVICE` 覆盖；账户 `<名字>/<变量>`；值用 `-X` hex 传给 `security`，不在 argv 里明文出现）。只写不读。

S1 删掉的（代码和测试一起删，台账表留着不用）：`bot start/stop/pause/resume/reset/rm/status/session/diagnostics`、运行状态机、`bots.log`、认会话（B7）、`bot sync`（往工作目录推 `AGENTS.md`、拉回 `MEMORY.md`）、`manual-remote.md`、`yonder handoff`（B5）、总管（L1 的 `lead`）。起停、暂停交给 hc 和 Herdr；身份和记忆不再在工作目录和 `~/.yonder` 之间搬，直接就在 `~/.yonder`。

### 2.7 微信（已实现，I1 第一版，2026-11-30）

bot 绑定个人微信，owner 在微信里和它说话。照 Mingle（`earayu/Mingle` 的 `src/channels/wechat/wechat.ts`，MIT；它又照 dsh-im）走腾讯官方的 iLink 机器人服务 `ilinkai.weixin.qq.com`，不是逆向的个人号协议。第一版只做私聊：文字、图片、文件（图片和文件 2026-11-30 加，见下面「图片和文件」）；没转文字的语音、视频只写一句 `[video, not shown here]` 之类；不做群、不做 Telegram / Discord。iLink 只在 `crates/yonder-core/src/wechat.rs` 里调用（HTTPS 用 `ureq` + rustls，2026-11-30 定；图片和文件的加解密用 RustCrypto 的 `aes`、`md-5`，2026-11-30 定），台账在 `links.rs`，daemon 的监听在 `listen.rs`。

- **绑定**（`yonder wechat link <bot>`）：`POST ilink/bot/get_bot_qrcode?bot_type=3`（带本机已绑的 bot 的 token，最多 10 个，同 Mingle：扫码的号已经绑在这台电脑上时服务端回 `binded_redirect`），拿到票据和一个腾讯的网页地址，打印出来、在终端里跑时用浏览器打开（网页画出二维码，见 9.1）；手机微信扫码后长轮询 `get_qrcode_status`：`wait`、`scaned`、`scaned_but_redirect`（以后问它给的地址）、`need_verifycode`（从 stdin 读手机上显示的验证码）、`verify_code_blocked`、`expired`、`binded_redirect`（`already_linked`）、`confirmed`（给 `bot_token`、bot 的 `ilink_bot_id`、扫码人的 `ilink_user_id` 和 `baseurl`）。二维码 8 分钟有效，过了报 `expired`。token 写进登录钥匙串（账户 `<bot>/@wechat`，同 2.6 的写法，不进命令行参数），其余写进台账 `links`；再绑一次覆盖原来的。
- **只认 owner**：扫码的那个账号就是 owner，bot 只收它的消息、只回它；别人的消息丢掉，日志记个数。iLink 不给昵称。
- **收**：daemon 给每个 `linked` 的 bot 开一个线程，长轮询 `ilink/bot/getupdates`（游标 `get_updates_buf`，最多等 35 秒，超时当没有新消息）。一次带回的 owner 的消息和新游标在同一个事务里写进台账，消息写成投递（`(bot, message_id)` 唯一），所以重启、重复返回都不会丢或重投；写完马上叫醒 daemon 投递，不等下一轮。收到后给 owner 显示「正在输入」（`getconfig` 拿票据，再 `sendtyping`；失败不管）。两次轮询至少隔 1 秒；失败了 2 秒后再试，每次翻倍，最多 30 秒，原因变了才写日志。
- **信封**：`[yonder kind=message via=wechat from=owner id=<消息 id> at=<发出时间 UTC>]`，下面是正文（照 2.4 转义）。owner 自己的话，不放 `<payload untrusted>`。
- **命令**（2026-11-30，`crates/yonder-core/src/commands.rs`）：一行、`/` 加一个由 `a-z 0-9 -` 组成的词（`/tmp/x 看看` 不算，是消息）就是命令，记成 `kind=command` 的投递（`firing::COMMAND`，不用迁移），不打成信封，由 daemon 做完、在微信里回 owner。在队列里按顺序、单独处理：前面的消息先发，命令自己一条；bot 没在跑时命令马上回（`/help` 照回，别的回「没在跑」），消息照旧等着。
  - Yonder 自己的，任何 harness：`/help`（列出这个 bot 能用的）、`/status`（hc 的状态、地址、harness，和屏幕上输入框下面那几行：pi 的目录和用量、模型，codex 的模型和目录；还有几条在等）、`/stop`（在干活时 `hc interrupt`，回 hc 说的结果）。
  - 照原样打进终端的（白名单，只在不干活时打，干活时回「先 /stop 或等它做完」）。pi（`hc ls` 的 `agent` 是 `pi`）：`/new`、`/compact [说明]`、`/model <名字>`、`/thinking <档位>`、`/session`、`/reload`。codex：`/new` 和 `/clear` 都打 `/clear`（codex 的 `/new` 在 Git 仓库里会弹「在哪个 worktree」的选择），`/compact`、`/model <名字> [--reasoning=…]`。Claude Code 和别的：只有 Yonder 自己的三条（2026-11-30 定，Claude Code 以后再说）。
  - 其余回「不是这里的命令，/help 列出来」，不打进终端、也不当消息给 bot；不带参数的 `/model`、`/thinking` 回「会弹菜单，带上名字」。参数最长 200 字、一行。
  - 打完之后每 0.3 秒读一次屏幕（`hc read`），取输入框上面新出现的行（pi：倒数第二根横线以上；codex：最后一个 `›` 行以上；打进去的命令本身不算），1.2 秒不再变就是回答（什么都没出现时等 2.5 秒，回 `done`），最多等 8 秒（还在变就加一句「还在进行」）；`/new` 回固定的「new session started」，除非出现了 `■` 或 `Error` 开头的行。屏幕底部出现选择菜单（同一行里有 esc 和 select / confirm）就按一次 Esc 关掉，回「要从菜单里选，微信里用不了，名字对吗」。回答超过 1500 字只留最后的。
  - 状态：命令处理完记 `sent`，`sent_to` 是终端地址（打进去了）或 `owner`（只回了话）；`hc send` 的结果不明时记 `lost`、回「可能打进去了，/status 看看」，不重打。回 owner 失败只写日志，命令不重做。
  - daemon 调 hc 时去掉 `HC_TERMINAL_ID`、`HC_TERMINAL_SOCKET`、`HC_SCOPE`：从 hc 终端里 `hc send` 的文字会被包成 `<hc from="…">…</hc>`，命令就成了一句话（实测：pi 把 `<hc from="t2c">/session</hc>` 当消息回答了）。
  - hc 的 `send --if idle` 要求状态正好是 `idle`，bot 干完一轮是 `done`，所以 daemon 先看 `hc ls` 的 `status`（`working`、`blocked` 算在干活），再不带 `--if` 地打。
- **自动回**（2026-11-30，`crates/yonder-core/src/replies.rs`；照 Multica 的做法，回答由 Yonder 发，不靠 bot 调工具）：bot 在 pi 或 codex 里（`hc ls` 的 `agent`）时，owner 的消息打进终端后记成「等回答」（台账第 10 版，`deliveries.reply = 'waiting'`，`reply_turn` 是 `hc send --json` 回的打进去时的 `turn`）。daemon 每轮、以及有消息在等时每秒看一次：bot 的终端 `turn` 比记下的大、并且不在干活（不是 `working`、`blocked`），这一轮就结束了；然后在 harness 的会话文件里找这条消息（pi：`~/.pi/agent/sessions/*/*.jsonl`；codex：`~/.codex/sessions/<年>/<月>/<日>/*.jsonl`；只看消息打进去前 2 分钟以来改过的，按信封里的 `id` 找行首的信封，正文里的信封已转义，伪造不了），取它那一轮的结尾，发回 owner（`listen::answer`：分段、用 owner 最近一条的 `context_token`）。
  - 一轮的结尾：pi 是 `stopReason` 为 `stop` 的 assistant 消息（`toolUse` 是中途；`error` 是出错，发「<bot> failed: <状态>: <错误信息>」；`aborted` 是被停下），codex 是不在 `commentary` 阶段的 assistant 消息（`final_answer`），或 `turn_aborted` 事件（被停下）。只发这一条的文字，前面的过程不发；没文字发「(<bot> finished without a word)」；超过 8000 字截断，说剩下的在终端里；被停下的不发（`/stop` 自己回过了）。
  - 一轮里进来几条：pi 干活时进来的消息并进同一轮，codex 另起一轮但在会话文件里同样排在结尾前面；所以从一条 owner 的消息到下一个结尾之间进来的都由这个结尾回答，只发一次（实测两家都是这样，9.1）。
  - hc 说结束了但文件里还没有结尾：3 秒内再找，还没有就当没说话；文件里根本找不到这条消息：60 秒后记 `failed`，告诉 owner 回答在终端里。
  - 提醒、别的 agent 的消息、owner 在终端里打的字都不带 owner 的信封，那些轮次的回答不发到微信。别的 harness（Claude Code 等）不等回答，bot 自己用 `wechat send` 回。
  - 回答的状态机（`deliveries.reply`；提醒、命令、别的 harness 的消息是 NULL）：

| 从 | 到 | 条件 |
|---|---|---|
| NULL | `waiting` | owner 的消息打进了 pi / codex 的终端 |
| `waiting` | `answering` | 这一轮结束、找到结尾（或 3 秒后没有结尾），开始发 |
| `answering` | `answered` / `failed` | iLink 收了 / 没收（超时、出错都不重发，`reply_error` 写原因） |
| `waiting` | `stopped` | 这一轮被停下了；不发 |
| `waiting` | `lost` | bot 的终端没了或换了一个（`hc ls` 找到的地址不是打进去的那个）；告诉 owner「<bot> 在回答前停了」 |
| `waiting` | `failed` | hc 说结束了，60 秒后会话文件里还找不到这条消息；告诉 owner |
| `waiting` | `expired` | 12 小时没结果（`replies::ANSWER_LIMIT`）；不发 |
| `answering` | `failed` | daemon 启动时发现（发到一半停了，可能已到，不重发） |

  每次改都带着「从」的状态（`Store::move_answers`），已经往前走了的不会被迟到的结果改回去；daemon 重启后照样从会话文件里找回答（实测，9.1）。hc 没响应时这一轮不动，下一秒再看。
- **回**（`yonder wechat send [--to <bot>] [文字]`，没给文字读 stdin；bot 是 `--to` 或 `$YONDER_BOT`）：`ilink/bot/sendmessage` 发给 owner，带上 owner 最近一条消息的 `context_token`（还没有时不带）；超过 1800 字分段（尽量断在换行）。iLink 不去重，所以超时报 `uncertain`（可能已到，别再发）；断在半路的网络错误也提示可能已到；发了几段后失败会说发出了几段。
- **图片和文件**（2026-11-30，照 Mingle 的写法，没在真微信上试过，见 9.2）：都走腾讯的 CDN `https://novac2c.cdn.weixin.qq.com/c2c/`，每个用自己的 16 字节密钥 AES-128-ECB 加密（PKCS#7 填充）；去 CDN 的请求不带 token。
  - 收：owner 的消息里的图片（type 2，`image_item`）和文件（type 4，`file_item`）在写进台账之前由监听线程下载、解密（`Ilink::fetch`：`c2c/download?encrypted_query_param=…`，或消息给的 CDN 完整地址；只认这个 CDN 的 https 地址，测试时是 `YONDER_ILINK_URL` 的 `c2c/`），存到 `<home>/files/<bot>/<UTC 日期>/`（`crates/yonder-core/src/inbox.rs`；目录 0700、文件 0600，先写 `.part` 再改名）：图片叫 `<消息 id>-<第几个>.<按文件头认的扩展名>`，文件叫 `<消息 id>-<第几个>-<它的名字>`（名字去掉目录、控制字符、`:` 和开头的点，最多 100 字）。正文后面每个一行：`[picture, 85 KB: <路径>]`、`[file "a.pdf", 2.0 MB: <路径>]`，bot 用自己的工具打开；取不到的写原因（`[file "big.iso", not fetched: 200.0 MB, over 100 MB]`、密钥不能用、CDN 出错），消息照样投。密钥：图片的 `aeskey`（32 位十六进制），或 `media.aes_key`（base64，内容是 16 字节或它们的 32 位十六进制）。消息里没有地址的只写一句 `[picture, not shown here]` / `[file "<名字>", not fetched]`。
  - 一个最大 100 MB（`wechat::MAX_FILE`，Mingle 的数，不是 iLink 说的；整个放进内存加解密），消息说的大小超了就不下载；下载最多等 120 秒，这段时间这个 bot 的轮询停着。下载完、写台账之前 daemon 被停的话，下次轮询这条会再来、再下载一遍（同名覆盖）。
  - 留 30 天（`inbox::KEEP_DAYS`）：监听线程开始时和之后每天删掉这个 bot 30 天前的日期目录（按目录名，不看里面）；不是日期的目录不动。中途断掉留下的 `.part` 跟着日期目录一起删。
  - 发（`yonder wechat send [文字] --file <路径>`，可以给多个）：先发文字（分段照旧），再一个一个发文件。每个先在本地检查（是普通文件、不空、不超过 100 MB），有一个不行就什么都不发、报 `bad_file`。扩展名是 .png .jpg .jpeg .gif .webp .bmp（不分大小写）的当图片，别的当文件。每个用新的随机密钥（`/dev/urandom`）加密，`ilink/bot/getuploadurl`（带 token；`media_type` 图片 1、文件 3，原始大小、原始内容的 MD5、加密后大小、十六进制的密钥）拿到上传地址（`upload_full_url` 只认这个 CDN 的 `c2c/upload`，否则拼 `c2c/upload?encrypted_query_param=…&filekey=…`），POST 加密后的内容，CDN 在头 `x-encrypted-param` 里给它的位置（5xx 和网络错误最多试 3 次，4xx 不重试）；然后 `sendmessage` 发一条只有这一项的消息（`image_item` / `file_item`，`media` 里是位置、base64 的十六进制密钥、`encrypt_type 1`），带 `context_token`。上传还没发消息，所以上传超时报 `wechat_unreachable` 而不是 `uncertain`；`sendmessage` 超时照旧 `uncertain`。自动回只发文字：pi、codex 的 bot 要发文件就用 `--file` 不带文字，回答照旧是最后那句话（manual 这么教）。
- **地址**：只用腾讯的地址（https，`weixin.qq.com` / `wechat.com` 及其子域，443 端口），不跟重定向，token 不会发到别处；图片和文件只去 `novac2c.cdn.weixin.qq.com` 的 `/c2c/`，不带 token。`YONDER_ILINK_URL` 只给测试用，只认 `http://127.0.0.1:<端口>/`。
- **绑定的状态机**（`links.state`）：

| 从 | 到 | 条件 |
|---|---|---|
| （没有） | `linked` | `wechat link` 扫码确认 |
| `linked` / `revoked` | `linked` | 再绑一次（游标、context 清空，`linked_at` 换新） |
| `linked` | `revoked` | iLink 回 `-14`（token 不再有效，轮询或 `send` 时），或 daemon 起监听时钥匙串里没有 token |
| 任何 | （没有） | `wechat unlink`（连钥匙串里的 token 一起删） |

  监听线程认的是开始时的 `linked_at`：绑定换了、撤了、删了，它写的东西不落库（`Store::heard`、`revoke` 都按 `linked_at` 比对），下一轮按新的再开；线程意外结束而绑定还在，下一轮重开。daemon 停时线程跟着结束。

## 3. 命令

错误一律在 stderr 打一行「码: 原因; 下一步」，退出非 0。`--help` 是英文；列表命令有 `--json`。stdout 被关掉（`yonder ctl status | head -1`）时后面的输出安静丢掉，命令照常做完、照常退出，不 panic（Y1；只丢管道关了的，别的写失败仍然 panic）。

| 子命令 | 状态 | 说明 |
|---|---|---|
| `yonder remind set` | 已实现 | `--in` / `--at` / `--every`，可加 `--check`、`--for`、`--once`；`--to <bot>` 给谁（没写用 `$YONDER_BOT`，都没有报 `no_bot`），见 2.2 |
| `yonder remind ls` | 已实现 | 列出 `active` 提醒，最近的在前，每行有它的 bot；`--all`、`--json` |
| `yonder remind snooze` | 已实现 | `--by <时长>`，从现在算起 |
| `yonder remind cancel` | 已实现 | → `cancelled` |
| `yonder remind due` | 已实现 | 列出现在到点的提醒，不改任何东西 |
| `yonder daemon` | 已实现 | 后台进程（原 `yonderd`），见第 4 节；`--once` 跑一轮就退出，`--now <UTC>`（要和 `--once` 一起）把这一轮当成指定时间（测试和验收用） |
| `yonder ctl status` | 已实现 | 后台进程是否在跑（`daemon: running, pid N` / `daemon: not running`）、上一轮时间、pending 和 lost 投递数 |
| `yonder ctl service-plist` | 已实现 | 打印跑后台进程的 launchd plist：`ProgramArguments` 是 `[<这个 yonder 的绝对路径>, "daemon"]`（`KeepAlive`，固定短 PATH，不读 shell 配置）；安装由用户自己做 |
| `yonder bot new` | 已实现 | `--kind persistent` 或 `oneoff`（默认 persistent）、`--harness`；生成 bot 目录、带注释的 `bot.toml`、空的 `SOUL.md` 和 `MEMORY.md`；已存在报 `bot_exists`，名字不合法报 `bad_name` |
| `yonder bot ls` | 已实现 | 每个 bot 一行：名字、kind、machine、harness、有哪些文件；坏定义也列出来，标 `invalid` 和第一个 error；`--json` |
| `yonder bot show` | 已实现 | 完整字段（含 `labels`，B6）、目录、文件路径和问题；`--json` 时字段在顶层，另有 `labels`（定义合法时）、`valid`、`dir`、`files`、`problems`；没有这个 bot 报 `not_found` |
| `yonder bot check` | 已实现 | 校验一个或全部定义，逐条一行 `error: <名字>: …` / `warning: <名字>: …`；有 error 退出 1。persistent 的 `MEMORY.md` 超过 64 KiB 是 warning（K1，第 7 节）。`--live` 再查在本机、cwd 在、harness 找得到，见 2.6 |
| `yonder bot templates` | 已实现 | `[<名字>...]`：给每个本机 bot 写 hc 模板，`command` 是 `yonder bot exec <名字>`；不是 Yonder 写的不动，没有了的 bot 的删掉；见 2.6 |
| `yonder manual` | 已实现 | 给 agent 看的 Yonder 用法（英文）：信封和 untrusted payload、`remind` 的例子和归属、别的 agent 经 hc、自己的 `SOUL.md` 和 `MEMORY.md`。唯一来源是 `crates/yonder-cli/src/manual.md`（编进二进制），`bot exec` 拼进上下文末尾的就是它 |
| `yonder bot env set` | 已实现 | 把一个声明过的 env 的值写进登录钥匙串（`-X` hex），从 stdin 读，不回显，只写不读；见 2.6 |
| `yonder bot exec` | 已实现（内部） | hc 模板跑的：给终端打标签、写上下文、从钥匙串取 env、`exec` harness；见 2.6 |
| `yonder wechat link` | 已实现 | `<bot>`：打印并打开二维码网页，扫码确认后 token 进钥匙串；见 2.7 |
| `yonder wechat send` | 已实现 | `[--to <bot>] [文字] [--file <路径>]...`（文字和文件都没给时读 stdin）：以 bot 的身份给 owner 发话、发图片和文件（pi、codex 的回答 daemon 自己发，这个用来主动说、报进度、发文件）；`uncertain` 时别再发 |
| `yonder wechat ls` | 已实现 | 绑了的 bot、状态、owner 最近一次说话；`--json`（不含 owner 的 id、游标和 context） |
| `yonder wechat unlink` | 已实现 | `<bot>`：删绑定和钥匙串里的 token |
| `yonder log` | 已实现 | `[--lines N]`：`yonderd.log` 末尾 N 行（默认 50） |
| `yonder ui snapshot` | 计划（台账页，暂停） | 给 App 台账页的一次性快照，`--json` |
| `yonder ui act` | 计划（台账页，暂停） | App 上的延后、完成、取消、关任务，直接改库并留备注 |

S1 删掉的命令：`task`、`handoff`、`bot sync/start/stop/pause/resume/reset/rm/status/session/diagnostics`，`log --bot`。bot 的起停和排查用 hc 和 Herdr（`hc ls`、`hc read`、`hc interrupt`、`hc kill`）。

## 4. 后台进程（`yonder daemon`，原 yonderd）

已实现（`crates/yonder-core/src/{daemon,firing,check_exec,hc}.rs`，`crates/yonder-cli/src/bin/yonder/daemon_cmd.rs`）。原来是单独的二进制 `yonderd`，Y1 并成 `yonder` 的子命令：两者读写同一个台账，分开升级会版本对不上（`ledger_too_new`）；行为没变。为了不动已经装好的 home，锁和日志的文件名仍是 `yonderd.lock`、`logs/yonderd.log`、`logs/yonderd.out`；下面说的 yonderd 就是 `yonder daemon`。

- **一轮**：每 `daemon.tick_secs` 秒（默认 15）一轮：把到点的提醒推进一步并写投递，开始到点的检查，把每个 bot 的 `pending` 投递各合成一条消息发给它（等得最久的 bot 先发，一个 bot 一轮一条）。错过多次的周期提醒（比如电脑睡过去）只触发一次，下次时间从现在往后算。
- **检查**：同时最多 2 个，在轮次旁边跑，不卡住轮次。用 `/bin/sh -c`，独立进程组，只带白名单环境变量（`PATH HOME USER SHELL LANG TZ TMPDIR`），60 秒超时整组杀掉，输出上限 1 MiB；投递里回显的输出最多 1500 字，先脱敏再截断。
- **找 bot 的终端**：`hc ls --json --label yonder.bot=<名字>` 里第一个活着、并且没回到 shell 的终端（`hc::Hc::find`：`hc ls` 每个终端的 `agent` 是 harness 报的名字，没报就是前台程序名；是 shell 的（Herdr `programs.json` 的 shell 表，去掉路径和登录 shell 的 `-`）不算，没有 `agent` 字段的照旧算），用 `hc send` 写进去；投之前看 `bots/<名字>/bot.toml` 还在不在（`Hc::known`），不在就把等它的都记 `lost`（2.3）。`config.toml` 里以前的 `[lead]`、`[bot]` 两节留着也不报错，直接忽略。一条消息最多 256 KiB 的信封，用空行隔开。每次调用 hc 都有时限（`ls` 15 秒，`send` 120 秒）。
- **hc 的错误怎么算**：hc 退出非 0 时从 stderr 读它的错误 JSON。kind 在 `REFUSED_BEFORE_TYPING`（`not_found`、`machine_unknown`、`invalid_params`、`status_mismatch`）里的算没发出去，留着下轮再发；其他 kind、没有 kind、没有 JSON、被信号杀掉，都算可能送到了，记 `lost`。
- **自动回**：每轮投完之后、以及有 owner 的消息在等回答时每秒（两轮之间的等待里），看 bot 的这一轮结束了没有，结束了就把会话文件里的回答发回微信，见 2.7。
- **命令**：owner 在微信里打的 `/new`、`/stop` 这类命令在投递时做，见 2.7；一轮一个 bot 最多做 10 条，打进终端的那条最多等 8 秒看结果（期间每 50 毫秒看一次停止信号）。
- **微信**：每轮开头按台账的 `links` 起停监听线程（每个 `linked` 的 bot 一个），线程把 owner 的消息写成投递后叫醒主循环，马上投；`--once` 时不开线程，先对每个绑定轮询一次再跑这一轮。见 2.7。
- **本机通知**：`notify.local`（默认开）时到点也用 macOS 通知提示一下。
- **单实例**：状态目录里的 `yonderd.lock`（flock，内容是 pid）；第二个实例报 `already_running: yonder daemon pid N uses <home>` 退出 1。`--once` 也拿这把锁。`yonder ctl status` 查 yonderd 在不在时会短暂拿这把锁的共享锁（微秒级），所以 yonderd 拿锁失败时在 250 毫秒内（`LOCK_PATIENCE`）每 5 毫秒再试一次才算被占（B3b；之前恰好撞上一次查看的 yonderd 会直接报 `already_running`，见 9.1）。
- **停止**：SIGTERM / SIGINT 后不再开始新的触发、检查和发送，2 秒内退出，退出码 0；发到一半的投递下次启动时记 `lost`。
- **日志**：状态目录下 `logs/yonderd.log`。
- **服务**：launchd label `dev.yonder.daemon`（`service.label` 可改），plist 由 `yonder ctl service-plist` 打印，跑的是 `[<yonder 的绝对路径>, "daemon"]`（`current_exe` 解开符号链接后的路径），自己的输出写 `logs/yonderd.out`。

计划：

- 不做：替 bot 起终端、自动拉起（S1 交给 hc 和 Herdr）。
- 之后：Telegram / Discord（第 8 节 I1）。

## 5. 目录

### 5.1 Yonder 的 home

所有东西在一个 home 下：默认 `~/.yonder`，`YONDER_HOME` 覆盖（`crates/yonder-core/src/home.rs`）。没有旧位置，也不读旧的环境变量。

- home 必须是绝对路径：`YONDER_HOME` 是相对路径（或 `HOME` 是相对路径）时，`yonder` 的各个子命令（包括 `yonder daemon`）都报 `bad_home` 并退出非 0，不在当前目录下建任何东西。所以 `ctl service-plist` 写进去的 home 一定是绝对路径，launchd 起的 yonderd 和 yonder 用的是同一个。
- 不存在的 home 由第一个用到它的命令建（台账或 `bot new` 都一样），权限 0700，连同建出来的上级目录；已经存在的 home 不改权限。

| 内容 | 位置 |
|---|---|
| 配置 | `<home>/config.toml`，没有就全用默认值；只有 `[notify] local`、`[hc] bin`、`[daemon] tick_secs`、`[service] label` 四项，不认识的节和键忽略（S1 删了从没用过的 `state_file`、`startup_guards`、`workers`、`notify.ntfy`、`backup`、`privacy`）；示例见 `crates/yonder-core/config.example.toml` |
| 台账 | `<home>/ledger.db` |
| 后台进程的锁和日志 | `<home>/yonderd.lock`、`<home>/logs/yonderd.log`、launchd 收的输出 `<home>/logs/yonderd.out`（Y1 并进 `yonder daemon` 后文件名没改） |
| bot 定义、`SOUL.md`、`MEMORY.md` | `<home>/bots/<名字>/` |
| bot 起来时的上下文 | `<home>/run/<名字>.md`（`bot exec` 每次重写，0600） |
| 微信的 token | 登录钥匙串，service `dev.yonder.bots`，账户 `<名字>/@wechat`；绑定的其余信息（bot 的 id、owner、地址、游标、最近的 context）在台账 `links` |
| bot 的 hc 模板 | `~/.config/herdr-core/templates/<名字>.md`（`bot templates`，不在 home 里：hc 只读那里） |
| hc | 配置的 `hc.bin`，没有就从 PATH 找；`YONDER_HC` 优先 |

`yonder ctl service-plist` 生成的 plist 把 `HOME`，以及设了的 `YONDER_HOME`、`YONDER_HC` 原样带给 `yonder daemon`，所以后台进程和打印 plist 的 `yonder` 用同一个 home。

```text
~/.yonder/
├── config.toml
├── ledger.db
├── yonderd.lock
├── logs/
├── run/
│   └── trainer.md         # bot exec 写的上下文
└── bots/
    └── trainer/
        ├── bot.toml
        ├── SOUL.md        # bot 自己改
        └── MEMORY.md      # bot 自己改；home 可以放进 git 留历史（Yonder 不跑 git）
```

bot 的工作目录是 `bot.toml` 里的 `cwd`：Yonder 不往里写任何东西。

### 5.2 仓库

```text
Cargo.toml          # 根 workspace，members = crates/*，不含 app/
crates/
  herdc-*           # 手机 app 用的连接、终端、引擎、测试工具
  yonder-model      # 共享类型和信封，只依赖 serde、serde_json
  yonder-core       # 存储、配置、提醒、检查、投递、hc 调用、bot 定义和 bot exec、微信
  yonder-cli        # 一个二进制 yonder（src/bin/yonder/），后台进程是它的 yonder daemon
app/                # NSH app（独立 workspace），Android
docs/spec.md        # 本文
docs/DESIGN.md      # 手机 app 的界面和交互
scripts/check.sh    # clippy 和全部测试
scripts/privacy.py  # 提交、推送前查个人信息（AGENTS.md「公开仓库」）
.github/workflows/  # CI：macOS 上跑 scripts/check.sh（测试要用钥匙串）
```

`app/` 和 `crates/herdc-*` 不能依赖 `yonder-core`、`yonder-cli`（S1 起 app 也不用 `yonder-model` 了）。

## 6. App

NSH 0.4 app（`app/`，纯 Rust，`nsh.json` 的 `root` 是 `App`），只出 Android 包（S1，2026-11-29 定：桌面直接用 Herdr）。S1 删掉的：macOS 版和 `app/macos.sh`、桌面窗口（U1 名册、U2 bot 主区和终端三级、U3 时间线、U4 右栏）、「这台 Mac」本机直连（D2a，`crates/herdc-ssh/src/local.rs`）、总管页签（L1，按 bot.toml 的 `lead`；2026-11-29 以「首页对话」加回，见下）、bot 页（B4）、app 对 `yonder-model` 的依赖（`yonder_model::bots` 一起删了）。它们的说明见 git 历史（S1 之前的本文）。`docs/DESIGN.md` 的主 Agent 页签、Bots 页 S1 后删了，「主 Agent」一节改写成对话页（冲突时以本文为准）。

- 打包：`app/apk.sh`（不带 `--debug` 用正式签名，签名不可用就停；`--debug` 用调试签名）；`--check` 只编译。
- 密钥：Android Keystore；Android 12 以前用 app 自己 `no_backup` 目录里的密钥。加密失败就报错，任何构建都不退回明文。headless 测试用 `test-vault` feature：密钥是测试进程内存里的随机数，存的照样是密文；release 构建带这个 feature 编译不过。
- 时区 `localtime_r`；按键栏默认显示；语言「跟随系统」看 `locale()`。
- 打包时 `--remap-path-prefix` 去掉家目录路径。Android 不加 Java（打包出来的 APK 不能带自定义 Java）。
- 首页页签：Agents、Spaces；设置了首页对话时前面多一个，名字是那个 bot（见下）。第一次打开一台电脑在首页对话（没设置在 Agents）；重开上次那台时在它的工作区（`live::switch_connection`）。

**首页对话**（2026-11-29 加，`app/src/lead.rs`；取代 S1 删掉的 L1 总管页签）：

- 选哪个：设置 → 通用 →「首页对话」，每台电脑一个（`prefs` 的 `leads`，按电脑 id；编辑连接换 id 时跟着 `Prefs::carry` 走，忘记电脑时删）。可选的是正在跑、终端带 `yonder.bot` 标签的 bot（`yonder bot exec` 打的），加上已经选着的那个；还有「无」。按标签认，所以 bot 换会话、换终端号以后还是它。Yonder 本身不知道这个选择（没有 `lead` 字段，daemon 不管）。0.1.0 在同一个 `leads` 键下按终端存过「主 agent」（`address`、`space`…），新版读进来是没有名字的 lead，首页会多一个空页签、写「没在跑」；读设置时丢掉没有 bot 名的（`prefs::loaded`）。
- 页签：首页第一个，名字是 bot 名，角标是它「在问」（红）或「说完没看」（done）。内容：它派出去的子 agent 一排（点了和 Agents 列表一样打开），下面是和它的对话（能读成对话时；否则是它的终端），页头右边「终端 / 对话」切换（和对话页同一个开关）。在这个页签、上面没盖别的页时 `set_looking` 是它的终端。
- 「它在跑」：带这个标签、没结束的终端里，engine 认出的程序（记录的 `program`，`herdc_model::programs::of`：agent 报了自己是什么（7501 的 `app`）就是它，否则看前台程序）不是 shell；harness 退出回到 shell 的终端不算。几个都在跑时先取能读成对话的。状态和 Agents 列表一样（`agents::status_of`，`error` 算在问）。
- 不在跑：写「{名字} 没在跑」。手机见过它在跑时记下它的命令（终端 argv 去掉 tab 外面包的 shell，`herdc_model::programs::unwrapped`，和认程序图标用的是同一条规则：Herdr 的 `zsh -lic '"$@"; exec "$0" -li' zsh …` 和本 app 的 `shell::launch`（`sh -c <脚本> sh …`）都在 argv[4..]）和所在 space（`herdr.space` 标签），给一个「起 {名字}」按钮：在那个 space 里 `tab.new` 跑这条命令，等于在 Herdr 里点那个 space 的「+」再选它；那个 space 关了（它是最后一个 tab）就不指定 space，在当前 space 开（一个都没有就新建）；失败的提示和别的命令一样（`Live::run`）。没见过就只写「先在电脑上起它一次……」。手机自己的程序表不读电脑的 `programs.json`，所以不是照 Herdr 的「+」菜单起。

**对话页**（S1，`app/src/agents.rs` 的 `talk_page`，`Route::Talk(<终端地址>)`）：

- 入口：Agents 列表里点一个 agent，它的终端能读成对话（`chat::readable_record`：pi、Claude Code、codex，见下面 C1）就推出对话页；别的照旧在工作区里切到它的窗格。工作区抽屉里的 Agents（`inline`）照旧切窗格。「等你处理」的通知点进去也一样：能读成对话的打开对话页（先回到首页再推），别的去工作区。
- 页头：终端的名字（core 记录的 `name`、`template`、程序名，没有就地址）；右边一个文字按钮「终端」/「对话」在两者之间切换（`chat::Talking`，全局，默认对话；终端是 `terminal::talk`，下面照样有写给它的输入框）。
- 看的是它：在对话页时 `engine.set_looking` 只有这个终端。对话只在没有别的页盖着它时读会话文件、画「在干活 / 在问」那一行（`chat::chat` 记下自己所在的页面深度，`nav::routes()` 比它深就是被盖着；以前对话只在首页，判断的是 routes 为空）。

**C1：Claude Code、codex 读成对话**（已实现，`crates/herdc-engine/src/tools/transcript.rs`、`app/src/chat.rs`）：

- 谁的会话：`transcript::Harness`（Pi / Claude / Codex），由终端记录的 `report.app`（`claude-code`）或 `program.key`（`pi`、`claude`、`codex`）定（`chat::harness_of`）；能定出来就能读成对话（`readable`、`readable_record`）。终端里换了 harness 就从头读新的会话。
- 找文件（`transcript::find(there, harness, label, cwd)`，在 agent 那台机器上跑一段 sh）：标签 `alma.session` 是 `<harness>:id:<id>` 时按 id 找，标了但还没写出文件就当没有（不拿最新的顶替）；别的 harness 的标签当没标。`cwd` 是 engine 给终端记录加的 `folder`（`state::normalize`：前台程序的目录 `foreground.cwd`，没有或是空的才用终端起的目录；engine 读 git 信息、给终端建 space 时，app 的搜索（按目录也能搜到）也都用它）：Herdr「+」起 bot 时 tab 起在 space 的目录，`yonder bot exec` 再进 bot 自己的目录，以前拿 space 的目录去找，读到的是那里的旧会话（实测：主 agent 的终端起在旧仓库目录，pi 跑在 bot 目录，手机显示几天前的对话）。没标签时按「第几轮 + 目录」决定要不要重找（`chat::Sought`）。都没有时：Pi 照旧；Claude Code 取 `~/.claude/projects/<cwd 里非字母数字都换成 ->/` 下最新的 `.jsonl`；codex 取 `~/.codex/sessions` 下两天内改过、第一行 `"cwd":"<cwd>"` 对得上的最新 `rollout-*.jsonl`。
- Claude Code 的文件：一行一个条目，按 `uuid` / `parentUuid` 串成链，和 Pi 一样从最后一条往回找当前分支；一个回答的每块（文字、工具调用）各是一条；没有 `uuid` 的行（发给 API 的请求、设置、快照）、子 agent 的（`isSidechain`）、它自己加的（`isMeta`、压缩后的摘要 `isCompactSummary`）、包着的命令输出和通知（`<local-command-stdout>`、`<system-reminder>`、`<task-notification>` 等）都不显示。压缩边界 `compact_boundary` 的 `parentUuid` 是空的，接着它的 `logicalParentUuid` 往回找，显示成「已压缩」。`[Request interrupted by user…]` 是「已停止」，`isApiErrorMessage` 是失败。打的命令（`<command-name>`）显示成打的样子。工具名 `Bash`、`Read`、`Write`、`Edit`、`MultiEdit` 当成 Pi 的小写名，`file_path`、`old_string`、`new_string` 当成 Pi 的 `path`、`oldText`、`newText`；一条里给回好几个结果。
- codex 的文件：一行一条记录，没有链，按行序；显示 `response_item` 里的消息、工具调用和结果。codex 加进用户轮的环境说明（`<environment_context>`、`# AGENTS.md`、`<permissions` 等）和 developer 消息不显示，推理不显示。`exec` 工具跑的脚本里是一条 `tools.exec_command({cmd:"…"})` 时显示成这条命令（`bash`），结果取 JSON 里的 `output`，`exit_code` 非 0 算失败；`shell` / `exec_command` 的参数数组 `["bash","-lc","…"]` 显示成那行命令；`apply_patch` 显示成 `patch` + 文件名。`event_msg` 只认 `turn_aborted`（已停止）和 `error`（失败），`compacted` 是已压缩。
- 发消息、附图、叫停和 Pi 一样（core 的 `terminal.send`、`terminal.put`、`terminal.interrupt`）；`<hc from>` 是「来自 {名字}」的卡片；投递信封按原文显示成一条你说的话（桌面版把它画成事件卡片，S1 随桌面版删了）。只有 Pi 有的：改一条发过的消息（回到它之前，`rewind`，别的 harness 点「编辑」提示「只有 Pi 的消息能在这里改；请重新发一条。」）、`/` 命令补全（输入框占位字也去掉「/ 用命令」）、状态栏（只读 Pi 的屏幕）、干活时「在干活」下面的屏幕摘录（下一条）。找不到文件时写「没找到它的会话文件。」和「看终端」按钮。
- 干活时的进度（2026-11-30）：pi 一条消息写完才进会话文件，模型在想、在写回复、命令在跑时文件里没有东西，对话页以前只有「在干活 · 计时」和最后一个没出结果的工具，终端页却看得到。现在读状态栏时（同一次 `transcript::screen`，干活时每 2 秒；状态栏和这几行一起放在 `chat::PiScreen` 里）也取 Pi 屏幕上输入框上面的最后 8 行（行数是 app 的 `chat::GOING`）（`transcript::going`：最后一条纯 `────` 是输入框的下边，它上面最近一条以 `─` 开头的是上边，再往上跳过空行。实测：Pi 干活时输入框的上边就是 `── ⠼ Working ──`，只有下边是纯横线；第一版照空闲时两条纯横线写的，真机上一行都取不到，128 没显示，129 改了），画在「在干活」下面（`chat::shown_going`，`id:going`，等宽小字、左边一条竖线，宽于手机的行最多折两行）；不在干活就不取、不画。只做 Pi（别的 harness 的屏幕不读）。

## 7. 记忆与演化

- 每个 bot 的身份和记忆就是 `~/.yonder/bots/<名字>/` 里的 `SOUL.md` 和 `MEMORY.md`（S1）。起来时 `bot exec` 把两个文件的当前内容和绝对路径放进系统提示词（2.6）；bot 运行中随时直接改，不用审批，下次启动生效。Yonder 不替它写、不覆盖、不整理。
- 一次性 bot（`kind = "oneoff"`）不写记忆；上下文里叫它把值得记的写进回报。
- 历史：home 可以由用户放进 git，Yonder 不跑 git。
- 不做：每天自动整理（2026-11-28 再次确认）、记忆搜索（没有 `yonder memory search`）、改动审批（2026-11-29 定）。`MEMORY.md` 超过 64 KiB 时（K1）：启动时上下文里叫它先自己瘦身，`bot check` 给一条 warning（`MEMORY.md is <n> KiB, over 64 KiB; it is asked to trim it at its next start`，不算错、不挡启动）；只提醒，Yonder 不删改。不投信封：大小只在启动时要紧（那时才整个进系统提示词），启动时说就够了，不用在台账里记「提醒过没有」，也不往可能已经回到 shell 的终端里敲字。
- Nowledge 只作为可选身份：`bot.toml` 有 `memory_id` 时，起 bot 时带上 `NMEM_AGENT_ID=<memory_id>`，别的不接。Yonder 不依赖 Nowledge，没有它一切照常。

## 8. 里程碑

| 包 | 内容 | 状态 |
|---|---|---|
| M1a | `yonder remind`（含带检查的提醒）、`ledger.db`（`yonder task` S1 删了） | 已完成 |
| M1b | `yonderd`：到点投递、检查、投递状态机、`ctl status`、`ctl service-plist` | 已完成 |
| S0 | 本文和仓库根 `AGENTS.md` | 已完成 |
| B1 | bot 定义格式、`bot new/ls/show/check`、`~/.yonder` 目录 | 已完成 |
| B2/B3a | `yonder manual`、`bot env set`、`bot check --live`（同期的 `bot sync`、起停 S1 删了） | 已完成 |
| Y1 | `yonderd` 并进 `yonder`，成为 `yonder daemon`；plist 跑 `[yonder, daemon]`；`ctl status` 写 `daemon:`；锁和日志文件名不变 | 已完成 |
| B6 | `bot.toml` 的 `labels`：起终端时一并打上，`bot show` 显示，`bot new` 给注释示例 | 已完成 |

S1 删掉的包：D1（桌面版）、B3b（暂停 / 重置 / 删除 / 诊断）、B4（app 的 bot 页）、B5（交接）、B7（认会话）、D2a（桌面本机直连）、U1–U4（桌面三栏）、L1（总管），说明见 git 历史（S1 之前的本文）。

2026-11-28 按「Grok Bot 形态」排的 C1、L1 做完了（C1：Claude Code、codex 的会话读成对话，见 6 节；L1：总管是一个 bot，S1 删掉）。2026-11-29 改按 1.1 的需求重排（顺序即优先级）：

| 包 | 内容 | 状态 |
|---|---|---|
| S1 | 收窄到 herdr 之上：删掉任务、交接、总管、bot 起停 / 暂停 / 重置 / 删除 / 状态 / 会话 / 诊断、`bot sync` 和工作目录里的 `AGENTS.md`；提醒属于 bot、各投各的终端（迁移第 8 步）；每个 bot 有 `SOUL.md`、`MEMORY.md`，由 `yonder bot templates` 写的 hc 模板起，`bot exec` 把它们放进 pi / Claude Code / codex 的系统提示词、给终端打 `yonder.bot` 标签；第一版只做本机 bot；app 跟着清理：只出 Android，桌面版、D2a、总管页签、bot 页删掉，对话页从 Agents 列表进（见 6 节） | 已完成 |
| K1 | `MEMORY.md` 超过 64 KiB 时启动就叫它瘦身、`bot check` 警告（只提醒，不整理；原计划投信封，改成启动时说，理由见第 7 节）。原计划的「会话太长或续不上时换新会话」作废：S1 每次启动都是新会话，会话内太长是 harness 自己压缩 | 已实现 |
| I1 | 个人助理接聊天软件：长轮询只往外连、只收 owner 的账号、token 进钥匙串；收到的投进它的终端，它用一条命令回消息。第一版个人微信、私聊（2.7）；Telegram、Discord 之后 | 第一版已实现，真机收发通了（2026-11-30）；微信里的命令、自动回、图片和文件（2.7）已实现 |
| G1 | 多个 bot 编成组、互相配置沟通；远端 bot 回报要经本机中转（hc 只让远端终端发回启动它的那个，见 9.1）；来回失控时叫停 | 计划，不是最高优先级 |
| R2 | 远端机器上的 bot：`SOUL.md` / `MEMORY.md` 怎么带过去、改了怎么回写（`HC_TERMINAL_ID` 能把远端终端的 parent 设成本机终端，见 9.1） | 计划 |

不做：桌面客户端（桌面用 Herdr）、Herdr 桌面 mod（2026-11-29 定，先不做）、台账页、桌面管理页、记忆每天自动整理、改动审批。

## 9. 已实测与待验证

### 9.1 已实测

- S1 删掉的功能（任务、交接、总管、bot 起停 / 暂停 / 重置 / 删除 / 状态 / 会话 / 诊断、认会话、`bot sync`、桌面版、D2a、bot 页）的实测和待验证 S1 后从本节删了，见 git 历史（S1 之前的本文）。
- S1：`exec::tests`（`each_harness_gets_its_context_its_own_way`、`the_context_says_who_it_is_and_where_its_files_are`、`templates_run_bot_exec_and_are_known_by_their_mark`、`cwds_are_a_persistent_bots_own`、`the_login_shell_gets_each_argument_whole`、`a_memory_over_the_limit_is_to_be_trimmed`）；`bot::tests::a_memory_over_the_limit_is_warned_of`（K1）；`daemon::tests::each_bot_gets_its_own_and_none_waits_for_a_bot_gone`、`firing::tests::deliveries_go_once`（各 bot 的、bot 没了记 lost、没有归属的只本机通知）、`store::tests::what_waited_for_the_lead_is_lost_at_version_8`、`hc::tests::runs_the_program_it_is_given`（按 `yonder.bot=<名字>` 找、`hc label`）；`crates/yonder-cli/tests/cli.rs` 的 `yonderd_delivers_each_to_its_bot`、`bots_get_hc_templates_that_run_bot_exec`、`bot_exec_gives_the_harness_its_context`（假 pi 收到 `--model`、`--append-system-prompt <home>/run/ops.md`、`YONDER_BOT`、cwd；假 hc 收到 `label t5 yonder.bot=ops where=homelab`；上下文文件 0600）、`env_values_go_from_the_keychain_to_the_bot_only`、`harnesses_are_found_by_the_login_shell`、`bot_exec_finds_hc_where_it_is_installed`（PATH 里没有 hc、没有 `YONDER_HC`，hc 在 `~/.local/bin`；不修时报 `cannot run hc`，和本机真实终端里一样）。app（S1）：`app/tests/app.rs` 的 `a_pi_agent_is_talked_to_as_a_conversation`（原来的总管 Pi 测试改成从 Agents 列表点进对话页，另加切到终端再切回；通知点进去回到对话页）、`a_claude_code_agent_is_talked_to_as_a_conversation`（原来桌面版的 Claude Code bot 测试改到手机的对话页），`a_pi_agent_is_talked_to_as_a_conversation` 加了假 pi 干活时先在屏幕上写一行、5 秒后才写进会话文件：那行字先出现在 `id:going` 里，回复出现后它消失；`transcript::tests::pi_s_turn_going_on_is_the_last_lines_above_its_field`；状态栏被截短时沿用上次的模型：`transcript::tests::pi_s_status_line_says_its_context_model_and_thinking`（加了窄屏的一行，照真实截断的屏幕）、`chat::tests::a_model_cut_off_pi_s_narrow_screen_is_kept_as_it_was`（2026-11-30；pi 的 `footer.js`：模型前至少两个空格，放不下时截短右边、留两个）；`an_agent_is_read_from_the_folder_it_runs_in`（没标会话的假 pi 起在家目录、`cd` 进子目录再跑，家目录那份更早的会话不显示，发一句后回复出现；修之前这条失败）和 `state::tests::a_terminal_s_folder_is_its_program_s_else_where_it_started`（engine 的 `folder`；`search::tests` 也改成按 `folder` 搜，不按起的目录），`notes::tests::only_what_matters_comes_over_the_page`（「只提醒要紧的」不再有总管那一条：只剩在等人的）。
- S1 真实冒烟（2026-11-29，本机，pi 交互模式 + 自部署的 27B 本地模型）：`hc run -- <yonder> bot exec <一次性 bot>` 起来后，pi 启动画面的 `[Context]` 列出 `<home>/run/<名字>.md`；终端打上了 `yonder.bot=<名字>`（先修了上面 hc 找不到的问题）；不用工具问它，答对自己的名字和 `SOUL.md`、`MEMORY.md` 的绝对路径；它在自己终端里 `yonder remind set … --in 1m`，提醒自动归它（`YONDER_BOT`），到点 daemon 按标签投回它的终端（`sent … to <名字> at <地址>`），它认出了信封；它往自己的 `MEMORY.md` 写一行，重启后新会话不用工具就答出写的内容。试完删掉了测试建的文件。codex 0.172 交互模式（临时建的持久 bot，`args` 带 `--dangerously-bypass-approvals-and-sandbox`）同样三项都过：`-c developer_instructions=` 读到了，不用工具答对名字和两个路径，自己设的提醒不带 `--to` 归它、投回它的终端，它往 `MEMORY.md` 写的一行重启后答得出。Claude Code 的交互模式没试（定了不测）。
- 读完了再读（2026-11-30）：hc 0.1.22 的 `file.read` 在 offset 超过文件行数时报 `invalid_params`（实测 `hc file read <f> --offset 78`：`offset 78: the file has 77 lines`），不是给空。以前 `transcript::read` 读完以后下一轮从「读过的 + 1」读，没有新行时每轮都报错、扔掉文件路径、再在电脑上找一次会话文件（131 加的日志在真机上每 20 秒记一条）；有新行时又好了，所以只是白做，不卡。现在从读过的最后一行读、把那行扔掉；连那行都没有（文件重写得更短）就问一次行数，交给调用方按「变短了，从头读」处理。`crates/herdc-engine/tests/tools.rs` 的 `a_pi_session_is_found_by_its_label_or_folder_and_read_as_it_grows` 加了「没有新行：空，不报错」和「比读过的短：给出行数」（修之前第一条报的就是这个错）。
- 微信真机（2026-11-30）：owner 在本机终端跑 `yonder wechat link <主 agent>`、手机微信扫码确认（没出验证码），`confirmed` 给的 `baseurl` 就是 `https://ilinkai.weixin.qq.com/`；daemon 2 秒后开始监听。owner 发的消息 1 秒内投进它的终端，每条只投一次；真实的消息 id 是 19 位数字，消息带 `context_token`。`yonder wechat send --to <主 agent>` 发出去 iLink 没报错，owner 收到了。主 agent 换新会话（启动上下文里有新的 manual）后，自己用 `yonder wechat send` 回了 owner 的两条（「你是谁？」「你有哪些记忆？」）。装之前的 pi 会话收到 owner 发的 `/new` 时只当成了一句话（因此有了 2.7 的命令）。
- 微信里的命令（2026-11-30）：
  - 真 pi 1.7.0（临时终端，测完删了它和它的会话）：用 hc 打 `/session` 出统计、`/thinking low` 出 `Thinking level: low`、`/new` 出 `✓ New session started`，都不起新的一轮；不带参数的 `/model` 和对不上的 `/model nonexistent-xyz` 都弹选择器（底下一行 `Enter to select · Ctrl+S to set as default · Escape/Ctrl+C to cancel`），`hc keys <t> esc` 关掉。在 pi 自己的源码（`interactive-mode.js` 的 `setupEditorSubmitHandler`）里命令先于「在干活」判断，所以干活时打 `/new` 会直接清掉，daemon 因此只在不干活时打。
  - 真 codex 0.172.0（临时终端，不在 Git 仓库里，起来时先停在 hooks 审查，按 Esc 跳过；测完删了它的会话文件）：`/status` 出一张状态卡；`/model nonexistent-xyz` 出 `■ Model 'nonexistent-xyz' is unavailable. …`；`/model gpt-6.2-sol` 出 `• Model changed to gpt-6.2-sol low for this session only`（不写档位就是 low）；不带参数的 `/model` 弹 `enter select · esc back` 的选择；`/compact` 出 `Compacting context (1s • esc to interrupt)` 再 `• Context compacted · 4s`，它在进行时打 `/clear` 出 `■ '/clear' is disabled while a task is in progress.`；空闲时 `/clear` 清屏开新会话（模型回到配置的档位）；`/bogus` 出 `Unrecognized command` 并且留在输入框里。命令和 `/new` 弹 worktree 选择的说法来自 `rust-v0.172.0` 源码（`slash_command.rs`、`chatwidget/worktree_picker.rs`）。
  - 真微信、真主 agent（pi，2026-11-30）：owner 发 `/new`，daemon 原样打进终端，屏幕出 `✓ New session started`、用量回到 0%，9 秒后回「/new: new session started」（多半是 `hc send` 打字前等屏幕安静）；接着发「你是谁？」作为消息投进新会话，主 agent 照它的 `SOUL.md` 答了、自己用 `yonder wechat send` 回，所以 `/new` 之后上下文还在。当时 pi 读的是 `bot exec` 写好的整份 `run/<名字>.md`，之后改的 `SOUL.md`、`MEMORY.md` 进不去；所以改成 pi 直接读这两个文件（第 3、5 步）。`/status`、`/help` 1 秒内回了，没打进终端。
  - pi 直接读 `SOUL.md`、`MEMORY.md`（2026-11-30，本机真 pi 1.7.0，临时 Yonder home 里的临时 bot，测完删了终端、会话和 home）：启动画面的 `[Context]` 列出 `run/<名字>.md`、`SOUL.md`、`MEMORY.md` 三个文件；不用工具问，答对 `SOUL.md` 里的暗号和 `MEMORY.md` 里的一条。它还在跑时改两个文件（换暗号、加一条），`/new` 后再问，答的是新的；再往 `MEMORY.md` 加一条，`/reload` 后不开新会话，也答新的。
  - 自动回（2026-11-30，本机真 pi 1.7.0 和真 codex 0.172.0，临时 Yonder home、本机 127.0.0.1 上的假 iLink 代替微信，临时 daemon；测完删了终端、会话文件、钥匙串里的测试 token 和 home）：
    - pi 一问一答：回了「5」，带这条消息的 `context_token`；模型 28 秒才写出来，写进会话文件的同一秒发出。codex：中途的 `commentary`（「I’ll list…」）没发，只发了 `final_answer`，结尾后 1 秒内。
    - 干活时又来一条：pi 把第二条并进同一轮（工具结果之后、结尾之前），codex 另起一轮但会话文件里也排在结尾前；两家都只发了一条回答，同时答了两条消息，两条都记 `answered`。
    - `/stop`：pi 写 `stopReason: aborted`，codex 写 `turn_aborted` 事件；都只回了「/stop: stopped」，被停的消息记 `stopped`。（codex 起先被当成没说话、另回了一句，加了 `turn_aborted` 才对。）
    - daemon 在 bot 干活时被停掉、半小时后才起来（期间模型返回 429 限流）：这条一直是 `waiting`，pi 那一轮以 `error` 结束后，新起的 daemon 发了「nova failed: 429 …」（之后把原始 JSON 改成只留状态和 `message`）。
  - 测试：`replies::tests`（认信封、pi 和 codex 的结尾、并进一轮的、出错和停下、截断、按目录和修改时间找文件、`/new` 前的旧文件）、`daemon::tests::the_owner_s_message_is_answered_when_its_turn_is_over`（这一轮没完不发、文件里还没结尾不发、只发一次、停下不发、终端换了记 `lost` 并告诉、12 小时 `expired`、别的 harness 不等）；新台账直接建到第 10 版（`store::tests::opens_in_wal_mode`），第 8 版的迁过来（`deliveries_say_their_bot_at_version_9` 一路迁到最新）。
  - 测试：`commands::tests`（认命令、各 harness 的白名单、按真实屏幕截下来的几段取回答、认菜单、`/status`）、`daemon::tests::commands_are_done_in_their_place_and_answered`（没在跑时命令马上回而消息等着、按顺序单独做、干活时只做 Yonder 自己的、弹菜单按 Esc）、`crates/yonder-cli/tests/cli.rs` 的 `wechat_commands_are_done_and_answered`（假 iLink 到假 hc：`/new` 原样打进去、`/status` 和 `/bogus` 不打、`/tmp/x 看看` 是消息、三条回答回到微信）。
- 微信的图片和文件，真微信收图（2026-12-01，真主 agent，pi）：owner 从手机发一张截图，iLink 给的是 type 2 的 `image_item`，带 `media.encrypt_query_param` 和能用的密钥；监听线程 1 秒内从 CDN 取到、解密，存成 `files/<bot>/2026-12-01/<19 位消息 id>-1.jpg`（341 KB，JPEG 1440×1145，`file` 和 `sips` 都认得；目录 0700、文件 0600），信封里只有一行 `[picture, 341 KB: <路径>]`。主 agent 用 pi 的 `read` 读成图片、说对了截图里的内容；那一轮的结尾 19 秒后由自动回发回微信（`reply = answered`），这也是自动回第一次在真微信上走通。
- 微信的图片和文件（2026-11-30，只在测试里）：`wechat::tests::pictures_and_files_are_kept_to_fetch`（两种密钥写法、坏密钥、只认 CDN 的地址）、`files_are_sealed_with_their_key`（AES-128 对上 FIPS-197 附录 C.1 的向量、填充、坏的拒绝、MD5 `abc`）、`uploads_go_to_the_cdn_only`；`inbox::tests`（命名去掉 `../` 和开头的点、0600/0700、30 天删）；`crates/yonder-cli/tests/cli.rs` 的 `a_bot_linked_to_wechat_hears_its_owner_and_answers` 加了：假 iLink 兼当 CDN，owner 发一张图、一个叫 `../报告.txt` 的文件、一个 200 MB 的，前两个解密后存进 `files/<bot>/<日期>/`、内容对、权限对，信封里写着路径，大的只写原因，下载不带 token；`wechat send 文字 --file 图 --file 文件` 先发文字再发两个，各用不同的密钥，CDN 收到的解密回去就是原文件，`getuploadurl` 带 token、上传不带；有一个文件不存在时什么都不发。
- 微信的二维码（2026-11-30）：`POST https://ilinkai.weixin.qq.com/ilink/bot/get_bot_qrcode?bot_type=3`（头 `iLink-App-Id: bot`、`iLink-App-ClientVersion: 132102`，体 `{"local_token_list":[]}`）回 `ret 0`、`qrcode` 和 `qrcode_img_content`（`https://liteapp.weixin.qq.com/q/…?qrcode=…&bot_type=3`）；这个地址是靠 JS 画的网页，用电脑上的 Chrome（headless 截图）打开显示「请使用「微信」扫码打开」和二维码，所以 `wechat link` 打开它就行，不用自己画。扫码以后没试（见 9.2）。协议的其余部分（状态、收发、`-14`）来自 Mingle 的代码，Mingle 自己也只实测到出码。整条流程对着测试里的假 iLink（回环 HTTP）测过：`crates/yonder-cli/tests/cli.rs` 的 `a_bot_linked_to_wechat_hears_its_owner_and_answers`（绑定、只投 owner 的、只投一次、游标往下走、正在输入、带 context 回、分段、`-14` 撤销、token 不进日志、解绑删钥匙串）、`the_daemon_delivers_what_wechat_brings_at_once`（常驻 daemon 不等下一轮就投、轮询至少隔 1 秒、SIGTERM 2 秒内停）；`links::tests`、`wechat::tests`、`store::tests::deliveries_say_their_bot_at_version_9`。
- 回到 shell 的 bot 终端不投递（2026-11-30）：带 `yonder.bot=<名字>` 的终端里 harness 退出、前台回到 shell 时（以前在 `zsh -l` 里敲命令起的 bot 会这样；模板起的终端 `command` 是 `exec`，harness 退出终端就结束），daemon 以前仍当它活着，会把信封当命令敲进 shell（本机装 S1 时遇到过一个，手动摘了标签）。实测真实 hc 的 `hc ls --json`：pi 退出后留在 zsh 的终端 `agent` 是 `zsh`，跑 pi 的是 `pi`，跑脚本的是脚本名。现在这种终端当没在跑：提醒照「没有活着的终端」等着，日志照旧写 `<名字> has no live terminal`。`hc::tests::a_terminal_back_at_its_shell_is_not_its_bot_running`；`crates/yonder-cli/tests/cli.rs` 的 `yonderd_types_nothing_into_a_bot_s_terminal_back_at_its_shell`（假 hc 的 `$FAKE_HC_LEAD_AGENT=zsh` 时不发、留着，换回 pi 后发出；修之前这条失败）。
- 首页对话（2026-11-29）：`lead::tests`（`the_lead_is_found_by_its_label_running_and_talking_first`、去壳挪到 herdc-model 后是 `programs::tests::a_command_loses_the_shells_a_tab_put_around_it`）、`prefs::tests::a_computer_s_choices_go_with_it_or_go`（加了 `leads`）；headless `the_lead_is_talked_to_on_its_own_tab_and_started_from_there`：设置里选 bot 后首页变三个页签，第一个页签里对话、发消息、切终端再切回；隔离 core 里杀掉它的终端后页签写「没在跑」，按「起」后同一个 space 里多了一个跑同一条命令的终端；选「无」后回到两个页签。测试里那个 space 只有它一个 tab 时，杀掉它 space 就关了，所以加了「space 没了就在当前 space 开」的退路，测试里给 space 多放了一个 tab。真实 Herdr「+」起的主 agent 终端 argv 是 `["/bin/zsh","-lic","\"$@\"; exec \"$0\" -li","/bin/zsh","<yonder>","bot","exec","nova"]`（`hc get`），去壳后是 `<yonder> bot exec nova`。截图（macOS 开发宿主，400×860，同 S1 的做法：临时把 lifecycle 当成前台、默认 `test-vault`，这次还临时让手机一开始就选着 nova，因为这个宿主里设置页按不到返回）：首页对话浅色、深色、切到终端，没在跑的两种（见过、没见过），设置页、选择面板、Agents 列表，逐张看过（没进仓库）。真机（2026-11-30，Galaxy Note10+、Android 12，从 123 覆盖装 126）：装完首页出现空页签，就是上面 0.1.0 的旧设置（`prefs::tests::a_main_agent_kept_by_0_1_0_is_no_lead`，127 修）；选主 agent 后读到的是 bot 目录里当天的会话；app 在前台时，主 agent 一轮三步的工具调用边做边出现（「2 steps · bash」→「3 steps · bash」、计时、当前命令），一轮结束后折叠。模型还在想、没写出完整的一条消息时会话文件里没有东西，只能看到「在干活」和计时（pi 只在一条消息结束时写文件）。有一次按返回键退到后台、SSH 断开重连后，主 agent 页签约 100 秒没刷新，切到 Agents 再切回才出现；之后用 Home 键和返回键各试一次（都等到 SSH 断开）都没再出现，原因没查到（读会话的每一步都有超时）。
- K1 真实冒烟（2026-11-29，本机，pi 交互模式 + 自部署的 27B 本地模型）：临时持久 bot 的 `MEMORY.md` 填到 71740 字节（一条要留的暗号加几百行过时流水账），`bot check` 报 `MEMORY.md is 71 KiB, over 64 KiB; …`；起来后只发一句「你好，开始吧」，它先改了自己的 `MEMORY.md`：删掉流水账，剩 354 字节，暗号留着。它还自己设了一条提醒（description 里写着「冒烟」），手动取消了。试完删掉了这个 bot。
- S1 装到本机（2026-11-29）：真实台账从第 7 版迁到第 8 版，`ctl status` 0 pending、0 lost，daemon 经 `launchctl kickstart -k` 换上新二进制后照常一轮 15 秒；`bot templates` 写的模板被真实 hc 0.1.22 的 `hc templates` 列出（`command` 是 `exec '<yonder>' bot exec <名字>`），别人的模板（符号链接）原样留着、报 `templates_incomplete`，远端 bot 报 skipped。迁移旧 bot：`AGENTS.md` 改名 `SOUL.md`，一次性 bot 把旧 `template.md` 去掉 frontmatter 的正文当 `SOUL.md`，旧文件和工作目录里 `bot sync` 生成的 `AGENTS.md` 挪进 home 外的备份目录。
- S1 实测（2026-11-29，本机）：三家把一段写着暗号的文字当系统提示词，一轮不用工具就答出暗号：`pi -p --append-system-prompt <文件>`（本地模型）、`claude -p --append-system-prompt-file <文件>`（Claude Code 2.1.323）、`codex exec -c developer_instructions="…"`（codex-cli 0.172.0；`-c model_instructions_file=<文件>` 也行，但它替换 codex 自己的说明，所以用前者）。hc 0.1.22 的模板：只读 `$HOME/.config/herdr-core/templates`，设了 `XDG_CONFIG_HOME` 也不看；frontmatter 多一个 `generated-by: yonder` 照样列出、能起；正文为空时，不带 task 起什么都不发，带 task 只发 task（`first_message.sent: true`）。`hc --skill` 写明模板把正文和 task 拼成第一条消息、codex 必须带 `--no-daemon`、`$HC_TERMINAL_ID` 是终端自己的地址；`hc label <t> <k=v>...` 一次设多个。试的终端都在隔离的 HOME 里起、用完 `hc server stop` 停掉那个隔离 core，真实 hc 没动。
- 提醒的增删改查、`--json`、错误一行：`crates/yonder-cli/tests/cli.rs` 的 `reminder_due_snooze_cancel`、`bad_input_is_one_line`。
- 检查失败不建、检查看不到密钥类环境变量、基线先脱敏再截断：`failing_check_is_not_stored`、`check_does_not_see_secrets`、`baseline_is_masked_before_it_is_cut`。
- 一次性提醒只投递一次、周期提醒往后挪、检查变化和第三次失败各投递一次：`yonderd_fires_a_one_off_once`、`yonderd_moves_repeats_on`、`yonderd_tells_a_changed_check`、`yonderd_tells_the_third_failure_once`。
- hc 打字后报错的不重发、记 `lost`；打字前拒绝的会重发：`hc_errors_after_typing_are_never_sent_again`、`hc_refusals_are_sent_again`。
- `REFUSED_BEFORE_TYPING` 里的 `not_found`、`machine_unknown`、`status_mismatch`：在隔离的 hc core（0.1.22）上手工复现过，`status_mismatch` 的提示写着没有打字。
- 单实例、SIGTERM 后 2 秒内退出（包括 `--once` 正在等检查时）：`yonderd_runs_alone_and_stops_on_sigterm`、`yonderd_stops_in_time_with_a_check_running`、`yonderd_once_stops_in_time_with_a_check_running`。
- plist 合法、含 `KeepAlive` 和 `dev.yonder.daemon`、不读 shell 配置、带上 `YONDER_HOME`：`service_plist_is_valid`，以及 M1b 验收第 8 条（`plutil -lint`）。
- 台账、锁、日志都在 `YONDER_HOME` 下，没设时在 `~/.yonder`，不再碰旧位置：`everything_is_in_the_yonder_home`，`home::tests::finds_the_home`。
- 相对的 home 被拒（`bad_home`）、新 home 是 0700、已有的不改：`a_relative_home_is_refused`、`bot_new_in_a_new_home_keeps_it_the_owners`、`home::tests::a_new_home_is_the_owners_only`、`bot::tests::a_new_bot_in_a_new_home_keeps_it_the_owners`。
- 符号链接不跟随、新文件不覆盖：`bot::tests::links_are_never_followed`、`new_files_never_replace_what_is_there`。
- bot 定义的生成、不覆盖、列出（坏定义不挡别的）、校验（行号、名字和目录不一致、persistent 缺 cwd、未知字段只警告）、`show --json`：`bots_are_made_listed_and_checked`，`crates/yonder-core/src/bot.rs` 的单元测试，以及 B1 验收第 2–6 条。
- yonderd 用真实 hc 投递：M1b 验收时手工冒烟过一次。
- 钥匙串存取、不产出明文、test-vault 下也加密、钥匙串路径校验：`app/src/vault.rs` 的 `keychain_round_trip`、`never_seals_to_plaintext`、`test_vault_seals_too`、`keychain_path_is_one_line_of_its_own`（测试只用 `.test` 结尾的 service，跑完删掉）。
- 时区跟随本机：`app/src/chat.rs` 的 `utc_offset_follows_local_zone`（上海、纽约冬夏、UTC 各跑一次）。
- `yonder manual` 的行数和必须有的内容：`the_manual_is_for_agents`。`cwd` 不合法时 `bot check` 报 error：`bot::tests` 里的断言。
- 真实 hc（0.1.22）的 `hc file` 输出，B2 时只读实测（写只写在自己建的 `/tmp` 临时目录，用完删掉）：`read --json` 在 stdout 打一行 `{"first","last","lines","text"}`；错误在 stderr 打 `{"error":{"kind","message","hint"}}`：文件不存在 `not_found` 退出 3（父目录不存在也是），机器不认识 `machine_unknown` 退出 4，路径是目录 `invalid_params` 退出 6，不是 UTF-8 `not_text` 退出 1；超过 8 MB 只给前面一段、仍退出 0，`last` 小于 `lines`；`write` 读 stdin、建缺的目录，打 `{"bytes","path"}`。在一台真实的远端机器上只读过不存在的路径：带 `--on` 的相对路径确实从那台机器的家目录算起，报 `not_found`。
- yonderd 偶发起不来（B3a.1 验收时 `yonderd_runs_alone_and_stops_on_sigterm` 报 `yonderd never started`）：原因是锁，不是慢。测试一边循环 `yonder ctl status`，一边等 yonderd 起来；`ctl status` 的 `running_pid` 拿共享锁看有没有人占，yonderd 恰好这时拿独占锁就失败、报 `already_running` 退出，测试等满 10 秒。手工复现：一边死循环 `ctl status`，一边起 yonderd，30 次里 2 次起不来。改成拿锁失败时 250 毫秒内重试（见第 4 节）后 60 次 0 次；`daemon::tests::a_look_at_the_lock_does_not_stop_a_start`（别人拿着共享锁 50 毫秒时 `acquire` 仍成功；把重试时限改成 0 它就失败）。测试的时限没改。
- env 注入：值从 stdin 进钥匙串（`.test` service）、未声明和保留名拒绝、带换行拒绝、`bot exec` 缺值不起、起起来的进程拿到值和 `NMEM_AGENT_ID`、假 hc 日志里没有值、run 行走 `bot exec`：`env_values_go_from_the_keychain_to_the_bot_only`、`keychain::tests::keeps_and_gives_back_values`（用完删掉条目），B3a 验收第 2–3 条。
- 真实 hc（0.1.22）上 B3a 时实测（只起自己的 `sh -c 'sleep …'` 临时终端，用完 `hc kill` 加 `hc rm`；没起 codex、pi、claude，没给别的终端发消息）：`run --bg --json` 打印 `{"address","agent","cwd","name","state","turn"}`；`get --json` 的 `status` 对 sh 是 null，`screen` 字段是 `"exact"`（保存方式，不是文字），屏幕文字要 `read --json` 的 `text`；`status.state` 的取值按 `hc schema` 是 idle、working、done、blocked、error；终端结束后 `get` 是 `"state":"finished"`，带 `exit_code`、`reason`；`interrupt --json` 对活着的终端打印 `{"key":"ctrl+c","outcome":"unknown"}` 退出 0（sh 里的 trap 确实收到了 INT），对结束了的报 `finished` 退出 11；`ls --json --label` 只列带这个 label 的；`rm` 打印 `{"removed":…}`；`exec` 不带 `--json` 时退出码就是程序的，带 `--json` 时退出 0、码在 `code` 里、输出 base64。在一台真实远端机器上起过 `sh -c 'pwd; sleep 4'`：`--cwd .`、`--cwd ..` 从那台机器的家目录算起；`--cwd '~'` 和不存在的目录都让 `run` 报 `spawn_failed`。
- 钥匙串在 hc 终端里能读到：在本机真实 hc 起的 sh 终端里跑 `security find-generic-password -s dev.yonder.bots.test … -w`，拿到了值（条目由 `security` 自己建，用完删掉）；同时看到终端的环境变量名来自 hc core（有 `HOME PATH USER`、`HC_TERMINAL_ID` 等，没有调用者的 `YONDER_HOME`）。
- `yonder daemon`（Y1）：原 yonderd 的测试全部改成起 `yonder daemon`，断言没放松（`ctl status` 的 `yonderd:` 改成 `daemon:`，`already_running` 还要带 `yonder daemon pid`）；plist 的 `ProgramArguments` 正好是这个 yonder 的真实路径加 `daemon`：`service_plist_runs_this_yonder_as_the_daemon`，`service::tests::plists_run_the_daemon_with_a_short_path`。
- 新台账被两个进程同时打开（Y1 打回时查到）：`yonderd_runs_alone_and_stops_on_sigterm` 在 Y1 的 `d88e537` 上单独跑 10 次失败 9 次（`ctl status` 报 `database is locked`，或者后台进程自己在 `Store::open` 报同样的错、退出 1，测试就等成 `the daemon never started`），在 base `8ee1a87` 上 10 次 0 次。原因不在后台进程，在 `Store::open`：新建的库是回滚日志模式，`PRAGMA journal_mode = WAL` 要拿排他锁，两个连接都拿着共享锁时 SQLite 为了避免死锁直接返回 BUSY，不走 `busy_timeout`。base 上也有这个竞争，只是 yonderd 和 yonder 是两个二进制、启动快慢不一样，很少撞上；合成一个二进制后两边几乎同时起，就经常撞。修法：只对这一步，BUSY 时每 5 毫秒再试，最多到打开的等待时限（`OPEN_WAIT` 5 秒，和 `busy_timeout` 同一个值，没加大）；WAL 一旦被谁设上就是持久的，后面的连接不再要排他锁。`store::tests::a_new_ledger_opened_at_once_opens_for_all`（4 个线程同时打开同一个新台账，40 轮；修之前第 0 轮就失败，失败的步骤经临时打点确认是 WAL 那一步）；修之后 `yonderd_runs_alone_and_stops_on_sigterm` 单独连跑 20 次 0 失败，手工脚本（新 home 里起 `yonder daemon`、同时死循环 `ctl status`）20 轮 0 失败、后台进程没有一次起不来。
- 输出被截断：`output_cut_short_is_quiet`（输出超过管道容量、读端先关）；不改时它报 `failed printing to stdout: Broken pipe`。
- bot 的 `labels`（B6）：顺序保留、value 里的 `=` 和空格 `/`、16 项和 64 字符 key 和 256 字节 value 的上限可以：`bot::tests::labels_are_kept_in_order`；没有 `=`、空 key、空 value、大写和 `.` 开头和带空格的 key、`yonder.` 开头、value 有换行和制表、重复 key、17 项、不是数组、数组里有非字符串、257 字节、65 字符 key 都是 error：`bot::tests::wrong_labels_are_errors`；`bot exec` 给自己的终端打 `yonder.bot=` 和各个标签：`bot_exec_gives_the_harness_its_context`。都用假 hc。
- release 体积（预算 15 MiB）：2026-11-29 本机 `cargo build --release -p yonder-cli` 的 `yonder` 是 1707168 字节（约 1.6 MiB）。
- Android 没坏：`app/apk.sh --check` 和 `app/tests/app.rs` 的 headless 测试（每次 `scripts/check.sh`）。

- 远端回发实测（2026-11-28，L1 时）：远端机器（hc 0.1.18）上 `hc send <本机>/<地址>` 发给一个不是它起的本机终端被拒：`denied: <机器> may only reach the terminals here that started its own`；由本机终端 `hc run --bg --on <机器>` 起的远端终端，`hc send <本机名>/$HC_TERMINAL_ID` 发回启动它的终端成功（exit 0，本机终端收到）。Claude Code 2.1.323 在只有 `AGENTS.md`（没有 `CLAUDE.md`）的 git 目录里 `claude -p` 一轮、不用工具就答出 `AGENTS.md` 里写的暗号，加一个 `@AGENTS.md` 的 `CLAUDE.md` 也一样。
- 跨机回发与 `hc` 能力实测（2026-11-29，本机 hc 0.1.22 + 一台远端机器 hc 0.1.18，用临时 `sh` 终端加 OSC 7501 状态，用完 `hc kill` + `hc rm` 清理）：本机两个 `--no-parent` 终端互发 `hc send` 畅通；本机发往远端 `--no-parent` 终端畅通，但远端按收到的 `<hc from="<本机名>/tXX">` 回发被拒（`denied`）；外部进程（模拟 `yonder bot start`）调用 `hc run --bg --on <远端> --outlive-parent` 时，用 `--parent <本机地址>` 报 `not_found`，但通过环境变量传入 `HC_TERMINAL_ID=<本机总管地址>` 成功将远端终端的 `parent` 设为该总管地址，远端可 `hc send <本机名>/<总管地址>` 回发总管（发往本机其他非父终端仍被 `denied`），且远端无需配置 `hc machine`。另查 `hc --skill` 与 `hc schema`：`codex` 必须带 `--no-daemon`（否则命令在 `hc` 之外执行）；`hc` 原生提供 `doc.get` / `doc.set`（带版本 CAS）与 `events.subscribe`（支持 `--doc` 订阅文档变化）。
- `herdr-app` 插件机制核实（2026-11-29，查 `herdr-app --skill` 与 `~/.config/herdr-app/AGENTS.md`）：mods 是运行在桌面 GPUI 窗口内的热重载 JS 面板，支持 `exec`、网络请求、共享状态、内嵌实时终端块和全部窗口命令，但没有 `setTimeout`、窗口关闭后不运行、且不运行于手机端。因此后台定时/检查/自动拉起/投递仍需独立的轻二进制 `yonder` + `yonder daemon`，桌面 UI 可完全由 Herdr mod 承接。
- C1 真窗口（2026-11-28，`nsh test --target macos`，app 连本机真实 hc，只看不按动作按钮）：一个 codex bot（终端没标签，会话是 bot 改名前在旧目录里开的，cwd 对不上）读成对话，靠的是台账的会话 id：hc 发来的都是卡片、每轮工具步骤折叠成「工作了 N 秒 · N 步」、点开是 codex 的说明和「2 步 · bash」，输入框占位字是「给 {名字} 发消息」，没有「/ 用命令」；选一个跑 Claude Code 的终端（标签是旧的 `pi:id:`），按文件夹找到它的会话，回复、你说的话、折叠的步骤都对。截图逐张看过（没进仓库）。（当时用的是 S1 删掉的桌面版。）
- C1：`transcript::tests::a_claude_code_session_is_its_chain_without_its_requests_subagents_and_notes`、`a_codex_session_is_its_lines_in_order_without_what_codex_adds`、`a_harness_is_known_by_its_program_and_its_label_names_its_session`（夹具的形状照本机 Claude Code 2.1.323、codex-cli 0.172.0 的真实会话文件抽出来的，字是编的）；`crates/herdc-engine/tests/tools.rs` 的 `claude_code_and_codex_sessions_are_found_by_their_label_or_folder`（隔离 core 的家目录下按标签、按文件夹、按 cwd 找到，别的 harness 的标签当没标）；headless（macOS、英文、假 yonder）：测试 core 里起一个假 Claude Code（发 `app=claude-code`，按 Claude Code 的格式写会话文件，中间夹 `api-request` 行和 thinking 块，标 `claude:id:fake-c1`），ops 指过去后中间读成对话，发一句后出现回复，没有「不能显示成对话」、没有 `api-request` 和 thinking 的字：`app/tests/app.rs` 的 `desktop_claude_code_bot_is_talked_to_as_a_conversation`。另用一次性的测试（没提交）把本机最近的真实会话整份读过：一份 1.9 万行的 Claude Code 会话读出 1103 行（人说的 77、hc 发来的 9、回复 521、工具 1568 次，其中 6 次没配上结果，原因没查），三份 codex 会话都读出人说的、hc 发来的、回复和命令；两边 hc 发来的话都是用户轮里的 `<hc from>` 原文，照样认成卡片。Claude Code 的文件夹名（`/` 和 `.` 都换成 `-`）、codex 第一行的 `"cwd":"…"` 写法也是看真实文件定的。

### 9.2 待验证

- S1：用模板名起 bot（`hc run <名字>`、Herdr、手机）走一遍没做（实测用的是 `hc run -- <yonder> bot exec <名字>`，和模板的 `command` 同一条，见 9.1）。Claude Code 在交互模式（不是 `-p`）下读不读追加的系统提示词，只按同一个参数推断（pi、codex 的交互模式实测过，见 9.1）。codex 启动时如果有新的或改过的 hooks，会先弹「Hooks need review」的选择框，等人按键才进会话；这时 daemon 投来的信封会落在这个框上，结果没试过。Claude Code 压缩之后还记不记得追加的系统提示词没测。hc 模板 frontmatter 的 `description` 里有 `:` 等字符时 hc 怎么解析没试过。远端 bot（`machine` 不是 `local`）不支持，怎么回写没定（第 8 节 R2）。
- 手机对话页从后台回来、SSH 重连后，有一次约 100 秒没刷新（9.1 首页对话的真机一条），重建页面就好；没复现，原因没查到。131 起 `chat::follow` 在日志里（Android 的 logcat）记不读的原因变了没有（`conversation <地址>: reading` / `in the background` / `covered` / 没连上的错误），每一步（读屏幕、找会话文件、读会话、读更早的）失败、丢了、或超过 5 秒也记一条（`chat::reading`）；再遇到时看 logcat 里它停在哪。
- 首页对话：没在真手机上看过；「起 {名字}」只在 headless 测试和截图里起过假 pi，没起过真的 `yonder bot exec`（命令是从终端 argv 去壳得来的，真实主 agent 的 argv 见 9.1）。
- S1 的对话页：没在真手机上看过。截图是 macOS 开发宿主（`nsh test --target macos`，手机尺寸 400×860，锁屏所以临时把 lifecycle 判断当成在前台）：Agents 首页、对话页浅色和深色、设置页；这个宿主的页头是原生的，截图里没有，`nsh test` 的步骤也按不到页头的按钮（实测），所以「终端 / 对话」切换只在 headless 测试里按过。codex 只有 C1 的纯函数测试。

- 自动回：真微信上只试过一问一答（收图那条，9.1）；干活时再来一条、`/stop` 只在假 iLink 上试过；Claude Code 不做（bot 自己 `wechat send`）。codex 写会话文件和报 done 的先后没查源码，只靠「3 秒内再找」兜着，实测没遇到等的情况。会话文件很多时每秒读一遍的开销没量过（只读打进去前 2 分钟以来改过的）。owner 在终端里接着那一轮自己打字的话，那一轮的结尾也会发到微信。codex 把旧会话压成 `.jsonl.zst` 的话，读不到（12 小时内应该不会）。
- 微信的图片和文件：收图在真微信上通了（9.1）；收文件、发图片和文件没在真微信上试过。协议全照 Mingle（`getuploadurl` 的字段、`media_type` 1/3、`aes_key` 是十六进制再 base64、CDN 回 `x-encrypted-param`、图片发 `mid_size`、文件发 `len`），没抓过真实的包；收到的图片的密钥在 `aeskey` 还是 `media.aes_key` 两种都认。iLink 自己的大小上限、图片要不要缩略图（发的是 `no_need_thumb`）、CDN 下载地址多久失效、语音能不能当文件取，都不知道。下载时这个 bot 的轮询停着，大文件会让后面的消息晚到。
- 微信里的命令：codex 的 `/clear` 之后系统提示词里还有没有 `SOUL.md`、`MEMORY.md`（`-c developer_instructions` 是启动参数，照源码会留着）没实测，codex 在 Git 仓库里打 `/clear` 也没试过；`/compact`、`/model`、`/stop` 没在真微信里试过；`/compact` 超过 8 秒的回答只说「还在进行」，做完不再另外告诉。
- 微信（I1）：扫码、收、回已在真机上通了（9.1）；验证码那一步没遇到。不知道的：owner 没先说话时 bot 能不能主动发（Mingle 说只能回找过它的人；所以提醒照旧投进 bot 的终端，要不要转到微信由 bot 决定）、`context_token` 多久失效、轮询真实等多久、频率限制、语音转文字和消息 id 的样子、「正在输入」多久消失、断开期间的消息补不补推、`-14` 以外的错误码。钥匙串锁着时 daemon 读不到 token 会怎样（照代码是每轮重试、写日志）没试过。
- 材料写的是 `yonder remind add`，代码里是 `yonder remind set`；本文按代码写。
- 睡眠唤醒：两轮间隔超过 5 个 `tick_secs`（默认 15 秒，即 75 秒）时 yonderd 记一行 `woke after Ns`；错过多次的周期提醒只触发一次，靠的是「下次时间从现在往后算」（`yonderd_moves_repeats_on`）。真实睡眠唤醒没有手工验证过。（S0 版本误写成代码没有睡眠检测，已改正。）
- 检查的环境白名单：设计稿含 `LOGNAME`、`LC_*`，代码只有 `PATH HOME USER SHELL LANG TZ TMPDIR`。
- hc 的 `blocked`、`finished` 等错误是不是一定发生在打字之前：没有依据，现在按可能送到处理（记 `lost`）；bot 卡在权限对话框时那批提醒会丢。
- launchd 崩溃后拉起：没试过（本机已经由 launchd `dev.yonder.daemon` 跑着 `yonder daemon`，见 9.1 的 S1 装到本机）。
- Linux CI：`rusqlite` 要系统的 `libsqlite3`，CI 是否需要补 `libsqlite3-dev` 没跑过。
- 打包后的路径残留：NSH 的 `asset!()` 把每个资源的源文件绝对路径写进二进制，`--remap-path-prefix` 管不到。Android 的 `libnsh.so` 里有这个残留，`app/apk.sh` 还没处理（S1 删掉的 `app/macos.sh` 曾把二进制里的家目录等长改写后重新签名）。
- C1：Claude Code 终端的 `alma.session` 标签是不是 `claude:id:<id>`：没见过（本机一个跑 Claude Code 的终端还留着之前 pi 的 `pi:id:` 标签），标签不对时退回按文件夹取最新的，同一目录开着两个 Claude Code 会认错。codex 没标签、又不是 bot 时按 cwd 只看两天内改过的文件，更早开的、或者在别的目录开的（改名前的 bot）会话找不到。codex 会把不活跃的旧会话压成 `.jsonl.zst`（本机 400 多份），这种读不了，显示「没找到它的会话文件」。两边格式是按 Claude Code 2.1.323、codex-cli 0.172.0 读的，换版本改了格式就会漏行。
- 登录交互 shell 没有终端（`hc exec`）时，有的 rc 会报错或等输入：只在本机 zsh 上试过（`hc exec -- zsh -lic 'command -v pi'`）。
- harness 的登录状态：不查。
- 钥匙串：只在本机、登录着、钥匙串解锁时试过 hc 终端里能读；锁屏或钥匙串锁着时 `bot exec` 会怎样（弹窗还是失败）没试过。条目由 `/usr/bin/security` 建，它在条目的访问列表里；别的程序读会不会弹窗没试过。
