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
| 存储 | SQLite `ledger.db`（WAL） | 已实现 |
| bot | 用户定义的 agent：`bot.toml`（机器、cwd、harness、model、env）、`SOUL.md`（它是谁）、`MEMORY.md`（它记住的），后两个由它自己改；hc 从 Yonder 写的模板起它，起来时把这两个文件放进系统提示词 | 已实现（S1） |
| App | NSH app 的 Android 版：在手机上看、接着干活 | 维护（S1 起不再出 macOS 版，见 6 节） |

不做：

- 不调大模型，不自己当 agent harness；agent 一律由 `hc` 跑。
- 不重复 herdr 已有的：不自己起停、暂停、重置 bot（hc 和 Herdr 做），不做任务台账、交接、「总管」，不做桌面客户端（桌面直接用 Herdr，2026-11-29 定，S1 删除）。
- 不往 bot 的工作目录写东西：身份和记忆在 `~/.yonder/bots/<名字>/`，经系统提示词带给它（S1，取代以前往工作目录推 `AGENTS.md`）。
- 不做记忆搜索、记忆自动整理，改 `SOUL.md`、`MEMORY.md` 不要审批（2026-11-29 定）。
- 远端机器上的 bot：S1 只做本机，远端的 `SOUL.md` / `MEMORY.md` 怎么回写待定（见 9.2）。
- 之后再做：个人助理接 Telegram / Discord（可配置，由一个 bot 来接），多个 bot 编成组互相沟通（不是最高优先级），见第 8 节。

### 1.1 需求和分工（2026-11-29 定）

herdr 已经满足大部分需求，Yonder 在它上面补这几件：

1. 手机上访问、接着干活：Android app（已有）。
2. 多台机器、多个 CLI 工具：herdr 已支持，Yonder 不做。
3. 多个 CLI agent 协作：`hc send` 已支持（收到的是 `<hc from="…">…</hc>`），Yonder 不另造通信原语。
4. 启动 CLI 工具时带上一段上下文（`SOUL.md`、`MEMORY.md`），agent 运行中可以直接改它们、持续改进：S1，见 2.6。
5. 多个 agent 编成组、互相配置沟通：之后，不是最高优先级。
6. 某个 bot 当个人助理，接 Telegram 或 Discord：之后，可配置。

提醒保留：每条提醒属于一个 bot，到点投进那个 bot 自己的终端（2.2、2.3）。

公开仓库：代码、注释、测试、文档里不出现个人信息（家目录绝对路径、真实机器名、Tailscale 主机、域名、真实 agent 名、会话 id）。个人的东西只放在仓库外的配置文件里。

## 2. 领域模型

类型在 `yonder-model`（只依赖 serde、serde_json，Android 也能编），存取和规则在 `yonder-core`。时间一律存 UTC `YYYY-MM-DDTHH:MM:SSZ`。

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

`yonderd` 每一条触发记一行投递，和推进提醒写在同一个事务里，`(reminder_id, trigger_kind, due_at)` 唯一，所以同一次触发只记一次。投给提醒所属 bot 的终端：`hc ls --json --label yonder.bot=<名字>` 里第一个活着的（这个标签由 `bot exec` 在终端起来时打上，见 2.6）。状态机：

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
- `bot new` 只生成文件（`bot.toml`、空的 `SOUL.md` 和 `MEMORY.md`），之后 Yonder 不改 bot 目录里的任何东西：`SOUL.md`、`MEMORY.md` 由 bot 自己改；`bot exec` 只在它们不在时建一个空的（排他创建）。生成的 `bot.toml` 字段都在顶层，没有表，所以在文件末尾追加一行（如 `cwd = ...`）就是加一个字段；`cwd` 等可选字段以注释给出。不带 `--harness` 时 `harness` 为空，`bot check` 会报 error。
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
3. 读 `bots/<名字>/SOUL.md`、`MEMORY.md`，不在就排他建一个空的。拼上下文（`exec::context`，英文）：`# You are <名字>`、`description`、一段话说这两个文件是它自己的（给出绝对路径）、随时直接改、不用问谁、改了下次启动才读到；oneoff 的 `MEMORY.md` 那行改说它一次只干一件事、不记，值得记的写进回报；persistent 的 `MEMORY.md` 超过 64 KiB（`exec::MEMORY_LIMIT`，按字节，K1）时，这段话后面加一句它有多少 KiB、超了，这次会话先自己瘦身（删过时的、合并重复的、细节挪到旁边的文件、`MEMORY.md` 只当索引）；然后 `## SOUL.md`、`## MEMORY.md` 各放当前内容（空的写 `(empty)`），最后是 `yonder manual` 的全文。写到 `<home>/run/<名字>.md`（目录 0700，文件 0600，每次先删再排他创建）。不放任何 env 值。
4. 在 hc 终端里（有 `HC_TERMINAL_ID`）时，`hc label $HC_TERMINAL_ID yonder.bot=<名字> <labels 各项>`。hc 照第 4 节找（`YONDER_HC`、配置的 `hc.bin`、PATH）；都没有、PATH 里也没有 `hc` 时，用装在 `~/.local/bin/hc` 的，再不行 `/opt/homebrew/bin/hc`（`exec::installed_hc`；herdc-ssh 找远端 herdr-core 也是先 PATH 再 `~/.local/bin`）。不问登录 shell：试过 `$SHELL -lic 'command -v hc'`，在真实 hc 终端里 10 秒内没有结果（在自己的进程组里跑的交互 zsh 停在终端上，推测是 SIGTTOU，没细查），测试里没有终端所以测不出来。hc 终端里是 core 的短 PATH（`/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`，实测），没有 hc；daemon 能找到是因为 plist 带了 `YONDER_HC`。失败或不在 hc 终端里只在 stderr 警告（`its terminal is not labelled (…); reminders for it will not find it` / `not in an hc terminal; …`），照样起。
5. 拼 harness 的参数（`exec::harness_argv`）：harness；codex 自动加 `--no-daemon`（`args` 里有就不重复；hc 要求 codex 带它，否则命令跑到 hc 外面）；model（codex `-m`，pi、claude `--model`）；上下文：pi `--append-system-prompt <文件>`，claude `--append-system-prompt-file <文件>`，codex `-c developer_instructions=<TOML 字符串>`（内容直接放进参数，控制字符写成 `\uXXXX`）；最后是 `args`。别的 harness 不知道怎么给 model 和系统提示词，各警告一行、不传。三家的写法都实测过（见 9.1）。
6. 经登录 shell 跑（`exec::LOGIN_EXEC`：`/bin/sh -c 'exec "${SHELL:-/bin/sh}" -lic '\''exec "$@"'\'' yonder-bot "$@"' yonder-bot <argv…>`，harness 在用户 shell 的 PATH 里找；程序和每个参数都是单独的参数，不拼进脚本），环境加上 env 的值、`YONDER_BOT=<名字>`、有 `memory_id` 时 `NMEM_AGENT_ID`；persistent 切到 `cwd`（`~/` 按 `$HOME` 展开），oneoff 留在终端起来的地方。`exec` 成功就不返回；失败报 `exec_failed`。
- 系统提示词只在启动时读一次：bot 改了 `SOUL.md`、`MEMORY.md`，下次启动才生效。上下文太大时 codex 的参数会很长（macOS 一条命令的参数上限约 1 MiB）；`MEMORY.md` 超过 64 KiB 时启动就叫它瘦身（第 3 步，K1）。

**`yonder bot check --live`**：B1 的校验之后再查：在本机（不是本机就报 `not_here` 那句）、persistent 的 `cwd` 是目录、harness 是登录 shell 找得到的程序（一次 `hc exec -- /bin/sh -c '"${SHELL:-/bin/sh}" -lic '\''command -v "$1"'\'' yonder-bot "$1" || exit 11' yonder-bot <harness>`，11 就是找不到）。

**`yonder bot env set <名字> <变量>`**（B3a）：值从 stdin 读（终端里不回显），只能是声明过的 env，写进登录钥匙串（service 默认 `dev.yonder.bots`，`YONDER_KEYCHAIN_SERVICE` 覆盖；账户 `<名字>/<变量>`；值用 `-X` hex 传给 `security`，不在 argv 里明文出现）。只写不读。

S1 删掉的（代码和测试一起删，台账表留着不用）：`bot start/stop/pause/resume/reset/rm/status/session/diagnostics`、运行状态机、`bots.log`、认会话（B7）、`bot sync`（往工作目录推 `AGENTS.md`、拉回 `MEMORY.md`）、`manual-remote.md`、`yonder handoff`（B5）、总管（L1 的 `lead`）。起停、暂停交给 hc 和 Herdr；身份和记忆不再在工作目录和 `~/.yonder` 之间搬，直接就在 `~/.yonder`。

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
| `yonder log` | 已实现 | `[--lines N]`：`yonderd.log` 末尾 N 行（默认 50） |
| `yonder ui snapshot` | 计划（台账页，暂停） | 给 App 台账页的一次性快照，`--json` |
| `yonder ui act` | 计划（台账页，暂停） | App 上的延后、完成、取消、关任务，直接改库并留备注 |

S1 删掉的命令：`task`、`handoff`、`bot sync/start/stop/pause/resume/reset/rm/status/session/diagnostics`，`log --bot`。bot 的起停和排查用 hc 和 Herdr（`hc ls`、`hc read`、`hc interrupt`、`hc kill`）。

## 4. 后台进程（`yonder daemon`，原 yonderd）

已实现（`crates/yonder-core/src/{daemon,firing,check_exec,hc}.rs`，`crates/yonder-cli/src/bin/yonder/daemon_cmd.rs`）。原来是单独的二进制 `yonderd`，Y1 并成 `yonder` 的子命令：两者读写同一个台账，分开升级会版本对不上（`ledger_too_new`）；行为没变。为了不动已经装好的 home，锁和日志的文件名仍是 `yonderd.lock`、`logs/yonderd.log`、`logs/yonderd.out`；下面说的 yonderd 就是 `yonder daemon`。

- **一轮**：每 `daemon.tick_secs` 秒（默认 15）一轮：把到点的提醒推进一步并写投递，开始到点的检查，把每个 bot 的 `pending` 投递各合成一条消息发给它（等得最久的 bot 先发，一个 bot 一轮一条）。错过多次的周期提醒（比如电脑睡过去）只触发一次，下次时间从现在往后算。
- **检查**：同时最多 2 个，在轮次旁边跑，不卡住轮次。用 `/bin/sh -c`，独立进程组，只带白名单环境变量（`PATH HOME USER SHELL LANG TZ TMPDIR`），60 秒超时整组杀掉，输出上限 1 MiB；投递里回显的输出最多 1500 字，先脱敏再截断。
- **找 bot 的终端**：`hc ls --json --label yonder.bot=<名字>` 里第一个活着的终端（`hc::Hc::find`），用 `hc send` 写进去；投之前看 `bots/<名字>/bot.toml` 还在不在（`Hc::known`），不在就把等它的都记 `lost`（2.3）。`config.toml` 里以前的 `[lead]`、`[bot]` 两节留着也不报错，直接忽略。一条消息最多 256 KiB 的信封，用空行隔开。每次调用 hc 都有时限（`ls` 15 秒，`send` 120 秒）。
- **hc 的错误怎么算**：hc 退出非 0 时从 stderr 读它的错误 JSON。kind 在 `REFUSED_BEFORE_TYPING`（`not_found`、`machine_unknown`、`invalid_params`、`status_mismatch`）里的算没发出去，留着下轮再发；其他 kind、没有 kind、没有 JSON、被信号杀掉，都算可能送到了，记 `lost`。
- **本机通知**：`notify.local`（默认开）时到点也用 macOS 通知提示一下。
- **单实例**：状态目录里的 `yonderd.lock`（flock，内容是 pid）；第二个实例报 `already_running: yonder daemon pid N uses <home>` 退出 1。`--once` 也拿这把锁。`yonder ctl status` 查 yonderd 在不在时会短暂拿这把锁的共享锁（微秒级），所以 yonderd 拿锁失败时在 250 毫秒内（`LOCK_PATIENCE`）每 5 毫秒再试一次才算被占（B3b；之前恰好撞上一次查看的 yonderd 会直接报 `already_running`，见 9.1）。
- **停止**：SIGTERM / SIGINT 后不再开始新的触发、检查和发送，2 秒内退出，退出码 0；发到一半的投递下次启动时记 `lost`。
- **日志**：状态目录下 `logs/yonderd.log`。
- **服务**：launchd label `dev.yonder.daemon`（`service.label` 可改），plist 由 `yonder ctl service-plist` 打印，跑的是 `[<yonder 的绝对路径>, "daemon"]`（`current_exe` 解开符号链接后的路径），自己的输出写 `logs/yonderd.out`。

计划：

- 不做：替 bot 起终端、自动拉起（S1 交给 hc 和 Herdr）。
- 之后：IM 网关（个人助理接 Telegram / Discord，见第 8 节）。

## 5. 目录

### 5.1 Yonder 的 home

所有东西在一个 home 下：默认 `~/.yonder`，`YONDER_HOME` 覆盖（`crates/yonder-core/src/home.rs`）。没有旧位置，也不读旧的环境变量。

- home 必须是绝对路径：`YONDER_HOME` 是相对路径（或 `HOME` 是相对路径）时，`yonder` 的各个子命令（包括 `yonder daemon`）都报 `bad_home` 并退出非 0，不在当前目录下建任何东西。所以 `ctl service-plist` 写进去的 home 一定是绝对路径，launchd 起的 yonderd 和 yonder 用的是同一个。
- 不存在的 home 由第一个用到它的命令建（台账或 `bot new` 都一样），权限 0700，连同建出来的上级目录；已经存在的 home 不改权限。

| 内容 | 位置 |
|---|---|
| 配置 | `<home>/config.toml`，没有就全用默认值；示例见 `crates/yonder-core/config.example.toml` |
| 台账 | `<home>/ledger.db` |
| 后台进程的锁和日志 | `<home>/yonderd.lock`、`<home>/logs/yonderd.log`、launchd 收的输出 `<home>/logs/yonderd.out`（Y1 并进 `yonder daemon` 后文件名没改） |
| bot 定义、`SOUL.md`、`MEMORY.md` | `<home>/bots/<名字>/` |
| bot 起来时的上下文 | `<home>/run/<名字>.md`（`bot exec` 每次重写，0600） |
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
  yonder-core       # 存储、配置、提醒、检查、投递、hc 调用、bot 定义和 bot exec
  yonder-cli        # 一个二进制 yonder（src/bin/yonder/），后台进程是它的 yonder daemon
app/                # NSH app（独立 workspace），Android
docs/spec.md        # 本文
docs/DESIGN.md      # 手机 app 的界面和交互
scripts/check.sh    # clippy 和全部测试
```

`app/` 和 `crates/herdc-*` 不能依赖 `yonder-core`、`yonder-cli`（S1 起 app 也不用 `yonder-model` 了）。

## 6. App

NSH 0.4 app（`app/`，纯 Rust，`nsh.json` 的 `root` 是 `App`），只出 Android 包（S1，2026-11-29 定：桌面直接用 Herdr）。S1 删掉的：macOS 版和 `app/macos.sh`、桌面窗口（U1 名册、U2 bot 主区和终端三级、U3 时间线、U4 右栏）、「这台 Mac」本机直连（D2a，`crates/herdc-ssh/src/local.rs`）、总管页签（L1）、bot 页（B4）、app 对 `yonder-model` 的依赖（`yonder_model::bots` 一起删了）。它们的说明见 git 历史（S1 之前的本文）。`docs/DESIGN.md` 里的主 Agent 页签、Bots 页随之作废（冲突时以本文为准）。

- 打包：`app/apk.sh`（不带 `--debug` 用正式签名，签名不可用就停；`--debug` 用调试签名）；`--check` 只编译。
- 密钥：Android Keystore；Android 12 以前用 app 自己 `no_backup` 目录里的密钥。加密失败就报错，任何构建都不退回明文。headless 测试用 `test-vault` feature：密钥是测试进程内存里的随机数，存的照样是密文；release 构建带这个 feature 编译不过。
- 时区 `localtime_r`；按键栏默认显示；语言「跟随系统」看 `locale()`。
- 打包时 `--remap-path-prefix` 去掉家目录路径。Android 不加 Java（打包出来的 APK 不能带自定义 Java）。
- 首页两个页签：Agents、Spaces。第一次打开一台电脑在 Agents；重开上次那台时在它的工作区（`live::switch_connection`）。

**对话页**（S1，`app/src/agents.rs` 的 `talk_page`，`Route::Talk(<终端地址>)`）：

- 入口：Agents 列表里点一个 agent，它的终端能读成对话（`chat::readable_record`：pi、Claude Code、codex，见下面 C1）就推出对话页；别的照旧在工作区里切到它的窗格。工作区抽屉里的 Agents（`inline`）照旧切窗格。「等你处理」的通知点进去也一样：能读成对话的打开对话页（先回到首页再推），别的去工作区。
- 页头：终端的名字（core 记录的 `name`、`template`、程序名，没有就地址）；右边一个文字按钮「终端」/「对话」在两者之间切换（`chat::Talking`，全局，默认对话；终端是 `terminal::talk`，下面照样有写给它的输入框）。
- 看的是它：在对话页时 `engine.set_looking` 只有这个终端。对话只在没有别的页盖着它时读会话文件、画「在干活 / 在问」那一行（`chat::chat` 记下自己所在的页面深度，`nav::routes()` 比它深就是被盖着；以前对话只在首页，判断的是 routes 为空）。

**C1：Claude Code、codex 读成对话**（已实现，`crates/herdc-engine/src/tools/transcript.rs`、`app/src/chat.rs`）：

- 谁的会话：`transcript::Harness`（Pi / Claude / Codex），由终端记录的 `report.app`（`claude-code`）或 `program.key`（`pi`、`claude`、`codex`）定（`chat::harness_of`）；能定出来就能读成对话（`readable`、`readable_record`）。终端里换了 harness 就从头读新的会话。
- 找文件（`transcript::find(there, harness, label, cwd)`，在 agent 那台机器上跑一段 sh）：标签 `alma.session` 是 `<harness>:id:<id>` 时按 id 找，标了但还没写出文件就当没有（不拿最新的顶替）；别的 harness 的标签当没标。都没有时：Pi 照旧；Claude Code 取 `~/.claude/projects/<cwd 里非字母数字都换成 ->/` 下最新的 `.jsonl`；codex 取 `~/.codex/sessions` 下两天内改过、第一行 `"cwd":"<cwd>"` 对得上的最新 `rollout-*.jsonl`。
- Claude Code 的文件：一行一个条目，按 `uuid` / `parentUuid` 串成链，和 Pi 一样从最后一条往回找当前分支；一个回答的每块（文字、工具调用）各是一条；没有 `uuid` 的行（发给 API 的请求、设置、快照）、子 agent 的（`isSidechain`）、它自己加的（`isMeta`、压缩后的摘要 `isCompactSummary`）、包着的命令输出和通知（`<local-command-stdout>`、`<system-reminder>`、`<task-notification>` 等）都不显示。压缩边界 `compact_boundary` 的 `parentUuid` 是空的，接着它的 `logicalParentUuid` 往回找，显示成「已压缩」。`[Request interrupted by user…]` 是「已停止」，`isApiErrorMessage` 是失败。打的命令（`<command-name>`）显示成打的样子。工具名 `Bash`、`Read`、`Write`、`Edit`、`MultiEdit` 当成 Pi 的小写名，`file_path`、`old_string`、`new_string` 当成 Pi 的 `path`、`oldText`、`newText`；一条里给回好几个结果。
- codex 的文件：一行一条记录，没有链，按行序；显示 `response_item` 里的消息、工具调用和结果。codex 加进用户轮的环境说明（`<environment_context>`、`# AGENTS.md`、`<permissions` 等）和 developer 消息不显示，推理不显示。`exec` 工具跑的脚本里是一条 `tools.exec_command({cmd:"…"})` 时显示成这条命令（`bash`），结果取 JSON 里的 `output`，`exit_code` 非 0 算失败；`shell` / `exec_command` 的参数数组 `["bash","-lc","…"]` 显示成那行命令；`apply_patch` 显示成 `patch` + 文件名。`event_msg` 只认 `turn_aborted`（已停止）和 `error`（失败），`compacted` 是已压缩。
- 发消息、附图、叫停和 Pi 一样（core 的 `terminal.send`、`terminal.put`、`terminal.interrupt`）；`<hc from>` 是「来自 {名字}」的卡片；投递信封按原文显示成一条你说的话（桌面版把它画成事件卡片，S1 随桌面版删了）。只有 Pi 有的：改一条发过的消息（回到它之前，`rewind`，别的 harness 点「编辑」提示「只有 Pi 的消息能在这里改；请重新发一条。」）、`/` 命令补全（输入框占位字也去掉「/ 用命令」）、状态栏（只读 Pi 的屏幕）。找不到文件时写「没找到它的会话文件。」和「看终端」按钮。

## 7. 记忆与演化

- 每个 bot 的身份和记忆就是 `~/.yonder/bots/<名字>/` 里的 `SOUL.md` 和 `MEMORY.md`（S1）。起来时 `bot exec` 把两个文件的当前内容和绝对路径放进系统提示词（2.6）；bot 运行中随时直接改，不用审批，下次启动生效。Yonder 不替它写、不覆盖、不整理。
- 一次性 bot（`kind = "oneoff"`）不写记忆；上下文里叫它把值得记的写进回报。
- 历史：home 可以由用户放进 git，Yonder 不跑 git。
- 不做：每天自动整理（2026-11-28 再次确认）、记忆搜索（没有 `yonder memory search`）、改动审批（2026-11-29 定）。`MEMORY.md` 超过 64 KiB 时（K1）：启动时上下文里叫它先自己瘦身，`bot check` 给一条 warning（`MEMORY.md is <n> KiB, over 64 KiB; it is asked to trim it at its next start`，不算错、不挡启动）；只提醒，Yonder 不删改。不投信封：大小只在启动时要紧（那时才整个进系统提示词），启动时说就够了，不用在台账里记「提醒过没有」，也不往可能已经回到 shell 的终端里敲字。
- Nowledge 只作为可选身份：`bot.toml` 有 `memory_id` 时，起 bot 时带上 `NMEM_AGENT_ID=<memory_id>`，别的不接。Yonder 不依赖 Nowledge，没有它一切照常。

## 8. 里程碑

| 包 | 内容 | 状态 |
|---|---|---|
| M1a | `yonder task`、`yonder remind`（含带检查的提醒）、`ledger.db` | 已完成 |
| M1b | `yonderd`：到点投递、检查、投递状态机、`ctl status`、`ctl service-plist` | 已完成 |
| D1 | 桌面版：`Yonder.app`、钥匙串存密钥、本地时区、桌面默认值和菜单、右键菜单 | 已完成（S1 删掉，桌面用 Herdr） |
| S0 | 本文和仓库根 `AGENTS.md` | 已完成 |
| B1 | bot 定义格式、`bot new/ls/show/check`、`~/.yonder` 目录 | 已完成 |
| B2 | `bot sync`、`yonder manual` | 已完成 |
| B3a | `bot start/status/stop/session/env set`、`bot check --live`、`bot exec`、`bot_runs` 状态机 | 已完成 |
| B3b | `bot pause/resume/reset/rm/diagnostics`、`yonder log`、`bots.log`、暂停标记（迁移第 5 步） | 已完成（监视和自动拉起没做，未排期） |
| B5 | `yonder handoff`、`handoff ls`、`handoff prompt`、yonderd 投交接（迁移第 6 步） | 已完成 |
| B4 | App 里的 bot 页（列表、状态、启动、叫停、暂停、恢复）；交接卡在 `sending` 超过 10 分钟记 `lost`（迁移第 7 步） | 已完成（S1 删掉） |
| Y1 | `yonderd` 并进 `yonder`，成为 `yonder daemon`；plist 跑 `[yonder, daemon]`；`ctl status` 写 `daemon:`；锁和日志文件名不变 | 已完成 |
| B6 | `bot.toml` 的 `labels`：起终端时一并打上（本机和远端），`bot show` 显示，`bot new` 给注释示例 | 已完成（B6 done） |
| B7 | 常驻 codex / pi / claude bot 自动认会话 id（start / resume / reset 之后、status、pause / stop 之前），认不准不记，`bots.log` 记 `captured` / `ambiguous` | 已完成（B7 已完成） |
| D2a | 桌面版本机直连：「这台 Mac」起 `hc connect` 不走 SSH，第一次打开直接进它的工作区，SSH 页挪到「设置 → 添加电脑」；macOS 上「跟随系统」按首选语言判中文；桌面文案不说手机 | 已完成（S1 删掉，桌面用 Herdr） |
| U1 | 桌面三栏骨架和名册：左栏总管、常驻成员、进行中的一次性 bot，几何眼睛头像表达状态；中间主区和页头；窄于 760pt 名册成抽屉；⌘1..⌘9；桌面色板和字阶 | 已完成（S1 删掉，桌面用 Herdr） |
| U2 | bot 的主区：对话优先，没在运行 / 启动中 / 已暂停 / 失败各有空态和那一个按钮；页头「对话 / 设置」页签、「叫停」；终端三级可见（页头按钮、右侧预览、接管再交还） | 已完成（S1 删掉，桌面用 Herdr） |
| U3 | 时间线：对话改成文档流（不用气泡、居中 680），提醒、交接、跨 bot 回报渲染成卡片 | 已完成（S1 删掉，桌面用 Herdr） |
| U4 | 右栏：需要你处理、进行中、提醒与盯梢；原地确认 | 已完成（交接面板、机器断连没做）（S1 删掉，桌面用 Herdr） |

2026-11-28 按「Grok Bot 形态」排的 C1、L1 做完了（C1：Claude Code、codex 的会话读成对话，见 6 节；L1：总管是一个 bot，S1 删掉）。2026-11-29 改按 1.1 的需求重排（顺序即优先级）：

| 包 | 内容 | 状态 |
|---|---|---|
| S1 | 收窄到 herdr 之上：删掉任务、交接、总管、bot 起停 / 暂停 / 重置 / 删除 / 状态 / 会话 / 诊断、`bot sync` 和工作目录里的 `AGENTS.md`；提醒属于 bot、各投各的终端（迁移第 8 步）；每个 bot 有 `SOUL.md`、`MEMORY.md`，由 `yonder bot templates` 写的 hc 模板起，`bot exec` 把它们放进 pi / Claude Code / codex 的系统提示词、给终端打 `yonder.bot` 标签；第一版只做本机 bot；app 跟着清理：只出 Android，桌面版、D2a、总管页签、bot 页删掉，对话页从 Agents 列表进（见 6 节） | 已完成 |
| K1 | `MEMORY.md` 超过 64 KiB 时启动就叫它瘦身、`bot check` 警告（只提醒，不整理；原计划投信封，改成启动时说，理由见第 7 节）。原计划的「会话太长或续不上时换新会话」作废：S1 每次启动都是新会话，会话内太长是 harness 自己压缩 | 已实现 |
| I1 | 个人助理接 Telegram 或 Discord（可配置，由一个 bot 来接，如 nova）：长轮询只往外连、只收 owner 的账号、token 进钥匙串；收到的投进它的终端，它用一条命令回消息 | 计划，不急 |
| G1 | 多个 bot 编成组、互相配置沟通；远端 bot 回报要经本机中转（hc 只让远端终端发回启动它的那个，见 9.1）；来回失控时叫停 | 计划，不是最高优先级 |
| R2 | 远端机器上的 bot：`SOUL.md` / `MEMORY.md` 怎么带过去、改了怎么回写（`HC_TERMINAL_ID` 能把远端终端的 parent 设成本机终端，见 9.1） | 计划 |

不做：桌面客户端（桌面用 Herdr）、Herdr 桌面 mod（2026-11-29 定，先不做）、台账页、桌面管理页、记忆每天自动整理、改动审批。

## 9. 已实测与待验证

### 9.1 已实测

- S1 删掉的功能（任务、交接、总管、bot 起停 / 暂停 / 重置 / 删除 / 状态 / 会话 / 诊断、认会话、`bot sync`）下面的实测记录留作历史，对应的测试已随代码删掉。
- S1：`exec::tests`（`each_harness_gets_its_context_its_own_way`、`the_context_says_who_it_is_and_where_its_files_are`、`templates_run_bot_exec_and_are_known_by_their_mark`、`cwds_are_a_persistent_bots_own`、`the_login_shell_gets_each_argument_whole`、`a_memory_over_the_limit_is_to_be_trimmed`）；`bot::tests::a_memory_over_the_limit_is_warned_of`（K1）；`daemon::tests::each_bot_gets_its_own_and_none_waits_for_a_bot_gone`、`firing::tests::deliveries_go_once`（各 bot 的、bot 没了记 lost、没有归属的只本机通知）、`store::tests::what_waited_for_the_lead_is_lost_at_version_8`、`hc::tests::runs_the_program_it_is_given`（按 `yonder.bot=<名字>` 找、`hc label`）；`crates/yonder-cli/tests/cli.rs` 的 `yonderd_delivers_each_to_its_bot`、`bots_get_hc_templates_that_run_bot_exec`、`bot_exec_gives_the_harness_its_context`（假 pi 收到 `--model`、`--append-system-prompt <home>/run/ops.md`、`YONDER_BOT`、cwd；假 hc 收到 `label t5 yonder.bot=ops where=homelab`；上下文文件 0600）、`env_values_go_from_the_keychain_to_the_bot_only`、`harnesses_are_found_by_the_login_shell`、`bot_exec_finds_hc_where_it_is_installed`（PATH 里没有 hc、没有 `YONDER_HC`，hc 在 `~/.local/bin`；不修时报 `cannot run hc`，和本机真实终端里一样）。app（S1）：`app/tests/app.rs` 的 `a_pi_agent_is_talked_to_as_a_conversation`（原来的总管 Pi 测试改成从 Agents 列表点进对话页，另加切到终端再切回；通知点进去回到对话页）、`a_claude_code_agent_is_talked_to_as_a_conversation`（原来桌面版的 Claude Code bot 测试改到手机的对话页），`notes::tests::only_what_matters_comes_over_the_page`（「只提醒要紧的」不再有总管那一条：只剩在等人的）。
- S1 真实冒烟（2026-11-29，本机，pi 交互模式 + 自部署的 27B 本地模型）：`hc run -- <yonder> bot exec <一次性 bot>` 起来后，pi 启动画面的 `[Context]` 列出 `<home>/run/<名字>.md`；终端打上了 `yonder.bot=<名字>`（先修了上面 hc 找不到的问题）；不用工具问它，答对自己的名字和 `SOUL.md`、`MEMORY.md` 的绝对路径；它在自己终端里 `yonder remind set … --in 1m`，提醒自动归它（`YONDER_BOT`），到点 daemon 按标签投回它的终端（`sent … to <名字> at <地址>`），它认出了信封；它往自己的 `MEMORY.md` 写一行，重启后新会话不用工具就答出写的内容。试完删掉了测试建的文件。codex 0.172 交互模式（临时建的持久 bot，`args` 带 `--dangerously-bypass-approvals-and-sandbox`）同样三项都过：`-c developer_instructions=` 读到了，不用工具答对名字和两个路径，自己设的提醒不带 `--to` 归它、投回它的终端，它往 `MEMORY.md` 写的一行重启后答得出。Claude Code 的交互模式没试（定了不测）。
- K1 真实冒烟（2026-11-29，本机，pi 交互模式 + 自部署的 27B 本地模型）：临时持久 bot 的 `MEMORY.md` 填到 71740 字节（一条要留的暗号加几百行过时流水账），`bot check` 报 `MEMORY.md is 71 KiB, over 64 KiB; …`；起来后只发一句「你好，开始吧」，它先改了自己的 `MEMORY.md`：删掉流水账，剩 354 字节，暗号留着。它还自己设了一条提醒（description 里写着「冒烟」），手动取消了。试完删掉了这个 bot。
- S1 装到本机（2026-11-29）：真实台账从第 7 版迁到第 8 版，`ctl status` 0 pending、0 lost，daemon 经 `launchctl kickstart -k` 换上新二进制后照常一轮 15 秒；`bot templates` 写的模板被真实 hc 0.1.22 的 `hc templates` 列出（`command` 是 `exec '<yonder>' bot exec <名字>`），别人的模板（符号链接）原样留着、报 `templates_incomplete`，远端 bot 报 skipped。迁移旧 bot：`AGENTS.md` 改名 `SOUL.md`，一次性 bot 把旧 `template.md` 去掉 frontmatter 的正文当 `SOUL.md`，旧文件和工作目录里 `bot sync` 生成的 `AGENTS.md` 挪进 home 外的备份目录。
- S1 实测（2026-11-29，本机）：三家把一段写着暗号的文字当系统提示词，一轮不用工具就答出暗号：`pi -p --append-system-prompt <文件>`（本地模型）、`claude -p --append-system-prompt-file <文件>`（Claude Code 2.1.323）、`codex exec -c developer_instructions="…"`（codex-cli 0.172.0；`-c model_instructions_file=<文件>` 也行，但它替换 codex 自己的说明，所以用前者）。hc 0.1.22 的模板：只读 `$HOME/.config/herdr-core/templates`，设了 `XDG_CONFIG_HOME` 也不看；frontmatter 多一个 `generated-by: yonder` 照样列出、能起；正文为空时，不带 task 起什么都不发，带 task 只发 task（`first_message.sent: true`）。`hc --skill` 写明模板把正文和 task 拼成第一条消息、codex 必须带 `--no-daemon`、`$HC_TERMINAL_ID` 是终端自己的地址；`hc label <t> <k=v>...` 一次设多个。试的终端都在隔离的 HOME 里起、用完 `hc server stop` 停掉那个隔离 core，真实 hc 没动。
- 任务和提醒的增删改查、`--json`、错误一行：`crates/yonder-cli/tests/cli.rs` 的 `task_list`、`reminder_due_snooze_cancel`、`bad_input_is_one_line`。
- 检查失败不建、检查看不到密钥类环境变量、基线先脱敏再截断：`failing_check_is_not_stored`、`check_does_not_see_secrets`、`baseline_is_masked_before_it_is_cut`。
- 一次性提醒只投递一次、周期提醒往后挪、检查变化和第三次失败各投递一次：`yonderd_fires_a_one_off_once`、`yonderd_moves_repeats_on`、`yonderd_tells_a_changed_check`、`yonderd_tells_the_third_failure_once`。
- 找不到总管时投递留着、之后只补发一次：`yonderd_keeps_what_it_cannot_deliver`，以及 M1b 验收第 6 条。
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
- `Yonder.app` 能打包、签名能过 `codesign --verify --deep --strict`、二进制里没有 `/User` 开头的家目录路径：D1 验收第 2–3 条。D1 验收第 4 条只验证到进程起来（`pgrep` 找到）、让它退出后进程没了；没有截图。
- `bot sync`：推送内容的格式、再同步 `unchanged`、拉回 `MEMORY.md` 和目标没有时不动本地、手改后 `drifted` 不覆盖和 `--force`、远端经 hc、hc 出错只让那个 bot `failed`、oneoff 跳过和不合法的报 error、`--dry-run` 不写文件不改台账也不建台账：`crates/yonder-cli/tests/cli.rs` 的 `bots_sync_to_where_they_work`、`a_dry_run_makes_no_ledger`，`crates/yonder-core/src/sync.rs` 的单元测试，以及 B2 验收第 3–9 条。这些都用假 hc（`tests/fake-hc.sh`，文件在 `$FAKE_HC_ROOT/<machine>/` 下）。
- 本机目标不跟随符号链接、`cwd` 不存在时不建：`sync::tests::local_files_are_never_followed`；`--dry-run` 的只读台账：`store::tests::remembers_pushes_and_reads_without_writing`。
- `yonder manual` 的行数和必须有的内容：`the_manual_is_for_agents`，B2 验收第 2 条。`cwd` 不合法时 `bot check` 报 error：B2 验收第 10 条，`bot::tests` 里的断言。
- 真实 hc（0.1.22）的 `hc file` 输出，B2 时只读实测（写只写在自己建的 `/tmp` 临时目录，用完删掉）：`read --json` 在 stdout 打一行 `{"first","last","lines","text"}`；错误在 stderr 打 `{"error":{"kind","message","hint"}}`：文件不存在 `not_found` 退出 3（父目录不存在也是），机器不认识 `machine_unknown` 退出 4，路径是目录 `invalid_params` 退出 6，不是 UTF-8 `not_text` 退出 1；超过 8 MB 只给前面一段、仍退出 0，`last` 小于 `lines`；`write` 读 stdin、建缺的目录，打 `{"bytes","path"}`。在一台真实的远端机器上只读过不存在的路径：带 `--on` 的相对路径确实从那台机器的家目录算起，报 `not_found`。`yonder bot sync --dry-run` 用真实 hc 跑过一个远端 bot（`cwd` 不存在、没有 `AGENTS.md` 要推）：输出 `MEMORY.md missing`；机器名不对时 `failed`，原因里没有 hc 的 hint。
- bot 起停：本机和远端的 run 参数、`--label yonder.bot=`、会话参数、就绪后发第一条、`already_running`、`stop` 发 `interrupt`、终端没了记 `gone` 和 `not_running`、远端有 env 拒绝、已知对话框和 `blocked` 立即失败不发消息、超时失败、oneoff 要 `--cwd` 和 `--task`、`starting` 卡住后被 `status` 记成 `failed`、hc 调不通时显示 `unknown` 不改台账、远端启动检查归因：`crates/yonder-cli/tests/cli.rs` 的 `bots_start_get_ready_and_stop`、`bots_elsewhere_resume_their_session`、`starts_that_cannot_get_ready_fail_and_say_why`、`a_start_cut_short_is_failed_later`、`oneoff_bots_get_a_place_and_a_task`，`botrun::tests`，`store::tests::runs_move_only_from_where_they_are`、`keeps_sessions_apart_from_runs`，以及 B3a 验收第 3–11 条。这些都用假 hc（`tests/fake-hc.sh`）。
- 登录 shell 包装：每个参数原样到达（含空格、`$`、引号、反引号、`*`）：`botrun::tests::the_login_shell_gets_each_argument_whole`；只有登录 shell 的 profile 里才在 PATH 上的 harness，`check --live` 找得到（没有那个 profile 时报找不到），`bot start` 起得来、参数原样：`harnesses_are_found_and_run_by_the_login_shell`（测试里 `SHELL=/bin/sh`，profile 经 `$ENV` 读）；model 映射：`botrun::tests::models_go_after_the_session`，B3a.1 验收第 3 条。
- 真实 hc 起 `pi`（B3a.1 验收第 4–5 条，本机，临时 home，模板为空、不发消息，用完 `hc kill` + `hc rm`）：`bot check --live` 在 hc exec 的登录 shell 里找到 `pi`，退出 0；`bot start` 3 秒内 `ready`，hc 报 `"status":{"app":"pi","state":"idle"}`；`bot status` 是 `ready`。harness 换成不存在的名字时 `check --live` 退出 1。B3a 时同样的起法因为终端 PATH 太短报 127。
- 暂停、恢复、重置、删除、诊断、日志（B3b）：暂停时 interrupt 再 kill、记 `gone`/`paused`、会话保留、再 pause 不调 hc、暂停着 `start` 报 `bot_paused` 不调 hc、`resume` 续会话和 `not_paused`、`reset` 没 `--yes` 不改东西、有 `--yes` 杀旧终端清会话、新 run 不续会话、第一条带近况包、`diagnostics` 不含文件内容、`rm` 在跑拒绝、挪进 `.trash`、台账忘掉、`log --bot` 按整词：`bots_pause_resume_reset_and_go_to_the_trash`；近况包的转义和 4096 字节按 UTF-8 截断：`botrun::tests::recaps_carry_the_start_of_memory_untrusted`；暂停标记不随 run 变、`forget_bot` 只删这个 bot：`store::tests::pauses_are_the_owners_and_bots_can_be_forgotten`；钥匙串只看有没有、删条目：`keychain::tests`；以及 B3b 验收第 2–7 条（含 env 的 `set`、诊断和日志里没有密钥值、`rm` 删掉测试条目）。都用假 hc。
- yonderd 偶发起不来（B3a.1 验收时 `yonderd_runs_alone_and_stops_on_sigterm` 报 `yonderd never started`）：原因是锁，不是慢。测试一边循环 `yonder ctl status`，一边等 yonderd 起来；`ctl status` 的 `running_pid` 拿共享锁看有没有人占，yonderd 恰好这时拿独占锁就失败、报 `already_running` 退出，测试等满 10 秒。手工复现：一边死循环 `ctl status`，一边起 yonderd，30 次里 2 次起不来。改成拿锁失败时 250 毫秒内重试（见第 4 节）后 60 次 0 次；`daemon::tests::a_look_at_the_lock_does_not_stop_a_start`（别人拿着共享锁 50 毫秒时 `acquire` 仍成功；把重试时限改成 0 它就失败）。测试的时限没改。
- B3b 的真实 hc 冒烟（本机，临时 home，harness `pi`，模型是自部署的那个，模板为空，除了 `reset` 自带的近况包不发别的，用完 `hc kill` + `hc rm`）：B3b 验收第 10 条，builder 跑过一次（没带 model），nova 在 `7d92e2f` 上又跑了一次（带 model，另外确认过 hc 记下的 argv 里有 `--model`）。两次都是：`bot start` → `ready`（pi 起来后 hc 报 `idle`）；`bot pause` → 终端 `"state":"finished"`，`bot status` 是 `paused`；`bot resume` → 新终端 `ready`；`bot reset --yes` → 旧终端结束、新终端 `ready`，近况包写的是没有 `MEMORY.md`；最后 `pause` 退出 0；hc 里不留 smoke。
- 交接（B5）：拒收（空、超过 200 KiB、oneoff）不存、prompt 的内容、没在跑时等着、`bot start` 就绪后在第一条之后投、`working` 时等 yonderd 在 `idle` 时投且只投一次、暂停时等到 `resume`、hc 超时记 `lost` 不重发、打字前拒绝的留着下轮投一次、`reset` 后不重投、`handoff ls`、`bots.log` 里的行：`handoffs_go_once_when_the_bot_is_free`；正文的取舍和脱敏、信封转义、状态机只从来源状态走、发送进程不在了记 `lost`、`bot rm` 后等着的记 `lost`：`handoff::tests`；以及 B5 验收第 2–9 条。都用假 hc。
- env 注入：值从 stdin 进钥匙串（`.test` service）、未声明和保留名拒绝、带换行拒绝、`bot exec` 缺值不起、起起来的进程拿到值和 `NMEM_AGENT_ID`、假 hc 日志里没有值、run 行走 `bot exec`：`env_values_go_from_the_keychain_to_the_bot_only`、`keychain::tests::keeps_and_gives_back_values`（用完删掉条目），B3a 验收第 2–3 条。
- 真实 hc（0.1.22）上 B3a 时实测（只起自己的 `sh -c 'sleep …'` 临时终端，用完 `hc kill` 加 `hc rm`；没起 codex、pi、claude，没给别的终端发消息）：`run --bg --json` 打印 `{"address","agent","cwd","name","state","turn"}`；`get --json` 的 `status` 对 sh 是 null，`screen` 字段是 `"exact"`（保存方式，不是文字），屏幕文字要 `read --json` 的 `text`；`status.state` 的取值按 `hc schema` 是 idle、working、done、blocked、error；终端结束后 `get` 是 `"state":"finished"`，带 `exit_code`、`reason`；`interrupt --json` 对活着的终端打印 `{"key":"ctrl+c","outcome":"unknown"}` 退出 0（sh 里的 trap 确实收到了 INT），对结束了的报 `finished` 退出 11；`ls --json --label` 只列带这个 label 的；`rm` 打印 `{"removed":…}`；`exec` 不带 `--json` 时退出码就是程序的，带 `--json` 时退出 0、码在 `code` 里、输出 base64。在一台真实远端机器上起过 `sh -c 'pwd; sleep 4'`：`--cwd .`、`--cwd ..` 从那台机器的家目录算起；`--cwd '~'` 和不存在的目录都让 `run` 报 `spawn_failed`。
- 钥匙串在 hc 终端里能读到：在本机真实 hc 起的 sh 终端里跑 `security find-generic-password -s dev.yonder.bots.test … -w`，拿到了值（条目由 `security` 自己建，用完删掉）；同时看到终端的环境变量名来自 hc core（有 `HOME PATH USER`、`HC_TERMINAL_ID` 等，没有调用者的 `YONDER_HOME`）。
- 交接卡在 `sending`：发送进程看起来还在时，认领正好 10 分钟还不动，超过就记 `lost`、不能再认领：`handoff::tests::a_send_stuck_too_long_is_lost`。
- bot 页的数据类型和 CLI 的实际输出一致（几个 bot、坏定义、ready 带地址和会话、paused）：`crates/yonder-cli/tests/cli.rs` 的 `the_app_reads_what_bot_ls_and_status_print`；合并和跳过登录 shell 前缀：`yonder-model` 的 `bots::tests`。
- 登录 shell 包装的参数原样到达：`app/src/bots.rs` 的 `yonder_runs_in_the_login_shell_with_its_arguments_whole`；失败时取 yonder 的行不取 shell 的：`a_failure_says_yonder_s_first_line_not_the_shell_s`。
- bot 页（headless，隔离 core + 测试 SSH 电脑，登录 shell 的 `.profile` 把假 `yonder` 放上 PATH，假 yonder 记下收到的 argv）：各状态和坏定义的显示、详情里的地址和会话、坏定义没有按钮：`bots_are_listed_with_their_state`；四个动作各跑对的 argv、之后重读列表、没有别的调用：`bots_start_stop_pause_resume_run_yonder`；失败时只显示 stderr 里 yonder 的第一行：`bots_say_what_yonder_said_when_it_fails`；PATH 上没有 yonder 时的提示、不露 127 和 not found：`bots_say_when_yonder_is_not_there`；中文界面、列表和详情里没有 reset / rm（及重置、删除、移除）、没有任何对话框：`bots_have_no_reset_or_rm`。
- 没有 yonder 时 `/bin/sh -lic` 的实际表现（本机手工跑）：stderr 先打 `sh: no job control in this shell`，再打 `yonder-app: exec: yonder: not found`，退出 127。
- `yonder daemon`（Y1）：原 yonderd 的测试全部改成起 `yonder daemon`，断言没放松（`ctl status` 的 `yonderd:` 改成 `daemon:`，`already_running` 还要带 `yonder daemon pid`）；plist 的 `ProgramArguments` 正好是这个 yonder 的真实路径加 `daemon`：`service_plist_runs_this_yonder_as_the_daemon`，`service::tests::plists_run_the_daemon_with_a_short_path`。
- 新台账被两个进程同时打开（Y1 打回时查到）：`yonderd_runs_alone_and_stops_on_sigterm` 在 Y1 的 `d88e537` 上单独跑 10 次失败 9 次（`ctl status` 报 `database is locked`，或者后台进程自己在 `Store::open` 报同样的错、退出 1，测试就等成 `the daemon never started`），在 base `8ee1a87` 上 10 次 0 次。原因不在后台进程，在 `Store::open`：新建的库是回滚日志模式，`PRAGMA journal_mode = WAL` 要拿排他锁，两个连接都拿着共享锁时 SQLite 为了避免死锁直接返回 BUSY，不走 `busy_timeout`。base 上也有这个竞争，只是 yonderd 和 yonder 是两个二进制、启动快慢不一样，很少撞上；合成一个二进制后两边几乎同时起，就经常撞。修法：只对这一步，BUSY 时每 5 毫秒再试，最多到打开的等待时限（`OPEN_WAIT` 5 秒，和 `busy_timeout` 同一个值，没加大）；WAL 一旦被谁设上就是持久的，后面的连接不再要排他锁。`store::tests::a_new_ledger_opened_at_once_opens_for_all`（4 个线程同时打开同一个新台账，40 轮；修之前第 0 轮就失败，失败的步骤经临时打点确认是 WAL 那一步）；修之后 `yonderd_runs_alone_and_stops_on_sigterm` 单独连跑 20 次 0 失败，手工脚本（新 home 里起 `yonder daemon`、同时死循环 `ctl status`）20 轮 0 失败、后台进程没有一次起不来。
- 输出被截断：`output_cut_short_is_quiet`（输出超过管道容量、读端先关）；不改时它报 `failed printing to stdout: Broken pipe`。
- bot 的 `labels`（B6）：顺序保留、value 里的 `=` 和空格 `/`、16 项和 64 字符 key 和 256 字节 value 的上限可以：`bot::tests::labels_are_kept_in_order`；没有 `=`、空 key、空 value、大写和 `.` 开头和带空格的 key、`yonder.` 开头、value 有换行和制表、重复 key、17 项、不是数组、数组里有非字符串、257 字节、65 字符 key 都是 error：`bot::tests::wrong_labels_are_errors`；`bot start`、`resume`、`reset` 的 run 参数依次带 `yonder.bot=` 和各个标签、`bot show` 和 `--json`、去掉后 `-` 和空数组：`bots_carry_their_labels_to_their_terminals`；`check` 的 error 原文、`start` 报 `bot_invalid` 不调 `hc run`：`wrong_labels_keep_a_bot_from_starting`；远端 bot 也带：`bots_elsewhere_carry_their_labels_too`。都用假 hc。
- 认会话（B7）：三种文件头的解析（codex 第 1 行带几 KB 的 `base_instructions`、没有 `payload.id` 用 `session_id`，pi，claude 的 cwd 在第 4 行、中间有非 JSON 行）：`session_find::tests::the_three_headers_are_read`；坏 JSON、类型不对、缺字段、时间不是 RFC3339、claude 前 10 行有两个 `sessionId`：`wrong_headers_are_none`；RFC3339（小数秒、`±HH:MM`）、id 合法性（`bad;id`、`-a`、`../a`、129 字符、非 ASCII 都不行）、pi 目录名：`times_and_ids`；cwd 不等（子目录、父目录、末尾 `/`、大小写）、早 3 秒不算早 2 秒算、两个候选、同一 id 两个文件、别的 bot 已占用：`only_one_that_counts_is_taken`；harness 按文件名认、pi 带 `--session-dir` 不认：`harnesses_are_known_by_their_file_name`；远端脚本在真 `/bin/sh` 上跑（临时 HOME）、输出解析、cwd 不在退出 10：`the_script_finds_the_newest_heads_there`、`what_the_script_there_prints_is_read`。CLI（临时 `HOME`、假 hc）：本机 codex 的文件在 start 中途出现、start 结束时已认到并记 `captured`，resume 带 `codex resume <id>`；pi 起完才出现、一次 `status --json` 认到；claude 起完才出现、`pause` 时认到；启动前一小时的旧文件和子目录的文件不认；本机 bot 不调认会话的 `hc exec`：`bots_here_find_their_sessions`。远端 codex 经 `FAKE_HC_EXEC_REMOTE` 在 `status` 时认到、之后的 `status` / `status --json` 不再调 `hc exec`；`FAKE_HC_EXEC_CODE=7` 时 `status --json` 退出 0、合法；两个候选时 `status` 不记、`pause` 记 `ambiguous:2`；手动设的会话不被覆盖：`bots_elsewhere_find_their_sessions_and_none_is_written_over`。假 hc 的 `file read` 支持 `--offset` / `--limit`，`exec --on` 支持 `FAKE_HC_EXEC_REMOTE=1`（手工核对过切片和 `first`/`last`）。CLI 测试起的每个进程先清掉假 hc 的开关（`FAKE_HC_EXEC_CODE`、`FAKE_HC_EXEC_REMOTE` 等），只用测试自己设的：B7 验收脚本第 7 条 `FAKE_HC_EXEC_CODE=7 Y …` 里 `Y` 是 shell 函数，macOS 的 `/bin/sh`（POSIX 模式的 bash）在函数调用后保留这个赋值，第 8 条的 `cargo test` 就继承了它，远端 bot 的 `start` 检查全失败（不清时 4 个测试失败，其中 3 个是 B6 已有的）。
- 桌面版本机直连（D2a）：`herdc-ssh` 的 `local::tests`，全用假 `hc` 脚本：登录 shell 先打印别的字、再打印 hc 的路径时找得到，`hc connect` 握手成功，客户端丢掉后子进程退出：`hc_found_by_the_login_shell_says_hello_and_ends_with_the_line`；登录 shell 找不到时按顺序试几个位置（不存在的、不能执行的跳过），都没有是 None，shell 本身不存在也一样：`hc_not_in_the_shell_is_looked_for_in_the_usual_places_or_is_not_there`；`hc connect` 被杀后连接变成断开、再起是新的子进程，不是 core 时报它 stderr 的话，程序不存在报 `Start`：`an_hc_that_ends_loses_the_line_and_one_that_is_no_core_is_said`。headless（os 设成 macOS，界面中文）：storage 为空时直接进这台 Mac、没有密码框，找不到 hc 时显示中文提示；hc 出现后（假 hc 脚本 exec 测试用的隔离 core 的 `connect`）连上、`还没有空间`；杀掉那个 `hc connect` 后 15 秒内起了新的、连上；设置里没有「编辑连接」，「添加电脑」进 SSH 页；storage 里没有 `phone.*`（没生成 SSH 密钥）：`app/tests/app.rs` 的 `a_mac_opens_on_itself_without_ssh_and_reconnects`。语言判定：`i18n::tests::the_system_s_language_is_its_first_preferred_on_a_mac`（en-CN 加首选 zh-Hans-CN 是中文，手机看 locale，本机 CoreFoundation 读得到首选语言）。`hc connect` 读到 stdin 的 EOF 就退出：本机 hc 0.1.22 在临时 session 里手工试过（FIFO 开着时子进程在，关掉 2 秒内没了）。包里 `NSLocale.currentLocale` 是 `en_CN`：同样 Info.plist 的 Swift 小程序实测（见 D2a 的「语言」）。
- Android 没坏：D1 验收第 6 条（`app/apk.sh --debug` 退出 0）和 `app/tests/app.rs` 的 headless 测试。

- 桌面三栏和名册（U1）：纯函数单测 `shell::tests`（`breakpoint_docks_the_roster_from_760pt`、`narrow_window_turns_the_roster_into_a_drawer`、`shortcut_keys_go_to_the_lead_the_members_and_settings`、`roster_lists_persistent_bots_but_the_lead_and_one_off_bots_at_work`、`avatar_state_of_a_bot_follows_its_terminal_while_ready`）、`avatar::tests`（`avatar_color_is_the_same_for_the_same_name`、`avatar_face_says_the_state`）。headless（macOS、中文、1240×820，假 yonder）：名册列出总管和 6 个常驻、每个头像的状态、坏定义不列、没有「进行中」、没有 phone / 手机 / 空间页签 / 密码框，默认主区是选主 Agent；点 ops 主区是详情、按「叫停这一轮」跑了 `bot stop ops`；600 宽时名册没了、「名册」按钮打开抽屉、点 trainer 后抽屉关上；把 `ls.json` 改坏后名册出灰字、ops 还在：`app/tests/app.rs` 的 `desktop_roster_lists_bots_with_their_faces_narrow_in_a_drawer`。真窗口：`nsh test --target macos` 起开发宿主，连一个隔离的 hc session（假登录 shell 只给出包了 `HC_SESSION`、`HOME` 的 hc，假 yonder 给 ops / trainer / watcher / scout），截了宽屏、选中 bot、600 宽抽屉、深色、终端工作台几张图，名册、头像、副标题不折行，「名册」按钮不折行。锁屏时窗口的 lifecycle 是 `Background`（实测，`nsh test -v` 日志），所以 B4 bot 页之前在 `--target macos` 下停在「正在读取 bot…」：bot 页和名册都只在不是 Background 时读，截图时临时去掉了这个条件（没提交）；锁屏下点击能送到（日志看到 `go` 被调用），但画面要过几秒才重画，截图要多等。
- 右栏（U4）：`panel::tests`（`the_column_shows_beside_from_1100pt`、`needs_you_holds_who_failed_or_asks_at_work_who_works`、`ledger_times_read_as_utc`、`reminders_say_how_often_and_how_their_check_stands`）。headless（macOS、中文、假 yonder 加了 `remind ls`）：1240 宽有右栏；flaky 出现在「等你处理 · 1」、trainer（暂停）不在；「重试启动」跑了 `bot start flaky`；两条提醒、等宽的检查命令、「检查失败」、「每天 09:00 · 下次 …」「每 5m · 下次 …」；「推迟 1 小时」跑了 `remind snooze R-0001 --by 1h`；「取消」在行里问、「保留」后没跑、「确认取消」跑了 `remind cancel R-0002`；全程没有弹窗（`Bots` 遇弹窗就失败）；1000 宽右栏没了、铃铛按钮打开浮层、换选中后关上：`desktop_right_column_needs_you_and_reminders`。真窗口（`nsh test --target macos`，隔离 hc session，假 yonder 给 3 条提醒、一个自称工作中 pi 的真 `sh` 终端当 ops；开发宿主的窗口是 Background，截图时临时去掉了读列表的 lifecycle 条件，截完改回）：1320 宽浅色、点「取消」后行内确认、深色、1000 宽铃铛琥珀「1」和浮层、ops 的终端预览占了右栏的位置，逐张看过。假 pi 在终端里提问后右栏出现「ops is waiting for you」，「接管终端」后是终端接管、右栏不显示：`desktop_conversation_shows_deliveries_and_other_agents_as_cards` 的后半段。
- 时间线（U3）：`yonder_model::envelope::tests::envelopes_open_again_as_they_were_written`、`timeline::tests::timeline_cards_say_what_was_delivered`、`chat::tests::timeline_heads_go_over_each_run_of_the_agent_s_own`、`chat::tests::a_bot_s_terminal_is_read_as_a_conversation_when_it_runs_pi`（C1 改名为 `…_pi_claude_code_or_codex`）、`bot_view::tests`（`main_of` 改收 `readable`）。headless（macOS、英文、假 yonder）：测试 core 里起一个假 pi（发 `app=pi`，写 pi 会话文件，标 `alma.session`），把 ops 的地址指过去；ops 的中间读成对话；投一条提醒信封后出现 `event:remind` 卡片、「drink water」「Reminder R-0004 · on time」，屏上没有 `[yonder`，回复挂在头下面；hc 发来 `<hc from="t9 ivy">` 后是 `told` 卡片「From ivy」、没有原文、ivy 不在名册所以没有「打开」：`app/tests/app.rs` 的 `desktop_conversation_shows_deliveries_and_other_agents_as_cards`。这个测试先挂了，查出上面两处桌面版问题。
- L1：`bot::tests::the_lead_is_one_persistent_bot_here`（`lead` 的校验、`bot::lead` 没有 / 一个 / 两个、两个时各自的警告）、`hc::tests::runs_the_program_it_is_given`（没有总管时报错不调 hc，有了按 `yonder.bot=<名字>` 找）、`config::tests`（旧的 `[lead]` 忽略）；`crates/yonder-cli/tests/cli.rs` 的 `yonderd_delivers_to_the_lead_bot_only`（没有总管时不发、日志写 `no lead: no bot.toml says lead = true; 1 waiting`，有了发给它）、`bots_sync_to_where_they_work`（远端 bot 拿到的是协作说明，不含 `yonder task` 和本机手册）；其余 daemon 测试的 `Ledger::daemon` 都先建一个 `lead = true` 的 bot，假 hc 对 `yonder.bot=lead` 回 `$FAKE_HC_LEAD`。app：`lead::tests::the_lead_is_the_one_valid_bot_saying_so`、`panel::tests`（启动中的一次性 bot 也在「正在干活」，断言因此多了一个 scout）；headless：`the_lead_is_the_bot_saying_so_and_the_phone_opens_on_it`（手机：没有总管时页签「Lead」是空态、没有选择按钮、设置里没有「Main agent」；fake yonder 把 ops 标成总管、地址指向测试 core 里的假 pi 后，页签叫 ops、对话、终端切换；重开 app 直接在它的对话上）、`a_pi_lead_is_talked_to_as_a_conversation`（原来的主 agent 对话测试改成从 fake yonder 认总管，其余步骤不变）、`desktop_lead_is_a_bot_page_first_in_the_roster`（桌面：常驻成员从 6 变 5、ops 只出现一次、主区是它的 bot 页）、`desktop_roster_lists_bots_with_their_faces_narrow_in_a_drawer`（没有总管时「还没有总管」）。
- L1 真窗口（2026-11-28，`nsh test --target macos`，隔离的 hc core 和假 yonder，不碰真实的 bot 定义）：没有总管时名册第一行「总管 / 还没有总管」、主区是空态那句话；假 yonder 把 ops 标成总管、地址指向隔离 core 里的假 pi 后，名册第一行是 ops、「常驻成员 · 5」里没有它，主区是它的 bot 页：对话读出来、页头有对话 / 设置页签和终端按钮，设置页签里是详情和叫停、暂停。截图逐张看过（没进仓库）。手机版的总管页只在 headless 里看过。注意：app 读 bot 列表走的是 core 的 `machine.exec`，所以截图要换 bot 列表就得连一个隔离的 core（`HOME` 指过去的 hc），只改 app 进程的 `PATH` 不管用。
- L1 实测（2026-11-28）：远端机器（hc 0.1.18）上 `hc send <本机>/<地址>` 发给一个不是它起的本机终端被拒：`denied: <机器> may only reach the terminals here that started its own`；由本机终端 `hc run --bg --on <机器>` 起的远端终端，`hc send <本机名>/$HC_TERMINAL_ID` 发回启动它的终端成功（exit 0，本机终端收到）。Claude Code 2.1.323 在只有 `AGENTS.md`（没有 `CLAUDE.md`）的 git 目录里 `claude -p` 一轮、不用工具就答出 `AGENTS.md` 里写的暗号，加一个 `@AGENTS.md` 的 `CLAUDE.md` 也一样。
- 跨机回发与 `hc` 能力实测（2026-11-29，本机 hc 0.1.22 + 一台远端机器 hc 0.1.18，用临时 `sh` 终端加 OSC 7501 状态，用完 `hc kill` + `hc rm` 清理）：本机两个 `--no-parent` 终端互发 `hc send` 畅通；本机发往远端 `--no-parent` 终端畅通，但远端按收到的 `<hc from="<本机名>/tXX">` 回发被拒（`denied`）；外部进程（模拟 `yonder bot start`）调用 `hc run --bg --on <远端> --outlive-parent` 时，用 `--parent <本机地址>` 报 `not_found`，但通过环境变量传入 `HC_TERMINAL_ID=<本机总管地址>` 成功将远端终端的 `parent` 设为该总管地址，远端可 `hc send <本机名>/<总管地址>` 回发总管（发往本机其他非父终端仍被 `denied`），且远端无需配置 `hc machine`。另查 `hc --skill` 与 `hc schema`：`codex` 必须带 `--no-daemon`（否则命令在 `hc` 之外执行）；`hc` 原生提供 `doc.get` / `doc.set`（带版本 CAS）与 `events.subscribe`（支持 `--doc` 订阅文档变化）。
- `herdr-app` 插件机制核实（2026-11-29，查 `herdr-app --skill` 与 `~/.config/herdr-app/AGENTS.md`）：mods 是运行在桌面 GPUI 窗口内的热重载 JS 面板，支持 `exec`、网络请求、共享状态、内嵌实时终端块和全部窗口命令，但没有 `setTimeout`、窗口关闭后不运行、且不运行于手机端。因此后台定时/检查/自动拉起/投递仍需独立的轻二进制 `yonder` + `yonder daemon`，桌面 UI 可完全由 Herdr mod 承接。
- C1 真窗口（2026-11-28，`nsh test --target macos`，app 连本机真实 hc，只看不按动作按钮）：一个 codex bot（终端没标签，会话是 bot 改名前在旧目录里开的，cwd 对不上）读成对话，靠的是台账的会话 id：hc 发来的都是卡片、每轮工具步骤折叠成「工作了 N 秒 · N 步」、点开是 codex 的说明和「2 步 · bash」，输入框占位字是「给 {名字} 发消息」，没有「/ 用命令」；选一个跑 Claude Code 的终端（标签是旧的 `pi:id:`）当主 agent，按文件夹找到它的会话，回复、你说的话、折叠的步骤都对。截图逐张看过（没进仓库）。注意 macOS 开发宿主和装好的 Yonder.app 共用 `~/Library/Application Support/dev.yonder.app/storage.json`，截图时改的偏好会带进日常用的 app。
- C1：`transcript::tests::a_claude_code_session_is_its_chain_without_its_requests_subagents_and_notes`、`a_codex_session_is_its_lines_in_order_without_what_codex_adds`、`a_harness_is_known_by_its_program_and_its_label_names_its_session`（夹具的形状照本机 Claude Code 2.1.323、codex-cli 0.172.0 的真实会话文件抽出来的，字是编的）；`crates/herdc-engine/tests/tools.rs` 的 `claude_code_and_codex_sessions_are_found_by_their_label_or_folder`（隔离 core 的家目录下按标签、按文件夹、按 cwd 找到，别的 harness 的标签当没标）；headless（macOS、英文、假 yonder）：测试 core 里起一个假 Claude Code（发 `app=claude-code`，按 Claude Code 的格式写会话文件，中间夹 `api-request` 行和 thinking 块，标 `claude:id:fake-c1`），ops 指过去后中间读成对话，发一句后出现回复，没有「不能显示成对话」、没有 `api-request` 和 thinking 的字：`app/tests/app.rs` 的 `desktop_claude_code_bot_is_talked_to_as_a_conversation`。另用一次性的测试（没提交）把本机最近的真实会话整份读过：一份 1.9 万行的 Claude Code 会话读出 1103 行（人说的 77、hc 发来的 9、回复 521、工具 1568 次，其中 6 次没配上结果，原因没查），三份 codex 会话都读出人说的、hc 发来的、回复和命令；两边 hc 发来的话都是用户轮里的 `<hc from>` 原文，照样认成卡片。Claude Code 的文件夹名（`/` 和 `.` 都换成 `-`）、codex 第一行的 `"cwd":"…"` 写法也是看真实文件定的。
- bot 的主区和终端三级（U2）：`bot_view::tests`（`a_bot_shows_its_conversation_only_while_its_terminal_runs`、`narrow_window_takes_the_terminal_over_the_middle_not_beside_it`、`a_terminal_shown_already_is_taken_over_not_previewed_twice`）。headless（macOS、中文、假 yonder）：trainer 暂停卡片、按「恢复」跑了 `bot resume trainer`；idle 闭眼头像（名册、页头、主区共 3 个）、按「启动 idle」跑了 `bot start idle`；flaky 琥珀提示「上次没起来：not ready in 90s」、没有终端按钮；把 ops 的地址换成测试 core 里真起的一个 `sh` 终端后，ops 主区是它的终端、终端按钮直接接管、琥珀条的话对、「交还」后收起；900 宽同样直接接管；换选 trainer 后接管收起：`app/tests/app.rs` 的 `desktop_bot_page_and_its_terminal_preview_and_takeover`。真窗口（`nsh test --target macos`，隔离 hc session，假 yonder 给出一个真实 sh 终端的地址）：截了 ops 的终端页、并排预览（改成「对话时才并排」之前）、接管、暂停卡片、失败页、深色的启动中页，逐张看过；失败页的琥珀框原来钉在顶部、和居中的头像分家，已改到头像上方。

### 9.2 待验证

- S1：用模板名起 bot（`hc run <名字>`、Herdr、手机）走一遍没做（实测用的是 `hc run -- <yonder> bot exec <名字>`，和模板的 `command` 同一条，见 9.1）。Claude Code 在交互模式（不是 `-p`）下读不读追加的系统提示词，只按同一个参数推断（pi、codex 的交互模式实测过，见 9.1）。codex 启动时如果有新的或改过的 hooks，会先弹「Hooks need review」的选择框，等人按键才进会话；这时 daemon 投来的信封会落在这个框上，结果没试过。Claude Code 压缩之后还记不记得追加的系统提示词没测。hc 模板 frontmatter 的 `description` 里有 `:` 等字符时 hc 怎么解析没试过。远端 bot（`machine` 不是 `local`）不支持，怎么回写没定（第 8 节 R2）。
- S1：带 `yonder.bot=<名字>` 的终端里 harness 退出、前台回到 shell 时（以前在 `zsh -l` 里敲命令起的 bot 会这样；模板起的终端 `command` 是 `exec`，harness 退出终端就结束），daemon 仍当它活着，会把信封当命令敲进 shell。本机装 S1 时遇到一个这样的旧终端，手动摘了标签（`hc label <t> yonder.bot=`）。`Hc::find` 要不要看前台进程是不是 shell，待定。
- S1 删掉的功能（含桌面版、D2a、总管页签、bot 页）下面的待验证条目作废，留作历史。
- S1 的对话页：没在真手机上看过。截图是 macOS 开发宿主（`nsh test --target macos`，手机尺寸 400×860，锁屏所以临时把 lifecycle 判断当成在前台）：Agents 首页、对话页浅色和深色、设置页；这个宿主的页头是原生的，截图里没有，`nsh test` 的步骤也按不到页头的按钮（实测），所以「终端 / 对话」切换只在 headless 测试里按过。codex 只有 C1 的纯函数测试。

- 材料写的是 `yonder remind add`，代码里是 `yonder remind set`；本文按代码写。
- 睡眠唤醒：两轮间隔超过 5 个 `tick_secs`（默认 15 秒，即 75 秒）时 yonderd 记一行 `woke after Ns`；错过多次的周期提醒只触发一次，靠的是「下次时间从现在往后算」（`yonderd_moves_repeats_on`）。真实睡眠唤醒没有手工验证过。（S0 版本误写成代码没有睡眠检测，已改正。）
- 窗口出现过一次（D1 时用 CGWindowList 看到过一个 1200×832 的 Yonder 窗口），但不在验收里，也没有截图；桌面版的画面待人看。
- 检查的环境白名单：设计稿含 `LOGNAME`、`LC_*`，代码只有 `PATH HOME USER SHELL LANG TZ TMPDIR`。
- hc 的 `blocked`、`finished` 等错误是不是一定发生在打字之前：没有依据，现在按可能送到处理（记 `lost`）；主 agent 卡在权限对话框时那批提醒会丢。
- launchd 实际安装和崩溃后拉起：只验证了 plist 合法，没装过。
- Linux CI：`rusqlite` 要系统的 `libsqlite3`，CI 是否需要补 `libsqlite3-dev` 没跑过。
- release 体积预算（原来是 yonder、yonderd 两个二进制合计小于 15 MiB；Y1 后只有 `yonder` 一个）：没跑过 release 构建，没量。
- Y1 后的 plist（`[yonder, daemon]`）没装进 launchd 跑过：只验证了 `plutil -lint` 和 `ProgramArguments`；已装的二进制、旧 plist 和 launchd 服务没碰，切换由 owner 做。
- 桌面菜单（⌘, ⌘W ⌘Q）和 Agents 右键菜单：没有实际点过，headless 测试里 NSH 的菜单 API 什么都不做。
- 真实钥匙串条目 `dev.yonder.app.vault` 的创建和桌面版真连一台电脑：没做（要输真实的 SSH 密码）。
- 打包后的路径残留：NSH 的 `asset!()` 把每个资源的源文件绝对路径写进二进制，`--remap-path-prefix` 管不到。Android 的 `libnsh.so` 里有这个残留，`app/apk.sh` 还没处理（S1 删掉的 `app/macos.sh` 曾把二进制里的家目录等长改写后重新签名）。
- D2a 的真实桌面版：真实 `/Applications/Yonder.app` 从 Finder 打开、`ps` 看到子进程 `hc connect`、没有 22 端口连接、杀子进程后重连、退出后没有残留的 `hc connect`、界面是中文：由 owner 按 D2a 验收 B 手测；builder 没装 app、没截图（headless 不能截图）。真实 app 里 `hc connect` 是 app 退出时读到 EOF 退出，还是被 launchd 收掉，没看过。登录 shell 的 rc 在没有终端时会怎样（等输入、启动 tmux）：只有 10 秒超时兜底，超时就试固定位置。语言判定的首选语言只读一次，改系统语言后要重开 app。
- bot 页的画面：原因已查到（锁屏时窗口是 Background，见 9.1 的 U1），解锁后的真实画面由 owner 手测。
- U2 的并排预览：U4 截图时对一个被认成 pi 的 bot 在真窗口里看过并排预览（中间是「没找到它的 Pi 会话文件」，因为假的没有会话文件）；对真实 pi 会话旁边的预览没看过。
- U4 的右栏：对真实 `yonder remind ls --json` 只照 `Reminder` 的 serde 类型读，没对真实台账跑过；浮层的 `shadow_lg` 在截图里看不出来（只有左边那条线）。
- U3 的时间线：真窗口里没截图（锁屏）；交接卡片、重置卡片、名册里 bot 发来的「打开」按钮只有单测和代码，没在 headless 里出现过；真实 `yonder` 投递的提醒在 pi 会话里存成什么样（是否原样一条用户消息）没对真实 daemon 核对过。叫停只在头像是工作中时出现，没在真实 bot 上按过。lead 的叫停没做。
- U1 的真实桌面版：没装进 `/Applications`，名册对真实 `yonder bot status`、真实主 agent 的样子由 owner 解锁后看。没解锁、窗口在后面（Inactive）时名册照样每 10 秒读：按 NSH 的 lifecycle 说法推的，没实测。隐藏标题栏下红绿灯的位置只在开发宿主里看过（截图里不出现红绿灯本身）；全屏时 `title_bar` 是 0，名册第一行左边距会变成 12pt，没看过。⌘1..⌘9 菜单项没在真实菜单栏里按过（单测只验映射）。
- bot 页对真实 `yonder` 和真实电脑：只用假 yonder 测过；动作的超时（启动、恢复 240 秒，叫停、暂停 120 秒）是按 `bot start` 默认等 90 秒就绪定的，没在真实 bot 上量过。
- C1：Claude Code 终端的 `alma.session` 标签是不是 `claude:id:<id>`：没见过（本机一个跑 Claude Code 的终端还留着之前 pi 的 `pi:id:` 标签），标签不对时退回按文件夹取最新的，同一目录开着两个 Claude Code 会认错。codex 没标签、又不是 bot 时按 cwd 只看两天内改过的文件，更早开的、或者在别的目录开的（改名前的 bot）会话找不到。codex 会把不活跃的旧会话压成 `.jsonl.zst`（本机 400 多份），这种读不了，显示「没找到它的会话文件」。两边格式是按 Claude Code 2.1.323、codex-cli 0.172.0 读的，换版本改了格式就会漏行。
- L1：真窗口里没看过总管页（手机和桌面都只在 headless 里）；本机装的 `yonder` 还是 L1 之前的版本、真实 `bots/` 里也还没有 `lead = true`，装上新版之前 app 显示「还没有总管」，daemon 照旧按旧版的 `yonder.role=lead` 标签投递；装上新版、还没写 `lead = true` 时提醒会留在 `pending`。远端 bot 经 `HC_TERMINAL_ID=<总管地址>` 可打通回发（见 9.1），但总管重启换地址后已运行的远端 bot 仍绑定旧地址，需 `pause`/`resume` 重挂接（S1 实现后再实测）。原 `AGENTS.md` 压缩验证随 S1 改用 `IDENTITY.md` 不再需要。
- 真实 harness 的就绪：只对 `pi` 实测过（见 9.1 的 B3a.1 冒烟），codex、claude 没起过。就绪靠 hc 的 `status.state` 是 idle 或 done；不报 status 的 harness（如 sh）永远等不到就绪，只能超时。已知对话框的文字（`Hooks need review`、`open in another app`）照任务给的写，没在真实 harness 上见过。
- 远端的登录 shell：包装和 `check --live` 在远端都用那边的 `$SHELL -lic`，没在真实远端上起过 harness；`hc exec --on` 和 hc 终端里的 `$SHELL` 是不是同一个没核对过。
- 登录交互 shell 没有终端（`hc exec`）时，有的 rc 会报错或等输入：只在本机 zsh 上试过（nova 的 `hc exec -- zsh -lic 'command -v pi'`，以及 B3a.1 冒烟）。
- harness 的登录状态：不查。
- 钥匙串：只在本机、登录着、钥匙串解锁时试过 hc 终端里能读；锁屏或钥匙串锁着时 `bot exec` 会怎样（弹窗还是失败）没试过。条目由 `/usr/bin/security` 建，它在条目的访问列表里；别的程序读会不会弹窗没试过。
- `hc interrupt` 对真实 harness 的效果：只对 sh 试过，结果总是 `outcome: unknown`。B3b 时在真实 hc 上看到：带 `--keep` 的终端，`interrupt` 之后终端仍是 live（zsh 接上）；`hc kill` 之后 `"state":"finished"`、`"reason":"killed"`，带 `--keep` 也一样。
- 认会话（B7）只对着任务给的文件样子和假 hc 测过：没读过真实 codex、pi、claude 写下的会话文件（测试和验收不碰真实 `~/.codex`、`~/.pi`、`~/.claude`），它们的位置、第 1 行字段、timestamp 写法、claude 前 10 行里有没有 `sessionId` 都按任务写；harness 换了格式就认不到（会话照旧可以 `bot session` 手动记）。真实 harness 是不是在 `bot start` 的 5 秒内就写出文件也没看过；写得晚的靠下一次 `status`、`pause`、`stop` 补认。
- 认会话的远端脚本经真实 `hc exec --on` 没跑过：argv 原样到达这一点和 `check --live` 同一个写法；远端的 `find -mmin`、`ls -t`、`awk` 只在本机 macOS 的 `/bin/sh` 上跑过，GNU 系统没跑过；文件路径里有换行时会读错那个文件（读出来的文件头不对就不算，不会认错）。
- 真实 harness 的 `resume` 参数（codex `resume`、pi `--session`、claude `--resume`）没在真实会话上试过能不能接上。
- `pause` 先 `interrupt` 再立刻 `kill`，中间不等；harness 有没有机会在被杀前存好会话，没看过。
- 交接投给真实 harness：B5 验收第 11 条只看 `pi` 的屏幕上出现了 `kind=handoff` 和正文；pi 会不会照提示把它整理进 `MEMORY.md`，没看。codex、claude 没试过。
- 交接只在 `idle`、`done` 时投：hc 只给 pi 报过这两个状态（见上）；harness 一直不报 status 时交接永远等着。`bot start` 发完第一条以后，真实 harness 多半在 `working`，那时交接要等 yonderd 的下一轮；yonderd 没在跑时就一直等。
- 一次投递连发多条时，后面几条发出去时 bot 已经在处理第一条（不再查 `idle`），真实 harness 怎么排队没看过。
- `hc send` 打字前拒绝的错误 kind 沿用 2.3 的白名单，交接这边没另外核对。
- `reset` 的近况包只在假 hc 上看过格式；真实 harness 收到后会怎么处理，B3b 冒烟只看到发出去之后它还是 `ready`。
- `bot sync` 往真实远端机器写 `AGENTS.md`（`hc file write --on`）：没做过，只在本机 `/tmp` 用 `hc file write` 试过输出格式；远端写入的权限、换行、已有文件的属性是否保留都没看过。
- `hc file write` 是不是原子写（先写临时文件再改名）：没查，远端 `AGENTS.md` 写到一半断了会怎样不知道；下次同步会因为内容既不是上次推的也不是这次要推的而报 `drifted`，要 `--force`。
