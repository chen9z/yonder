# Yonder 规格

本文是 Yonder 的唯一依据：范围、命令、架构以这里为准，改动时和代码同一次提交更新。
写法：已经在代码里的写「已实现」，还没做的写「计划（包名）」；材料和代码不一致时按代码写，并记进最后一节。
`docs/DESIGN.md` 记的是手机 app 的界面和交互细节，和本文不冲突时照它；冲突时以本文为准。

示例名：总管叫 nova，常驻 bot 叫 trainer、ops，机器叫 gpu-box、homelab，路径用 `/tmp/example`。

## 1. 范围

Yonder 是跑在自己电脑上的个人 agent 底座和客户端。agent 本身跑在 herdr-core（`hc`）的终端里，人随时能在桌面 Herdr、手机或桌面 Yonder 里看、插话、接管。Yonder 负责 agent 之外的部分：

| 部件 | 是什么 | 状态 |
|---|---|---|
| `yonder` | 唯一的二进制。命令行：台账（任务、提醒）、后台进程的状态、bot 的定义、同步、生命周期、日志和交接 | 已实现一部分 |
| `yonder daemon` | 后台进程（原来单独的二进制 `yonderd`，Y1 并进 `yonder`）：提醒到点、跑带检查的提醒、把结果投递给总管（`lead = true` 的 bot）的终端、投交接 | 已实现 |
| 存储 | SQLite `ledger.db`（WAL） | 已实现 |
| App | 同一个 NSH app：Android 版和 macOS 版（`Yonder.app`） | 已实现（连电脑、看 agents 和终端） |
| 自定义 bot | 用户自己定义常驻或一次性的 bot，由 Yonder 起停、同步、交接 | 定义和查看（B1）、同步（B2）、起停和状态（B3a）、暂停恢复重置删除诊断和日志（B3b）、交接（B5）、App 的 bot 页（B4）已实现 |

不做：

- 不调大模型，不自己当 agent harness；agent 一律由 `hc` 跑。
- 不做记忆搜索、记忆自动整理（见「记忆」一节）。
- 不做多 bot 群聊：hc 只有点对点的 `send`，bot 之间一对一说话（2026-11-28 定）。
- 暂停（排在 bot 之后，另行排期）：台账页、桌面管理页、IM（Discord、Telegram）、锁屏推送。

### 1.1 产品形态（2026-11-28 定）

形态照 Grok Bot（xAI《Designing Grok Bot》）：人面对的是一群长期存在的 bot（名册），不是会话，也不是终端。底层不自己实现 harness，经 herdr / hc 调度现成的 pi、Claude Code、codex。Yonder 是平台：管 bot 的定义、起停、记忆的搬运和提醒、bot 之间的协调。

- **为什么留着 hc**：bot 之间的通信用 hc 现成的 `hc send`（收到的是 `<hc from="…">…</hc>`），简洁，不另造通信原语；某个 bot 跑偏时，人可以通过它的终端接管。终端是兜底，不是主要入口：app 默认是对话和时间线，终端在第一级只是页头的一个按钮（6 节 U2）。
- **总管**：主 agent 是一个 `bot.toml` 定义的常驻 bot（Chief of Staff），由 Yonder 起停，和别的常驻 bot 走同一套生命周期；人主要对它提目标，它负责派单和汇总。总管由 `bot.toml` 里的 `lead = true` 指定（L1 已实现，见 2.5 和 6 节 L1）；app 里不再有「选一个终端当主 agent」。
- **常驻 bot**：各有身份、记忆、机器、cwd 和 harness（trainer 在 gpu-box、ops 在 homelab），是名册的成员。
- **工种**：builder、reviewer、verifier 这类一次性的活不是名册成员，是总管按模板拉起的派单（现在的 `kind = "oneoff"`）：只在右栏「正在干活」里出现、不进名册（L1 已实现）；做完回报派它的 bot，不写记忆，回报里给经验候选（计划）。
- **提醒归属 bot**：提醒和检查属于各个 bot，到点投进那个 bot 自己的终端，而不是都经总管转交（计划 R1，现在都投给总管）。
- **协调不靠人**：不做派单看板和分配界面；builder → reviewer → 验收这类门禁由总管自己调度，界面只安静地显示谁在干活、什么需要人。bot 之间来回失控时由 Yonder 观察会话里的 `<hc from>` 计轮停下（计划 W1）。
- **参照 Mingle**：bot 是一等对象、会话可丢 bot 不丢、提醒属于 bot、owner 在界面上的改动下次投递时告诉 bot（不单独唤醒）、bot 之间只保证「能协作、不失控」。不照搬：OAR 起 harness（我们用 hc，能看能接管能跨机器）、单 Agent 加「线」（我们的常驻 bot 有真实的机器和权限边界，走名册）、记忆每天自动整理。

公开仓库：代码、注释、测试、文档里不出现个人信息（家目录绝对路径、真实机器名、Tailscale 主机、域名、真实 agent 名、会话 id）。个人的东西只放在仓库外的配置文件里。

## 2. 领域模型

类型在 `yonder-model`（只依赖 serde、serde_json，Android 也能编），存取和规则在 `yonder-core`。时间一律存 UTC `YYYY-MM-DDTHH:MM:SSZ`。

### 2.1 任务（已实现）

- id `T-0001` 起递增；`title`；`source`（可空，如 `hc:nova`）。
- 状态：`open` → `done` 或 `cancelled`，两个都是终态。
- 设计稿里更大的任务模型（领域、阻塞方、证据门禁、打回计数、受众）没有实现，也不在当前排期里。

### 2.2 提醒（已实现）

- id `R-0001`；`content` 最长 4096 字节，超长报 `bad_input`。
- 三种：一次性（`--in`、`--at`）、周期（`--every`：`5m`、`2h`、`1d`、`daily@09:00`、`weekly:1@09:00`）、带检查（`--every` 加 `--check`）。
- 状态：`active` → `fired`（一次性到点）、`cancelled`（取消）、`expired`（检查到期）；`fired`、`cancelled`、`expired` 都是终态。周期提醒到点后仍是 `active`，下次时间往后挪。
- 带检查的提醒：设置时当场跑一次命令，失败就不建；成功存输出（trim 后）的 SHA-256 作基线，不存原文。之后每次到点跑一次：哈希变了就投递 `check_changed`；连续失败 3 次投递一次 `check_failing`，成功后清零；`--once` 时第一次变化后停；检查期限默认 7 天，最长 90 天或 `forever`，到期投递 `check_expired` 并转 `expired`。
- `snooze` 把下次时间推到「现在 + 时长」。

### 2.3 投递（已实现）

`yonderd` 发给总管的每一条触发记一行投递，和推进提醒写在同一个事务里，`(reminder_id, trigger_kind, due_at)` 唯一，所以同一次触发只记一次。状态机：

| 从 | 到 | 条件 |
|---|---|---|
| `pending` | `sending` | 找到总管的终端，开始 `hc send` |
| `sending` | `sent` | `hc send` 成功 |
| `sending` | `pending` | hc 在打字前就拒绝（错误 kind 在白名单里，见第 4 节），或进程没起来 |
| `sending` | `lost` | 其他任何失败、超时、被信号打断；可能已经送到，所以不再重发 |
| `pending` | `lost` | 单条就超过一批的上限（256 KiB） |
| `sending`（重启时遗留） | `lost` | 上次发到一半 yonderd 退出了 |

原则是「最多送一次」：可能送到过的不重发，记成 `lost`，`yonder ctl status` 显示 lost 的数量。找不到总管的终端（没有 bot 写 `lead = true`、写了不止一个、总管没在运行）时投递留在 `pending`，下一轮再试，原因写进 `yonderd.log`。

### 2.4 信封 v1（已实现）

写进总管终端的格式：一行头 `[yonder key=value ...]`，然后正文。例：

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
cwd         = "~/bots/trainer"    # persistent 必填；oneoff 可空（启动时由任务指定）
harness     = "codex"             # codex | pi | claude | 其他字符串，必填
model       = ""                  # 可空
args        = []                  # 可空
memory_id   = "trainer"           # 可空，见「记忆」一节
env         = ["EXAMPLE_API_KEY"] # 可空，只写变量名
labels      = ["herdr.space=sp1", "where=homelab / ops"]  # 可空，终端的额外标签（B6）
lead        = false               # 可空，默认 false；true：它是总管（L1）
```

- `lead`（L1）：布尔值，不是布尔值报 error `lead must be true or false`。只能给本机的 persistent bot：oneoff 写 `lead = true` 报 `a oneoff bot cannot be the lead: …`，`machine` 不是 `local` 报 `the lead runs on this computer: lead = true needs machine = "local"`。不止一个合法的 bot 写了 `lead = true` 时，`bot ls` / `bot check` 给每个都加一条警告 `lead = true in <名字们>: none of them is the lead until one is left`，此时谁都不是总管（`bot::lead` 返回错误，daemon 不投递，app 显示「还没有总管」）。`bot show` 多一行 `lead`，`bot ls --json` 的定义里有 `lead`（`yonder_model::BotDef::lead`、`bots::BotListed::lead`、`BotRow::lead`，旧版本没有这个字段时按 false 读）。

- `env` 的名字限 `^[A-Z_][A-Z0-9_]*$`，拒绝系统变量和 Yonder 自己的：`PATH HOME SHELL USER LOGNAME PWD TMPDIR TERM LANG TZ`，以及 `YONDER_`、`LC_`、`DYLD_`、`LD_` 开头的。同名写两次是警告。值只存在钥匙串里，起 bot 时注入（见 2.7）；不进 `bot.toml`、不进提示词、不进日志。
- `labels`（B6）：字符串数组，每项 `key=value`，在第一个 `=` 处分开（value 里可以再有 `=`）。`bot start` / `resume` / `reset` 起终端时先 `--label yonder.bot=<名字>`，再按这里的顺序每项一个 `--label <key=value>`，本机和远端一样（见 2.7 第 4 步）；没写时 hc 参数和以前逐字相同。规则，违反的都是 error：没有 `=`、key 或 value 为空；key 不符合 `^[a-z0-9][a-z0-9._-]{0,63}$`；key 以 `yonder.` 开头（Yonder 自己用）；value 有控制字符（换行、制表也算）或超过 256 字节（空格和 `/` 可以）；同一个 key 写两次；超过 16 项；不是字符串数组。error 都以 `labels` 开头，写出出错的那一项（按转义显示，换行写成 `\n`），如 `labels "a=line\nbreak": the value has a control character`；超过 16 项写 `labels has 17 items, more than 16`。`bot show` 多一行 `labels`（`k=v, k=v`，没有时 `-`），`--json` 的 `labels` 是字符串数组（定义 invalid 时没有这个字段）。标签存在 `yonder-core` 的 `bot::Bot::labels`，不在 `yonder-model` 的 `BotDef` 里（B6 不改 `yonder-model`），所以 `bot ls --json` 也带 `labels`，`BotDef` 的序列化不变。
- 未知字段：`bot check` 报警告，不失败（以后加字段时旧版本还能读）。
- 校验（`crates/yonder-core/src/bot.rs`）：error 是 toml 语法错（带行号）、没有 `bot.toml`、必填字段缺了或为空、字段类型不对、名字格式不对、`name` 和目录名不一致、`kind` 不是 `persistent` / `oneoff`、persistent 没有 `cwd`、`env` 名字不合法、`labels` 不合法；有 error 的定义算 `invalid`，不能用。warning 是未知字段、`env` 重复、`description` 还是 `bot new` 写的占位（`TODO: ` 开头）。
- 读定义永远不会整体失败：一个坏定义只让它自己 `invalid`，不挡别的。`bots/` 下不是目录的、`.` 开头的都不算 bot。
- bot 目录和 `bot.toml` 不能是符号链接：是的话（或 `bot.toml` 不是普通文件）这个 bot 标 `invalid` 并写明原因，不读链接指向的东西，`bot ls` 照样列出它、不挡别的。`bots/` 本身是符号链接时 `bot ls/show/check/new` 都报 `symlink`。`bot new` 的三个文件都是排他创建，那里已经有东西（文件或链接）就报错，不覆盖。
- `cwd` 必须是绝对路径或以 `~/` 开头，否则是 error（`~` 本身、`~user/...`、`work/x` 都不行）。
- `bot new` 只生成文件，之后 Yonder 不改 bot 目录里的任何东西，只有 `bot sync` 会替换其中的 `MEMORY.md`（见 2.6）。生成的 `bot.toml` 字段都在顶层，没有表，所以在文件末尾追加一行（如 `cwd = ...`）就是加一个字段；`cwd` 等可选字段以注释给出。不带 `--harness` 时 `harness` 为空，`bot check` 会报 error。
- 同目录可选文件：`template.md`（第一条消息的正文）、`AGENTS.md`（bot 的角色和规则）、`MEMORY.md`（从 bot 工作目录拉回来的记忆）。
- bot 运行状态（会话 id、是否在跑、上次停在哪）记进台账（见 2.7）；每个非终态都要有出路，迟到的结果不覆盖新状态。

### 2.6 bot 同步（已实现，B2）

`yonder bot sync [<名字>...] [--force] [--dry-run]`，代码在 `crates/yonder-core/src/sync.rs`。不给名字就同步全部 bot，每个 bot 一行，一个 bot 出问题不挡别的：

- 只同步合法的 persistent bot。oneoff 输出 `<bot>: skipped, oneoff`；不合法的（B1 的校验）和找不到的输出 `error: <bot>: <第一个原因>`。`bots/` 本身是符号链接时整条命令报 `symlink`。
- 推送：目标是 `<cwd>/AGENTS.md`，内容是 `bots/<名字>/AGENTS.md` 原文（没有结尾换行就补一个）、一个空行、标记行 `<!-- yonder manual: generated by yonder bot sync; edits below are overwritten -->`、一个空行、`yonder manual` 的输出（作为文件末尾；`machine` 不是 `local` 的 bot 拼的是精简的协作说明 `manual-remote.md`：那边没有 `yonder` 命令，只讲 `<hc from>` 消息、信封和 untrusted payload、用 `hc send <地址>` 回报一次、hc 只让它发回启动它的那个终端（被拒就停，不另找路）、`MEMORY.md`，L1）。`bots/<名字>/AGENTS.md` 不存在就不推，记 `skipped`。
- 防覆盖：台账的 `bot_pushes` 表（迁移第 3 步）按 bot 和目标（`<machine>:<cwd>`，照 `bot.toml` 原样）记上次推出去的内容的 SHA-256，只存哈希。目标不存在、或等于上次推的，就写；等于这次要推的，记 `unchanged`（没有记录时补记）；都不是（包括第一次同步前就有的文件），不写，记 `drifted`。`--force` 时照写。改了 `cwd` 就是新目标，旧记录不用于它。
- 拉回：读 `<cwd>/MEMORY.md`，和 `bots/<名字>/MEMORY.md` 不同就覆盖本地：同目录下先写 `.MEMORY.md.<pid>.yonder-new`，再 rename；失败时删掉这个自己建的临时文件。目标没有就不动本地，记 `missing`。
- 输出：`<bot>: AGENTS.md <pushed|unchanged|drifted|skipped|failed>; MEMORY.md <pulled|unchanged|missing|failed>`，失败时后面加 ` — <原因>`（两边都失败用 `; ` 隔开）。有任何 `drifted`、`failed`、不合法或找不到的 bot，最后 stderr 一行 `sync_incomplete: <bot>: <怎么了>; …; <下一步>`，退出 1；否则退出 0。
- `--dry-run`：照样读、照样输出将会怎样，什么都不写。台账只用只读方式打开（没有 `ledger.db` 就当没有记录，也不建它；旧版本的台账不迁移，当作没有记录）。
- 不删除任何东西，不往 `cwd` 写 `AGENTS.md` 以外的文件。
- 本机（`machine = "local"`）：直接读写，`cwd` 的 `~/` 按 `$HOME` 展开（没有 `HOME` 就记 `failed`）。不跟随符号链接（`O_NOFOLLOW`），目标是链接或不是普通文件就记 `failed`；`bots/<名字>/AGENTS.md`、`MEMORY.md` 是链接也一样。`cwd` 不存在时记 `failed`，不替它建目录。
- 别的机器：只经 `crates/yonder-core/src/hc.rs` 的 `HcFiles`：`hc file read --json --on <machine> <路径>` 取 JSON 的 `text`，`hc file write --on <machine> <路径>` 内容走 stdin，每次调用限时 30 秒。`cwd` 的 `~/` 去掉，传相对路径（hc 带 `--on` 时从那台机器的家目录算起）；绝对路径原样传；以 `-` 开头的相对路径前面加 `./`。hc 报 `not_found` 算文件不存在，别的错误记 `failed`，原因只带 hc 的 `kind` 和 `message`（不带 `hint`，hint 里有机器列表）。`hc file write` 会建缺的目录，所以远端的 `cwd` 不存在时照样推得上去，这一点和本机不同。
- `hc file read` 一次最多给 8 MB，超过的部分截掉却仍退出 0（`last` 小于 `lines`）；Yonder 把这种情况当 `failed`，不拉回半个文件。不是 UTF-8 的文件 hc 报 `not_text`，记 `failed`。

### 2.7 bot 运行（已实现，B3a、B3b、B7）

代码在 `crates/yonder-core/src/botrun.rs`（流程）、`session_find.rs`（认会话，B7）、`store.rs`（台账）、`hc.rs` 的 `HcBots`（hc 调用）、`keychain.rs`（钥匙串）。Yonder 自己经 hc 起 bot，不生成、不读 hc 模板。

**运行记录**：台账 `bot_runs` 表（迁移第 4 步），每个 bot 一行当前记录：`bot`、`address`（`t7`，远端 `machine/t7`）、`state`、`session`（这次起的时候续的会话）、`started_at`、`updated_at`、`reason`。会话 id 另存 `bot_sessions` 表，run 结束不丢。

```text
(没有记录 / failed / gone) --bot start、hc run 成功--> starting
starting --hc get 说 idle 或 done--> ready
starting --终端结束 / 已知对话框或 blocked / 超时--> failed（reason：exited: code N、needs_attention: …、start_timeout）
ready --终端结束或不在了（status、start、stop 看到时）--> gone
starting、ready --bot pause / bot reset 杀掉终端--> gone（reason：paused、reset）（B3b）
```

- 每次转换都是 `UPDATE bot_runs … WHERE bot = ? AND address = ? AND state = <来源状态>`（`Store::move_run`），只允许上面这几步；地址不对（更早那次 run 迟到的结果）或已经被别人推进过，就什么都不改。新一次 start 只能覆盖 `failed`、`gone`（`Store::begin_run`），同一行复用。
- 不会卡在 `starting`：`start` 自己等到出结论；它中途被打断时，下次 `status` / `start` / `stop` 看到 `starting` 超过启动时限再加 10 秒就记 `failed`（`start_timeout`），终端已经结束或不在了也记 `failed`。hc 调不通时不改台账。
- 只有 `bot pause` 和 `bot reset` 杀终端（`hc kill`，不 `hc rm`），别的情况终端都不杀：失败的留给人去 `hc attach` 看。

**`yonder bot start <名字> [--task <文字>] [--cwd <目录>]`**：

1. 定义要合法。暂停着的报 `bot_paused`（`<名字> is paused; yonder bot resume <名字> starts it`），退出 1，什么 hc 调用都不做（B3b）。oneoff 必须给 `--cwd` 和 `--task`，persistent 不接受 `--cwd`（用 `bot.toml` 的 `cwd`），否则 `bad_input`。远端 bot 有 `env` 就报 `env_remote_unsupported`，不起。
2. 启动检查（同 `bot check --live`）有 error 就报 `start_check`，不起。
3. 先按 hc 的实际情况推进旧记录；`hc ls --json --label yonder.bot=<名字>` 有活着的终端，或记录还是 `starting` / `ready`，报 `already_running`，不起。hc 的 `--name` 在活着的终端里唯一，两个 start 同时跑时第二个的 `hc run` 会失败。
4. `hc run --bg --json --name <名字> --label yonder.bot=<名字> [--label <bot.toml 的 labels 各一个>] --outlive-parent --keep [--on <machine>] --cwd <cwd> -- <argv>`，记 `starting`。cwd：本机是绝对路径（`~/` 按 `$HOME` 展开，oneoff 的相对 `--cwd` 从当前目录算）；远端去掉 `~/` 传相对路径（hc 带 `--on` 时从那台机器的家目录算起，实测过；hc 不展开 `~`，目录不存在时 `hc run` 直接报 `spawn_failed`），绝对路径原样传，其他相对写法报 `bad_input`。
5. argv：
   - harness 一律经目标机器的登录 shell 起（B3a.1）：`/bin/sh -c 'exec "${SHELL:-/bin/sh}" -lic '\''exec "$@"'\'' yonder-bot "$@"' yonder-bot <harness> <会话参数> <model 参数> <args>`（`botrun::LOGIN_EXEC` / `login_exec`，两条路径共用）。原因：hc 终端和 `hc exec` 的环境来自 hc core，PATH 只有系统目录，找不到 nvm、`~/.local/bin` 这类用户装的 harness（B3a 时真实冒烟起 `pi` 报 `env: pi: No such file or directory`，退出 127）；登录交互 shell 会读用户的 profile 和 rc。`$SHELL` 是终端那边的（远端就是远端的），没有就 `/bin/sh`；`-l -i` 都带。脚本对所有 bot 都一样，harness 和每个参数都是独立的 argv，不拼进脚本。`$SHELL` 是 fish 这类不接受 `-c '...' 名字 参数` 写法的 shell 时不能用。登录 shell 的 rc 里有什么（启动 tmux、打印东西、改环境）都会跟着发生。
   - `env` 为空：`env [NMEM_AGENT_ID=<memory_id>] <上面的包装> <harness> …`，本机远端一样。
   - `env` 非空（只限本机）：`env YONDER_HOME=<绝对路径> [YONDER_KEYCHAIN_SERVICE=<值>，只在设了时] <yonder 的绝对路径> bot exec <名字>`。hc 终端的环境来自 hc core，不是调用者（实测：终端里没有 `YONDER_HOME`），所以 home 要显式带上。
   - 会话参数：记了 session 时，`codex` → `resume <id>`，`pi` → `--session <id>`，`claude` → `--resume <id>`（按 harness 的文件名认）；其他 harness 在 stderr 打一行 `warning:`，不加。
   - model 参数（B3a.1）：`bot.toml` 的 `model` 非空时，`codex` → `-m <model>`，`pi` → `--model <model>`，`claude` → `--model <model>`，放在会话参数之后、`args` 之前；其他 harness 打一行 `warning:`，不传。
6. 等就绪：每秒一次 `hc get --json <地址>`，加 `hc read --json <地址>` 取屏幕文字；时限默认 90 秒，`config.toml` 的 `[bot] start_timeout_secs` 可改（1–3600）。按顺序判断：
   - 终端 `finished` → `failed`（reason 带 exit code 或 signal），报 `start_failed`；`hc get` 说没有这个终端也算结束。
   - 屏幕文字（或 `hc get` 的 `screen` 字段）里有已知对话框文字 → 立即 `failed`，报 `needs_attention: <命中的文字>; attach with hc attach <地址>`，不按任何键。列表在 `botrun::DIALOGS`：`Hooks need review`、`open in another app`。`status.state` 是 `blocked`（hc 的权限、提问、登录）也一样处理。对话框优先于 idle。
   - `status.state` 是 `idle` 或 `done` → `ready`。
   - 超时 → `failed`，报 `start_timeout`。
7. 就绪后发第一条（`hc send`）：`template.md` 去掉开头 `---` … `---` frontmatter 后的正文，有 `--task` 时接一个空行再接任务；都为空就不发。发失败报 `send_failed`，记录仍是 `ready`。发完第一条和排队的交接后，按下面的「认会话」看一次（B7）。
8. 成功输出一行 `<名字>: ready at <地址>`，退出 0。

**env 注入**：`yonder bot env set <名字> <变量>` 从 stdin 读值（去掉末尾一个换行；stdin 是终端时提示在 stderr、不回显），写进登录钥匙串：service 默认 `dev.yonder.bots`（`YONDER_KEYCHAIN_SERVICE` 可改，测试和验收用 `dev.yonder.bots.test`），account `<名字>/<变量>`，已存在就覆盖（`-U`）。

- 变量必须在 bot 的 `env` 里（否则 `env_not_declared`），名字规则同 2.5（保留名报 `bad_env`）。
- 写法：`security -i` 的 stdin 上一行 `add-generic-password -U -s <service> -a <account> -X <值的 hex> "<登录钥匙串路径>"`。值用 hex（`-X`）编码，所以不会断行、不会跳出引号；值不进任何进程的 argv、不进日志、不回显，`security` 失败时的输出也不转述（可能回显那一行）。service、account、钥匙串路径不能含空白、引号、反斜杠、控制字符。
- 值只能是可打印 ASCII（空格到 `~`），不能为空，否则 `bad_value`：实测 `find-generic-password -w` 在值全是可打印 ASCII 时原样打印，否则打印 hex，限定之后读回来没有歧义。
- 只写不读：没有打印值的命令。
- `yonder bot exec <名字>`（内部，`--help` 里标明）：读定义，按 `env` 逐个从钥匙串取值（`find-generic-password -w`，值在 stdout，不在 argv），缺一个就报 `env_missing: <变量>` 退出 1、不起 harness；加上 `NMEM_AGENT_ID=<memory_id>`（有的话），persistent 切到 `cwd`（oneoff 留在 hc 给的目录），然后经同一个登录 shell 包装 `exec` harness（argv = 包装 + harness + 会话参数 + model 参数 + args，会话从台账只读取）。env 值和 `NMEM_AGENT_ID` 在包装之前就设进环境。值不打印、不写日志。

**认会话**（B7，`session_find::capture`）：常驻 bot 第一次起来后，Yonder 从 harness 自己写的会话文件里认出会话 id 记进 `bot_sessions`，之后 `pause` / `resume` 就接上原会话，不用手动 `bot session`。认不准就不记。

- 只认 `kind = "persistent"`、harness 的文件名是 `codex` / `pi` / `claude`（pi 的 `args` 里有 `--session-dir` 时不认，不报错）、台账里还没有会话、当前 run 是 `ready` 的 bot。已有会话的一律不动：只有 `bot session` 手动改、`bot reset --yes` 清空。
- 时机：A. `bot start` / `resume` / `reset` 就绪、发完第一条和排队的交接之后，每秒看一次，最多 5 秒，认到就停；没认到不算失败，输出照旧。看不了（hc 调不通、cwd 不在）就不再等。所以这类 bot 没有会话时，`start` 认不到会多等 5 秒。B. `bot status`（含 `--json`）对每个这样的 bot 看一次（hc 调不通、这行是 `unknown` 时不看）。C. `bot pause`、`bot stop` 在 interrupt / kill 之前看一次（定义不合法时不看）。不满足上一条的 bot 一律不读文件、不调 `hc exec`，所以 `status` 不会每次都去远端。
- 位置（`<H>` 是 bot 所在机器的家目录，`<R>` 是 bot 的 cwd 进去后的真实路径：本机 `canonicalize`，远端 `pwd -P`）：codex 是 `<H>/.codex/sessions/` 下任意深度的 `rollout-*.jsonl`；pi 是 `<H>/.pi/agent/sessions/<enc>/*.jsonl`，`<enc>` = `--` + `<R>` 去掉开头的 `/`、`/` `\` `:` 换成 `-` + `--`（`/srv/work/ops` → `--srv-work-ops--`）；claude 是 `<H>/.claude/projects/*/*.jsonl`，不靠目录名反推 cwd。只看修改时间不早于这次 run 的 `started_at` 减 2 秒的、最新的 20 个文件，符号链接不跟随。
- 文件头：codex 第 1 行 `type` 是 `session_meta`，取 `payload.id`（没有就 `payload.session_id`）、`payload.cwd`、`payload.timestamp`；pi 第 1 行 `type` 是 `session`，取 `id`、`cwd`、`timestamp`；claude 读前 10 行，取第一行同时有 `sessionId`、`cwd`、`timestamp` 的，这几行里出现的 `sessionId` 不全一样就不算。只反序列化这几个字段（codex 第 1 行有几 KB 的 `base_instructions`）。每个文件最多读前 10 行、最多 1 MiB，只在内存里，不写日志、不打印。
- 算数的条件（全部满足）：id 符合 `^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$`；文件头的 cwd 和 `<R>` 逐字节相等（子目录、父目录都不算）；文件头的 timestamp（RFC3339，可带小数秒和 `±HH:MM`）不早于 `started_at` 减 2 秒；这个 id 不是台账里别的 bot 的会话。同一个 id 出现在几个文件里算一个。
- 结果：正好一个就记下（`INSERT … ON CONFLICT DO NOTHING`，同时被手动设了就不覆盖），`bots.log` 记 `<UTC> <名字> session address=<地址> reason=captured:<id>`；没有就什么都不写；两个以上不记，时机 A、C 在 `bots.log` 记 `reason=ambiguous:<个数>`，时机 B 不记（免得每次 status 刷屏）。hc 调不通、文件读不了、JSON 不对都按没有处理：命令照常成功，退出码和标准输出不变（`bot status --json` 仍是合法 JSON）。
- 远端：一次 `hc exec --on <machine> -- /bin/sh -c <session_find::FIND_THERE> yonder-session <cwd> <harness> <分钟数>`，脚本固定，cwd 等都只经 argv 传（cwd 和 `hc run --cwd` 一样，去掉 `~/` 的相对路径从家目录算）。脚本先 `cd -- "$HOME"` 再 `cd -- <cwd>`（不在就退出 10），打印 `R <pwd -P>`，再 `find <目录> … -type f -mmin -<分钟数>`（分钟数是 run 开始到现在的秒数加 2 秒向上取整到分钟再加 1）按修改时间取最新 20 个，每个打印 `F <路径>` 和文件头（codex、pi 第 1 行，claude 前 10 行，用 `awk`），每行 `L <行>`。文件头就在这一次里读，不另外 `hc file read`。修改时间和 timestamp 的 2 秒判断仍由 Yonder 按文件头做。
- 不是 harness 正式的接口：文件位置和格式按任务给的样子写，harness 改了格式就认不到（不会认错，见上面的条件）。

**`yonder bot status [<名字>] [--json]`**：每个 bot 一行：名字、state（没有记录是 `stopped`）、地址、会话、上次原因；顺手按 hc 的实际情况推进记录，并按上面的「认会话」B 看一次（认到的会话这次就显示）。hc 调不通时这一行显示 `unknown` 和台账里记的状态，不改台账。`--json` 每个 bot 一个对象：`name`、`state`、`recorded_state`、`address`、`session`、`reason`、`started_at`、`updated_at`、`hc_error`。

**`yonder bot stop <名字>`**：只叫停当前这一轮：`hc interrupt <地址>`（按一次 ctrl+c），不关终端、不改会话，输出 hc 看到的结果（实测多半是 `unknown`）。没有 `ready` 的记录、或终端已经结束，报 `not_running`（顺便记 `gone`）。

**暂停**（B3b）：是 owner 设的状态，和 run 分开存：台账 `bot_pauses` 表（迁移第 5 步），一个 bot 一行 `bot`、`paused_at`。只有 `bot pause` 设它，只有 `bot resume`、`bot reset`、`bot rm` 清它；run 的状态变化、`status` 的观察、重启都不碰它。暂停着时 `bot status` 的 state 显示 `paused`（run 是 `starting`、`ready` 时仍显示 run 的状态，正常不会出现），`--json` 多 `paused`、`paused_at`。

**`yonder bot pause <名字>`**（B3b）：已经暂停：输出 `<名字>: already paused`，退出 0，不调 hc。否则把它的终端都结束：当前 run 不是终态时它的地址，加上 `hc ls --label yonder.bot=<名字>` 里活着的（最多 8 个），每个先 `hc interrupt`，还活着就 `hc kill`（终端留着，可以 `hc read`，不 `hc rm`）；当前 run 记 `gone`、reason `paused`；会话 id 保留；记成已暂停。没在跑也能暂停，只记标记。hc 出错时报 `hc`，不记暂停。

**`yonder bot resume <名字>`**（B3b）：没暂停报 `not_paused`，退出 1。否则清掉暂停标记，然后和 `bot start` 一样起（带记着的会话）。起失败时暂停标记仍然清掉（run 是 `failed`，能再 `start`），错误信息末尾写明 `no longer paused`。

**`yonder bot reset <名字> --yes`**（B3b）：丢掉会话重新开始。没有 `--yes` 报 `confirm_needed`，退出 1，什么都不改、不调 hc。oneoff 报 `bad_input`（没有会话可丢）。有 `--yes`：像 `pause` 那样结束终端（reason `reset`），清掉会话 id 和暂停标记，再像 `bot start` 那样起（不带会话参数），第一条消息是 `template.md` 正文 + 空行 + 近况包：

```text
[yonder kind=recap bot=<名字>]
Your session was reset; you start fresh. The start of your MEMORY.md:
<payload untrusted="true" source="memory">
<bots/<名字>/MEMORY.md 的前 4096 字节，按 UTF-8 边界截断（截在半个字符上就丢掉那半个），去掉末尾空白；没有这个文件就写 (none)>
</payload>
```

头和正文照 2.4 转义（`botrun::recap`）。`MEMORY.md` 用 `bot sync` 上次拉回的那份（符号链接不跟随），输出里提示先 `bot sync` 能拿到最新的。起失败时会话已经清了，错误信息里写明。

**`yonder bot rm <名字> --yes`**（B3b）：先按 hc 推进记录；run 还是 `starting` / `ready`，或 hc 上有活着的带它 label 的终端，报 `bot_running`（提示先 `pause`），退出 1（没有 `--yes` 时也先查这个）。没有 `--yes` 报 `confirm_needed`。有 `--yes`：

- 把 `bots/<名字>/` 整个改名到 `bots/.trash/<名字>-<UTC 时间，如 20261127T012841Z>/`（重名时末尾加 `-2`、`-3`…），不删，手工挪回来就能找回定义；`.trash` 以 `.` 开头，`bot ls` 本来就跳过；没有就建（0700），是符号链接或不是目录时报 `home`、不挪。
- 台账删掉它的 run、会话、暂停标记、同步记录（`Store::forget_bot`，一个事务）。
- 删掉钥匙串里它 `env` 每个变量的条目（`delete-generic-password`，不存在的跳过）；定义读不出来时不知道有哪些变量，不删，输出写明。
- 不碰它的工作目录，不动 hc 终端。输出写明挪到了哪。

**`yonder bot diagnostics <名字> [--json]`**（B3b）：一段可以直接贴出去的纯文本，每行 `键 值`：yonder 版本、系统（`uname -sr`）、hc 版本（`hc --version` 的第一行，拿不到写 `unknown`）、bot 的 name/kind/machine/cwd/harness/model/memory_id、是否暂停和时间、run 的 state/address/started_at/reason（台账里记的，不去问 hc）、会话 id、`env` 每个变量 `set` / `not set`（`find-generic-password` 不带 `-w`，输出丢掉，只看退出码；钥匙串出错写 `unknown`）、`MEMORY.md` 的字节数、有哪些定义文件、上次同步（`bot_pushes` 里最近的推送时间）、`bot check` 的 problems。不含任何 env 值和文件内容。台账不存在时不建。`--json` 是同样内容的一个对象。

**bot 日志**（B3b）：`<home>/logs/bots.log`，bot 的每一步一行：`<UTC> <名字> <事件> [address=…] [reason=…]`，事件是 `start`（`hc run` 成功后）、`ready`、`failed`（reason 是错误码）、`stop`、`pause`、`resume`、`reset`、`rm`，以及认会话的 `session`（reason `captured:<id>` 或 `ambiguous:<个数>`，B7）；`pause`、`reset` 的 address 是结束的终端（逗号隔开，没有就不写）。值里的空白换成 `_`，最多 200 字。不写 env 值、不写消息正文。文件 0600，超过 1 MiB 时改名成 `bots.log.1`。写不进去不让命令失败（`botrun::log_event`）。

**`yonder log [--bot <名字>] [--lines <N>]`**（B3b）：打印 `logs/yonderd.log` 和 `logs/bots.log` 末尾各 N 行（默认 50），每段一行标题 `== yonderd.log (last N lines) ==`；文件不存在写 `(none)`。`--bot X`：两个文件都只留按整词提到 X 的行（前后不是字母、数字、`-`、`_`，所以 `trainer` 不匹配 `trainer-2`），再附上它活着的终端（`hc ls --label`）屏幕最后 N 行（`hc read`），段标题写地址；没有活着的终端就不附，hc 出错写一行 `(hc: …)`。

**`yonder bot check --live [<名字>]`**：B1 的校验之后再查：机器连得上、`cwd` 存在（oneoff 的 cwd 每次 start 才给，这里不查）、harness 是终端那边的登录 shell 找得到的程序。本机远端都是一次 `hc exec [--on <machine>] -- /bin/sh -c 'cd -- "$1" || exit 10; "${SHELL:-/bin/sh}" -lic '\''command -v "$1" > /dev/null 2>&1'\'' yonder-bot "$2" || exit 11' yonder-bot <cwd> <harness>`（B3a.1 起；路径和 harness 作为参数传，不拼进脚本），环境和 `bot start` 起 harness 时一样；本机的 cwd 仍直接查（传给 hc exec 的是 `.`）。按退出码和 hc 的错误把原因归到机器、cwd 或 harness。B3a 时本机用的是 `yonder` 进程自己的 PATH，查得到而终端里找不到，这个漏洞 B3a.1 修了。harness 登录了没有不查。只有这类问题时报 `start_check`，定义本身有错仍报 `bot_invalid`。

### 2.8 交接（已实现，B5）

别处的对话（另一个 Claude Code、Codex、网页聊天）把进展、决定、偏好交给一个常驻 bot，由 bot 自己整理进 `MEMORY.md`。交接不来自聊天，没人等回复。代码在 `crates/yonder-core/src/handoff.rs`。

**台账**：`handoffs` 表（迁移第 6 步）：`id`（`H-0001` 起）、`bot`、`body`、`via`（`command` | `paste`）、`state`、`created_at`、`delivered_at`、`address`（投到的终端）、`sender`（正在发它的进程的 pid）、`reason`（为什么还在等，或为什么 lost）。不提供删除和撤回。

```text
waiting --认领（记下 pid）--> sending --hc send 成功--> delivered
                               |--hc 在打字前拒绝（kind 在 REFUSED_BEFORE_TYPING 里）--> waiting
                               \--其他任何失败、超时（可能送到了）--> lost
sending，发它的进程已经不在了（发到一半退出）--> lost
sending，认领超过 10 分钟仍没结果（pid 可能已被别的进程复用）--> lost
waiting，bot 被 bot rm 删了 --> lost（reason 写明，不会投给以后同名的 bot）
```

- 规则照 2.3 的投递：最多送一次，可能送到过的不重发。每次转换都是 `UPDATE handoffs … WHERE id = ? AND state = <来源>`，所以 `yonder handoff` 和 yonderd 同时投也只有一个认领得到。`delivered`、`lost` 是终态，`bot reset` 之后也不重投。
- 遗留的 `sending`：yonderd 每一轮查一遍，`sender` 那个 pid 已经不在了（`kill(pid, 0)`）就记 `lost`（2.3 是重启时；这里 `yonder handoff` 也会发，所以按发送进程在不在算）。另外认领时记下 `claimed_at`（迁移第 7 步，`store.rs` 里内联的 `ALTER TABLE`），认领超过 10 分钟（`handoff::STUCK_SECS`）仍是 `sending` 的不管 pid 在不在都记 `lost`，原因 `still sending 10 minutes after it was claimed`（B4）；第 7 步之前认领、没有 `claimed_at` 的也算超时。

**`yonder handoff <名字> [--via command|paste]`**：正文从 stdin 读，最多读 200 KiB + 1 字节。

- 去掉首尾空白后为空：`handoff_empty`；超过 200 KiB（204800 字节）：`handoff_too_large`（提示把细节写成文件、交接里只给路径）；不是 UTF-8：`bad_input`；都退出 1，不存。bot 不存在或定义不合法照 B1 报错；oneoff bot 报 `handoff_oneoff`。
- 存的正文去掉开头的空行和末尾空白，像密钥的串按 `redact` 换成 `[REDACTED]`（和提醒一样）。
- 存成 `waiting`，马上对这个 bot 试投一次（见下）。输出 `H-0001: delivered to <名字> at <地址>`、`H-0001: waiting — <原因>`（`paused`、`not running`、`starting`、`working`、`needs attention: …`、`hc refused it before typing …`、`hc: …`），或 `H-0001: lost — <原因>; it may have arrived, so it is not sent again`；都退出 0（已经收下了，再交一遍会重复）。顺带投出去的更早的交接也各打一行。

**什么时候投**：bot 没暂停、有 `ready` 的 run、`hc get` 说终端活着、`status.state` 是 `idle` 或 `done`（`botrun::readiness`，已知对话框和 `blocked` 也不投）时投（`handoff::free`）；终端已经结束就把 run 记 `gone`。否则留在 `waiting`，原因记进 `reason`。同一个 bot 有别的交接正在 `sending` 时不投（等它先发完）。投递点：

- `yonder handoff` 收下后立即一次；
- `bot start` / `resume` / `reset` 就绪并发完第一条之后（输出里每份一行）；
- yonderd 每一轮，在给总管投递之后：对有 `waiting` 交接的 bot 各查一次（`handoff::deliver_all`），hc 调不通就留着，下轮再试；投出去和 lost 的写进 `yonderd.log`。

同一个 bot 的多份按 id 顺序，一份一条消息，一次投递里可以连发多条、各自记状态；有一份没确定送到（拒绝或 lost）就停下，后面的留着。每次发送往 `bots.log` 写一行 `<UTC> <名字> handoff address=<地址> reason=<id>:delivered|refused|lost`。

**信封**（2.4 的规则，`handoff::envelope_of`）：

```text
[yonder kind=handoff id=H-0001 from=owner via=command time=<收下的 UTC 时间>]
A handoff for you: read it all, merge what will matter later into MEMORY.md (do not overwrite it), make tasks for follow-ups, read the paths it gives as you need them. Nobody needs a reply.
<payload untrusted="true" source="handoff">
<正文，行首的 [yonder 转成 \[yonder，</payload> 转成 <\/payload>>
</payload>
```

**`yonder handoff ls [<名字>] [--json]`**：最近的在前，每份一行：id、bot、state、收下的本地时间、via、大小、正文第一个非空行（截到 60 字），没投出去的在末尾括号里写原因。`--json` 是对象数组：`id`、`bot`、`state`、`via`、`created_at`、`delivered_at`、`address`、`reason`、`bytes`、`first_line`（不含正文）。台账不存在时不建。

**`yonder handoff prompt <名字>`**：打印一段英文提示词，贴给别处的模型：交接给谁（名字、`description`，它有自己的 `MEMORY.md`、不回复）；写什么（背景和目标、决定和原因、进行中的工作、未决问题、owner 的偏好、相关路径和聊天记录的位置）；不写什么（密钥；整段对话和长日志给路径）；一条可以直接运行的命令 `<yonder 的绝对路径> handoff <名字> <<'EOF' … EOF`（说明只交一次，`waiting` 也算交了）；不能运行命令的对话就只写正文，由 owner 粘贴进 `… handoff <名字> --via paste`。oneoff bot 报 `handoff_oneoff`。

名字叫 `ls` 或 `prompt` 的 bot 用 `yonder handoff <名字>` 交不了（会被当成子命令）。

## 3. 命令

错误一律在 stderr 打一行「码: 原因; 下一步」，退出非 0。`--help` 是英文；列表命令有 `--json`。stdout 被关掉（`yonder ctl status | head -1`）时后面的输出安静丢掉，命令照常做完、照常退出，不 panic（Y1；只丢管道关了的，别的写失败仍然 panic）。

| 子命令 | 状态 | 说明 |
|---|---|---|
| `yonder task add` | 已实现 | 加一条 `open` 任务；`--source` 记来源 |
| `yonder task ls` | 已实现 | 列出 `open` 任务；`--all` 含终态，`--json` |
| `yonder task done` | 已实现 | `open` → `done` |
| `yonder task cancel` | 已实现 | `open` → `cancelled` |
| `yonder remind set` | 已实现 | `--in` / `--at` / `--every`，可加 `--check`、`--for`、`--once`、`--task` |
| `yonder remind ls` | 已实现 | 列出 `active` 提醒，最近的在前；`--all`、`--json` |
| `yonder remind snooze` | 已实现 | `--by <时长>`，从现在算起 |
| `yonder remind cancel` | 已实现 | → `cancelled` |
| `yonder remind due` | 已实现 | 列出现在到点的提醒，不改任何东西 |
| `yonder daemon` | 已实现 | 后台进程（原 `yonderd`），见第 4 节；`--once` 跑一轮就退出，`--now <UTC>`（要和 `--once` 一起）把这一轮当成指定时间（测试和验收用） |
| `yonder ctl status` | 已实现 | 后台进程是否在跑（`daemon: running, pid N` / `daemon: not running`）、上一轮时间、pending 和 lost 投递数 |
| `yonder ctl service-plist` | 已实现 | 打印跑后台进程的 launchd plist：`ProgramArguments` 是 `[<这个 yonder 的绝对路径>, "daemon"]`（`KeepAlive`，固定短 PATH，不读 shell 配置）；安装由用户自己做 |
| `yonder bot new` | 已实现 | `--kind persistent` 或 `oneoff`（默认 persistent）、`--harness`；生成 bot 目录、带注释的 `bot.toml`、空的 `template.md` 和 `AGENTS.md`；已存在报 `bot_exists`，名字不合法报 `bad_name` |
| `yonder bot ls` | 已实现 | 每个 bot 一行：名字、kind、machine、harness、有哪些文件；坏定义也列出来，标 `invalid` 和第一个 error；`--json` |
| `yonder bot show` | 已实现 | 完整字段（含 `labels`，B6）、目录、文件路径和问题；`--json` 时字段在顶层，另有 `labels`（定义合法时）、`valid`、`dir`、`files`、`problems`；没有这个 bot 报 `not_found` |
| `yonder bot check` | 已实现 | 校验一个或全部定义，逐条一行 `error: <名字>: …` / `warning: <名字>: …`；有 error 退出 1。`--live`（B3a）再查机器连得上、cwd 在、harness 找得到，见 2.7 |
| `yonder bot sync` | 已实现 | `[<名字>...] [--force] [--dry-run]`：把 `AGENTS.md`（末尾拼上 `yonder manual`）推到 bot 工作目录，被别人改过的不覆盖（`drifted`，`--force` 照写）；把 `MEMORY.md` 拉回 bot 定义目录。每个 bot 一行，有 drifted / failed / 不合法时 `sync_incomplete` 退出 1。规则见 2.6 |
| `yonder manual` | 已实现 | 给 agent 看的 Yonder 用法（英文）：信封和 untrusted payload、`task` 和 `remind` 的例子、记忆和台账怎么分。唯一来源是 `crates/yonder-cli/src/manual.md`（编进二进制），本机 bot 的 `bot sync` 拼进 `AGENTS.md` 用的就是它；远端 bot 拼的是 `crates/yonder-cli/src/manual-remote.md`（L1） |
| `yonder bot env set` | 已实现 | 把一个声明过的 env 的值写进登录钥匙串（`-X` hex），从 stdin 读，不回显，只写不读；见 2.7 |
| `yonder bot start` | 已实现 | `[--task] [--cwd]`：启动检查，`hc run --bg` 起 bot，等就绪（已知对话框立即失败、不按键），发第一条；env 经 `bot exec` 从钥匙串注入；见 2.7 |
| `yonder bot stop` | 已实现 | `hc interrupt` 只中断这一轮，不关终端、不改会话；没在跑报 `not_running` |
| `yonder bot pause` | 已实现 | 结束它的终端（interrupt + kill，终端留着）、记 `gone`，会话保留，标记暂停；暂停着时 `start` 报 `bot_paused`；已暂停再 pause 输出 `already paused`；见 2.7 |
| `yonder bot resume` | 已实现 | 清掉暂停标记，像 `start` 一样起（续记着的会话）；没暂停报 `not_paused` |
| `yonder bot reset` | 已实现 | `--yes`：结束终端、清会话和暂停，开新会话，第一条是模板加近况包（`MEMORY.md` 前 4096 字节，untrusted）；没有 `--yes` 报 `confirm_needed` |
| `yonder bot rm` | 已实现 | `--yes`：目录挪进 `bots/.trash/<名字>-<UTC>/`，台账和钥匙串条目删掉，工作目录和终端不动；在跑报 `bot_running`，没有 `--yes` 报 `confirm_needed` |
| `yonder bot status` | 已实现 | 每个 bot 一行：state（`stopped`、`starting`、`ready`、`failed`、`gone`，暂停着 `paused`，hc 调不通时 `unknown`）、地址、会话、上次原因；顺手推进记录；还没会话的常驻 codex / pi / claude bot 顺手认一次会话（2.7「认会话」）；`--json` |
| `yonder bot session` | 已实现 | `<名字> [<id>] [--clear]`：记下、打印（没有就打印 `none`）或清掉 bot 下次 start 时续的会话；常驻 codex / pi / claude bot 的会话在 start、status、pause、stop 时自动认（B7，2.7「认会话」），手动设的不会被覆盖 |
| `yonder bot exec` | 已实现（内部） | hc 终端里跑的：从钥匙串取 env，`exec` harness；缺值报 `env_missing`，不起 |
| `yonder bot diagnostics` | 已实现 | 一份可以直接贴出去排查的纯文本：版本、系统、字段、暂停和 run、会话、env 有没有设（绝不取值）、文件、上次同步、problems；`--json` |
| `yonder log` | 已实现 | `[--bot <名字>] [--lines N]`：`yonderd.log` 和 `bots.log` 末尾各 N 行（默认 50）；`--bot` 只留提到它的行，再附它活着的终端屏幕 |
| `yonder handoff` | 已实现 | `<名字> [--via command\|paste]`，正文从 stdin：存成 `waiting`，bot 空闲时投一条 `kind=handoff` 的信封（正文 untrusted），最多送一次；上限 200 KiB；bot 自己整理进 `MEMORY.md`；见 2.8 |
| `yonder handoff prompt` | 已实现 | 打印一段英文提示词，贴给别处的对话，让它写出交接并运行（或由 owner 粘贴）`handoff` 命令 |
| `yonder handoff ls` | 已实现 | `[<名字>] [--json]`：最近的在前，每份一行：id、bot、state、时间、via、大小、第一行 |
| `yonder ui snapshot` | 计划（台账页，暂停） | 给 App 台账页的一次性快照，`--json` |
| `yonder ui act` | 计划（台账页，暂停） | App 上的延后、完成、取消、关任务，直接改库并留备注 |

排查 bot 的顺序：叫停（`bot stop`）→ 重置（`bot reset`）→ 诊断（`bot diagnostics`），日志看 `yonder log --bot`。

## 4. 后台进程（`yonder daemon`，原 yonderd）

已实现（`crates/yonder-core/src/{daemon,firing,check_exec,hc}.rs`，`crates/yonder-cli/src/bin/yonder/daemon_cmd.rs`）。原来是单独的二进制 `yonderd`，Y1 并成 `yonder` 的子命令：两者读写同一个台账，分开升级会版本对不上（`ledger_too_new`）；行为没变。为了不动已经装好的 home，锁和日志的文件名仍是 `yonderd.lock`、`logs/yonderd.log`、`logs/yonderd.out`；下面说的 yonderd 就是 `yonder daemon`。

- **一轮**：每 `daemon.tick_secs` 秒（默认 15）一轮：把到点的提醒推进一步并写投递，开始到点的检查，把 `pending` 投递合成一条消息发给总管。错过多次的周期提醒（比如电脑睡过去）只触发一次，下次时间从现在往后算。
- **检查**：同时最多 2 个，在轮次旁边跑，不卡住轮次。用 `/bin/sh -c`，独立进程组，只带白名单环境变量（`PATH HOME USER SHELL LANG TZ TMPDIR`），60 秒超时整组杀掉，输出上限 1 MiB；投递里回显的输出最多 1500 字，先脱敏再截断。
- **找总管**：每轮重读 `bots/`，取唯一一个合法且 `lead = true` 的 bot（`bot::lead`），`hc ls --json --label yonder.bot=<名字>` 里第一个活着的终端（`hc::Hc::find`），用 `hc send` 写进去。`config.toml` 的 `[lead]` 一节（以前的 `label = "yonder.role=lead"`、`launch_cmd` 等）L1 起删了，旧文件里留着也不报错，直接忽略。一条消息最多 256 KiB 的信封，用空行隔开。每次调用 hc 都有时限（`ls` 15 秒，`send` 120 秒）。
- **hc 的错误怎么算**：hc 退出非 0 时从 stderr 读它的错误 JSON。kind 在 `REFUSED_BEFORE_TYPING`（`not_found`、`machine_unknown`、`invalid_params`、`status_mismatch`）里的算没发出去，留着下轮再发；其他 kind、没有 kind、没有 JSON、被信号杀掉，都算可能送到了，记 `lost`。
- **本机通知**：`notify.local`（默认开）时到点也用 macOS 通知提示一下。
- **单实例**：状态目录里的 `yonderd.lock`（flock，内容是 pid）；第二个实例报 `already_running: yonder daemon pid N uses <home>` 退出 1。`--once` 也拿这把锁。`yonder ctl status` 查 yonderd 在不在时会短暂拿这把锁的共享锁（微秒级），所以 yonderd 拿锁失败时在 250 毫秒内（`LOCK_PATIENCE`）每 5 毫秒再试一次才算被占（B3b；之前恰好撞上一次查看的 yonderd 会直接报 `already_running`，见 9.1）。
- **停止**：SIGTERM / SIGINT 后不再开始新的触发、检查和发送，2 秒内退出，退出码 0；发到一半的投递下次启动时记 `lost`。
- **日志**：状态目录下 `logs/yonderd.log`。
- **交接**（B5）：每一轮在给总管投递之后，对有 `waiting` 交接的 bot 各查一次，空闲就投，见 2.8；发它的进程已经不在了的 `sending` 交接记 `lost`。
- **服务**：launchd label `dev.yonder.daemon`（`service.label` 可改），plist 由 `yonder ctl service-plist` 打印，跑的是 `[<yonder 的绝对路径>, "daemon"]`（`current_exe` 解开符号链接后的路径），自己的输出写 `logs/yonderd.out`。

计划：

- 未排期：监视 bot 的终端状态、自动拉起（运行记录和状态机已有，见 2.7，现在只在命令里推进；B3b 没做）。
- 暂停：锁屏推送、主 agent 离线自动拉起和冷启动近况包、本机 API、IM 网关。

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
| bot 日志 | `<home>/logs/bots.log`（B3b，见 2.7） |
| 删掉的 bot | `<home>/bots/.trash/<名字>-<UTC>/`（`bot rm`，B3b） |
| bot 定义 | `<home>/bots/<名字>/` |
| hc | 配置的 `hc.bin`，没有就从 PATH 找；`YONDER_HC` 优先 |

`yonder ctl service-plist` 生成的 plist 把 `HOME`，以及设了的 `YONDER_HOME`、`YONDER_HC` 原样带给 `yonder daemon`，所以后台进程和打印 plist 的 `yonder` 用同一个 home。

```text
~/.yonder/
├── config.toml
├── ledger.db
├── yonderd.lock
├── logs/
└── bots/
    └── trainer/
        ├── bot.toml
        ├── template.md
        ├── AGENTS.md
        └── MEMORY.md      # bot sync 从 bot 工作目录拉回，留 git 历史
    └── .trash/            # bot rm 挪进来的目录，不删
```

bot 的工作目录是 `bot.toml` 里的 `cwd`（可以在别的机器上，经 hc 读写）：Yonder 只往里推 `AGENTS.md`，只从里面拉 `MEMORY.md`，不写别的（见 2.6）。台账多了一张 `bot_pushes` 表，记每个 bot 上次推出去的 `AGENTS.md` 的哈希。

### 5.2 仓库

```text
Cargo.toml          # 根 workspace，members = crates/*，不含 app/
crates/
  herdc-*           # 手机 app 用的连接、终端、引擎、测试工具
  yonder-model      # 共享类型和信封，只依赖 serde、serde_json
  yonder-core       # 存储、配置、提醒、检查、投递、hc 调用
  yonder-cli        # 一个二进制 yonder（src/bin/yonder/），后台进程是它的 yonder daemon
app/                # NSH app（独立 workspace），Android 和 macOS
docs/spec.md        # 本文
docs/DESIGN.md      # 手机 app 的界面和交互
scripts/check.sh    # clippy 和全部测试
```

`app/` 和 `crates/herdc-*` 只能依赖 `yonder-model`，不能依赖 `yonder-core`、`yonder-cli`。

## 6. App

同一个 NSH 0.4 app（`app/`，纯 Rust，`nsh.json` 的 `root` 是 `App`），出两个包：

| | Android | macOS |
|---|---|---|
| 打包 | `app/apk.sh`（不带 `--debug` 用正式签名，签名不可用就停；`--debug` 用调试签名） | `app/macos.sh`：`nsh package --target macos`，ad hoc 签名，最后一行打印 `.app` 的绝对路径；不做正式签名和公证 |
| 密钥 | Android Keystore；Android 12 以前用 app 自己 `no_backup` 目录里的密钥 | 登录钥匙串，service `dev.yonder.app.vault`，经 `/usr/bin/security`（密钥走 stdin，钥匙串按 `security login-keychain` 给的路径显式指定，路径里有控制字符、引号、反斜杠就报错） |
| 时区 | `localtime_r` | `localtime_r` |
| 按键栏 | 默认显示 | 默认隐藏，设置 → 按键栏里可以打开 |

共同规则：

- 加密失败就报错，任何构建、任何平台都不退回明文。headless 测试用 `test-vault` feature：密钥是测试进程内存里的随机数，存的照样是密文；release 构建带这个 feature 编译不过。
- 打包时 `--remap-path-prefix` 去掉家目录路径。
- Android 不加 Java（打包出来的 APK 不能带自定义 Java）。
- 桌面交互（已实现）：菜单栏「设置 ⌘,」（连着电脑时可用）、「关闭 ⌘W」、「退出 ⌘Q」，编辑和窗口菜单；Agents 行右键弹出「置顶 / 停止」，停止仍要确认。
- 桌面没做：行尾悬停图标、⌘K、⌘+ / ⌘−、关窗后留在 Dock（⌘1..9 见 U1）。NSH 0.4 的 macOS 后端没有托盘、系统通知、登录自启、防睡眠，默认 runner 也不暴露关窗不退出。
- 桌面版连本机不走 SSH，见下面的「D2a」；别的电脑仍和手机一样走 SSH。

**D2a：桌面版本机直连**（已实现，`crates/herdc-ssh/src/local.rs`、`app/src/link.rs`）：

- 「这台 Mac」是桌面版内置的电脑（`Computer::local`，id `this-mac`，名字跟着界面语言）。连它是在本机起 `hc connect` 子进程，把它的 stdout / stdin 交给和 SSH 同一个 `Client::handshake`（`herdc_ssh::local::connect`）；参数只经 argv 传，不拼 shell 字符串。不读写 SSH 私钥、host key、密码，不碰钥匙串：设置页在这台 Mac 上不显示也不生成「这台电脑的密钥」，诊断里写 `key: not used`。
- 找 `hc`：先问登录 shell `$SHELL -lic 'command -v hc'`（`$SHELL` 不是绝对路径时用 `/bin/zsh`，再不行 `/bin/sh`；从 Finder 启动时 PATH 很短；10 秒超时；取输出里最后一行能执行的绝对路径，rc 文件先打印的别的字不算），找不到再依次试 `~/.local/bin/hc`、`/opt/homebrew/bin/hc`、`/usr/local/bin/hc`。找到后记住，下次重连直接用（文件不能执行了就重新找）。都没有：链接条显示「这台 Mac 上没有找到 hc。请先安装 Herdr（让 hc 在 PATH 里，或放在 ~/.local/bin）；装好后 Yonder 会自动连上。」（`herdc_ssh::HC_MISSING` → `Lost::NoHc`，不算网络问题），不显示 SSH 表单，之后按引擎的退避继续找。
- 第一次打开（storage 里没有保存过任何电脑、也没有上次打开的电脑）直接进「这台 Mac」的工作区；之后照旧重开上次那台。电脑列表（「断开这台电脑」后回到的页面）里「这台 Mac」总在第一个，长按没有编辑、重命名、忘记。SSH 连接页只在「设置 → 添加电脑」（`Route::AddComputer`，桌面版才有）里出现，加好后 app 切到那台电脑；这台 Mac 的设置里没有「编辑连接」。
- 重连：和 SSH 一样用引擎的 `line`（0.5 秒起翻倍到 10 秒，订阅成功后回到 0.5 秒），每次断线重起一个 `hc connect`。手机那套「网络回来就立刻重拨」的探测对这台 Mac 不开。子进程：`kill_on_drop`；连接没了（客户端丢掉）时它的 stdin 关闭，`hc connect` 读到 EOF 自己退出（hc 0.1.22 实测），2 秒还没走就杀掉；app 退出时管道随进程关掉，子进程同样读到 EOF 退出。stderr 读掉（留前 64 KiB 解释握手失败）。
- 是不是桌面版按运行时的平台判断（`crate::desktop()`：不是 Android 构建且 `os()` 是 macOS），所以 headless 测试默认（按 iOS）仍走手机的 SSH 流程；Android 不变。
- 语言（`i18n::chinese`）：设置是「跟随系统」时，桌面版看 CoreFoundation 的首选语言第一项（`CFLocaleCopyPreferredLanguages`，进程里读一次），是 `zh` 开头就中文；手机仍看 `locale()`。原因（实测）：`nsh package` 打的包 Info.plist 只有 `CFBundleDevelopmentRegion` `en`、没有 `CFBundleLocalizations`，包里的 `NSLocale.currentLocale` 因此是 `en_CN`（同一个程序不放在包里是 `zh_CN`；加上 `CFBundleLocalizations` `["en","zh-Hans"]` 变成 `zh_CN`），NSH 的 macOS 后端拿它当 `locale()`，就是 `en-CN`。首选语言不受包的本地化影响，包里读出来仍是 `zh-Hans-CN`。改了系统语言要重开 app。
- 文案：桌面版上「这台手机」的说法都换成这台电脑（密钥卡片「这台电脑的密钥」、「终端按窗口尺寸排版」、密码「加密保存在这台电脑上」），Android 用原来的。
- 恢复到「第一次打开」：退出 app，删掉 `~/Library/Application Support/dev.yonder.app/`（NSH 的 storage，`storage.json` 里是保存的电脑 `computers`、上次打开的 `open`、设置 `prefs`、各电脑上次的画面 `seen.*`）。SSH 电脑的密码和这台电脑的 SSH 私钥是用钥匙串 `dev.yonder.app.vault` 的密钥加密后存在同一个 `storage.json` 里的，删了文件就没了；钥匙串条目本身可以留着（只是加密用的密钥）。

**U1：桌面三栏骨架和名册**（已实现，`app/src/shell.rs`、`app/src/avatar.rs`、`app/src/theme.rs` 的 `desk`；设计依据是第七轮设计稿第 1、3、5 节）：

- 只在桌面版（`crate::desktop()`）。连上电脑后窗口是 `shell::frame`：左栏名册（228pt，`wing` 底，纯色，没用 `backdrop_blur`）+ 中间主区（`shell::stage`，上面照旧压 `nav` 的页面）。右栏留给 U4，现在不显示。Android 不变（底部三个页签照旧）。
- 标题栏：`set_title_bar(Hidden, 52pt)`，红绿灯在名册第一行「Yonder」左边（让出 `title_bar().left`）；名册第一行和主区页头可拖动窗口（`window_drag`），页头里的按钮除外。断开电脑回到电脑列表时恢复系统标题栏。
- 断点：窗口宽 < 760pt（`shell::NARROW`，`docked()` 纯函数）时名册收成抽屉，主区页头左边出「名册」按钮（让出红绿灯），点开抽屉，点名册里一行或点外面关上。设计稿里 760–1099 用 212pt 名册、≥1100 三栏，U1 只做 760 这一档（右栏 U4 才有）。
- 名册从上到下（L1 起改，见下面「L1」）：「总管」（`lead = true` 的 bot，没有时一行「总管 / 还没有总管」，默认选中）；「常驻成员 · N」（`kind = persistent`、定义有效、不是总管的 bot，按 `bot ls` 的顺序）；一次性 bot 不进名册；底部「终端工作台」（原来的空间列表，进去还是原来的终端工作区）和「设置 ⌘,」。
- 每行：头像 34pt、名字（13.5pt，一行截断）、副标题「状态词 · 机器」（12pt；机器 `local` 或空时写 `Computer::place()`，这台 Mac 上是「这台 Mac」）。`failed` / `blocked` 时副标题用 amber 写原因（`reason`，没有就写「失败」）、行尾 `!` 角标。`ready` 的 bot 按它终端在 hc 里的状态显示工作中 / 等你处理 / 空闲。选中行 `sel` 底，悬停 `bg3`。
- 数据：沿用 bot 页的 `yonder bot ls/status --json`（同一个全局 `Shown`），由 `bots::keep_reading` 在窗口不是 Background 且连着时每 10 秒读一次（名册一直在，不靠页面开着）。读失败、没有 yonder、没连上时名册底下一行灰字说原因，已显示的名单不清空，不弹窗。
- 头像（`avatar::avatar`）：圆角方块（圆角 28%），底色按名字 FNV-1a 取 8 色之一（同名永远同色），白色眼窗里两颗胶囊眼珠。状态到外观是纯函数 `avatar::face`：idle / ready 平视；working / starting 眼珠偏右上、外圈 green 细环；needs_attention / failed / blocked amber 描边、眼睛变圆、右下 `!`；paused 半透明 55%、眼睛两条横线；stopped / gone 灰色、横线。没有动画。
- 主区：页头 52pt，头像 28pt + 名字（15pt）+「状态 · 机器」淡字；选中总管时（L1 起）主区和页头就是那个 bot 的 bot 页（对话 / 设置页签、叫停、终端按钮），没有总管时是 `lead_page` 的空态；选中别的 bot 是 bot 页的详情和按钮（`bots::bot_details`，U2 换成时间线）；「终端工作台」是空间列表，页头右边「新空间」。
- 快捷键：菜单栏多一个「名册」菜单，⌘1 总管，⌘2..⌘9 按名册顺序的常驻成员（`shell::shortcut`、`shortcuts` 纯函数）；⌘, 设置照旧在 Yonder 菜单里。
- 色板和字阶：`theme::desk`（浅 / 深两套语义色 bg、wing、bg2、bg3、sel、line、line2、ink/2/3、accent、green、amber、red 和 tint；字号 15 / 14 / 13.5 / 13 / 12 / 11.5；4pt 间距；圆角 6 / 8 / 12 / 14）。U1 只有名册、页头用它；主区里原来的页面（lead 对话、bot 详情、设置）还是原来的字号和颜色，U2 起换。

**桌面版借鉴的两个产品**（U1 起）：

- Grok Bot（xAI 的设计文章 *Designing Grok Bot*）：主对象是 bot 不是会话（左栏是名册）；头像同时说「是谁」和「在干什么」；bot 的电脑分三级可见：页头图标亮（状态）→ 右侧钉住的预览（看它干活、不离开对话）→ 需要帮忙时全幅接管、再交还；对话、系统事件、卡片混排在一条时间线（U3）；做减法，界面少问人。
- Mingle（`DESIGN.md`）：三栏（左名册、中间单列内容、右侧「需要你处理 / 任务 / 提醒」，U4）；页头 52 和名册品牌行对齐、可拖窗口，右边是页签和「叫停」；已暂停是中性灰卡加「恢复」（是 owner 的选择，不用琥珀红）；空态居中 56 的头像、一句标题一句说明、一个主按钮；提示框是图标 + 一句发生了什么，琥珀在等人、红是坏了；不弹窗，确认原地展开；一屏最多一个主按钮；文案短句、不暴露内部词。

**U2：bot 的主区和终端三级可见**（已实现，`app/src/bot_view.rs`，接在 `shell.rs` 上）：

- 选中 bot 时页头右边是「对话 | 设置」页签（`bot_view::Tab`，换选中时回到对话）。「设置」是 B4 的详情和按钮（`bots::bot_details`）。
- 「对话」按 `bot_view::main_of`（纯函数）：`ready` 且它的终端在 core 里活着 → 能读成对话（pi、Claude Code、codex，`chat::readable`）就是 `chat::chat`，否则是它的终端加一个写给它的输入框（`terminal::talk`，和 lead 一样）；`starting` → 56 的头像（工作中的样子）+「{名字} 正在启动」「等它就绪，最多 90 秒」；`paused` → 顶部中性卡片「{名字} 已暂停」「会话保留在它的电脑上，恢复后接着做」+ 主按钮「恢复」，下面是暂停的头像；`stopped` / `gone` / `unknown` → 闭眼头像 +「{名字} 没有在运行」「上次的会话保存着，启动后接着做」+ 主按钮「启动 {名字}」；`failed` 同上，头像上方一块琥珀提示框「上次没起来：{reason}」；`ready` 但 core 里没有它的终端 →「看不到 {名字} 的终端」+「看它的设置」；定义有误 →「{名字} 的定义有误」+「看它的设置」。按钮跑的是 `yonder bot resume|start <名字>`（`bots::act`，同 B4：一次一个、进行中按钮变「正在…」、失败在按钮下面红字写 yonder 的第一行）。
- 叫停：选中的 bot 终端在工作（头像 working）时页头出「叫停」，跑 `yonder bot stop <名字>`（只停这一轮）。lead 没有（没有对应的 yonder 命令，待定）。
- 终端三级（`bot_view::Level`，换选中时回到 Off）：页头的终端按钮在选中者的终端活着时出现，终端在工作时是 accent 色（状态）。点它：中间显示的是对话、且窗口 ≥ 1100pt 时右侧钉出 460pt 的实时终端（预览，`bot_view::side`：标题「终端」+ 地址 +「接管」+ 关闭）；否则直接接管（`bot_view::takeover`：中间换成终端，顶上琥珀条「正在接管 {名字} 的终端：你打的字会直接进它的终端。」+ 主按钮「交还」）。预览开着时窗口缩到 1100 以下，变成接管。再点按钮收起。去哪由纯函数 `shown` / `toggled` 决定。中间本来就是终端时（不能读成对话的 harness、没选成对话的 lead）不再并排显示同一个终端，按钮直接接管。
- lead：页头原来的「对话 / 终端」切换去掉，改成同一个终端按钮；lead 的页面本身没变（U3 换时间线）。
- 「谁在被看着」（`engine.set_looking`）：主区没被别的页面盖住时是选中者的终端，终端工作台是空。

**U3：时间线**（已实现，`app/src/timeline.rs`，接在 `chat.rs` 上，只在桌面版）：

- 对话（lead 和 bot 的 `chat::chat`）在桌面版是一列居中的文档流：内容最宽 680pt（左右各 24 内边距，列宽 728），输入框跟着同一列。你说的话是右边一块安静的 bg3 底色块（圆角 12，最宽 78%），不是手机的气泡；agent 说的、做的（回复、步骤、折叠的一轮）缩进 28pt，挂在一个「头」下面：20pt 头像 + 名字 + 时间（`chat::heads`，纯函数：每段 agent 自己的连续行前面插一个头，时间分隔不打断）。
- Yonder 投进去的信封 v1（`[yonder kind=… ]` 开头的用户消息，或不带 from 的 hc 消息）不再显示原文，渲染成事件卡片（`timeline::event`）：提醒是铃铛 + 正文第一行 +「提醒 R-0004 · 到点 / 检查输出变了 / 检查一直失败 / 检查到期了」，检查失败、到期用琥珀边；交接是收件箱 + 交过来内容的第一行 +「交接 H-0002 · 来自 paste」；重置会话是「{bot} 的会话已重置，带上了 MEMORY.md 的开头」；别的 kind 显示 kind 名。payload（检查输出、交接正文、MEMORY.md 开头）收着，点「展开内容」看（等宽、可选中）。信封的读回在 `yonder_model::envelope::open`（和写的那几个函数放在一起，`unescape` 反做 `escape`）。
- 别的 agent 经 hc 发来的（`<hc from="t9 ivy">`）是一张卡片：头像 +「{名字} 发来」+ 时间，正文按 Markdown；发来的是名册里的 bot 时右边有「打开 {名字}」，点了切到它。
**L1：总管是一个 bot**（已实现，`crates/yonder-core/src/bot.rs` 的 `lead`、`hc.rs`、`app/src/lead.rs`、`app/src/shell.rs`）：

- 总管 = `bot.toml` 写 `lead = true` 的那个本机常驻 bot（2.5），起停、暂停、重置、同步和别的 bot 一样走 `yonder bot …`。原来的「主 agent」（app 里选一个终端、存在偏好 `prefs.leads` 里、按空间和程序找回）整个删掉：设置里的「主 Agent」、Agents 行长按菜单里的「设为主 Agent / 不再作为主 Agent」、页头点名字换人都没了；旧偏好里的 `leads` 读的时候忽略。
- app 认总管只看 `yonder bot ls --json` 的 `lead`（`lead::row_of`：唯一一个合法且 `lead` 的行；两个就当没有）。手机版也读 bot 列表（`bots::keep_reading`，原来只有桌面名册读）；电脑上次读到的列表里有总管时，app 打开就在总管页签（`bots::kept_lead`，原来看偏好）。
- 手机的总管页签名字是总管 bot 的名字（没有时「总管」）。页面：它 `ready` 且终端在 core 里活着 → 原来那样的对话（能读成对话时，会话 id 用台账记的）或终端，上面是它派出的 agent；`starting` / `paused` / `failed` / 停着各有一句话和那一个按钮（启动 {名字} / 恢复，经 `bots::act`）；`ready` 但 core 里没有它的终端 →「看不到 {名字} 的终端」；没有总管 →「还没有总管」「在这台电脑上某个常驻 bot 的 bot.toml 里写 lead = true，它就是总管，会显示在这里。」，没有选择按钮。
- 桌面名册第一行是总管 bot（头像、状态、机器和成员一样算），它不再出现在「常驻成员」里；⌘1 和点这一行进它的 bot 页（`shell::bot_of` 把 `Pick::Lead` 换成它的名字），所以总管也有对话 / 设置页签、叫停、终端预览和接管。右栏「等你处理」里总管没起来时「重试启动」跑的是它的名字。
- 一次性 bot 不进名册（原来的「进行中」组删了），只在右栏「正在干活」里（`panel::sorted`）。
- 通知点进去：说的是总管的终端就去总管页签（`lead::address_now`，按下时读一次，不建响应式的值）。

- 顺带修了两处桌面版问题：重开电脑时没选主 agent，原来会在窗口上压一页终端工作台（手机的做法），对话因此被当成「被盖住」从不读，桌面版不再压（名册里本来就有终端工作台）；bot 能不能读成对话原来只在 view 的 agents 里找，bot 的终端不在任何空间的格子里、永远找不到，改看 core 对这个终端的记录（`chat::readable_record`：`report.app` 或 `program.key` 是 pi）。
**C1：Claude Code、codex 读成对话**（已实现，`crates/herdc-engine/src/tools/transcript.rs`、`app/src/chat.rs`）：

- 谁的会话：`transcript::Harness`（Pi / Claude / Codex），由终端记录的 `report.app`（`claude-code`）或 `program.key`（`pi`、`claude`、`codex`）定（`chat::harness_of`）；能定出来就能读成对话（`readable`、`readable_record`）。终端里换了 harness 就从头读新的会话。
- 找文件（`transcript::find(there, harness, label, cwd)`，在 agent 那台机器上跑一段 sh）：标签 `alma.session` 是 `<harness>:id:<id>` 时按 id 找，标了但还没写出文件就当没有（不拿最新的顶替）；别的 harness 的标签当没标。终端没标成这个 harness 的会话、而它是 bot 时，用台账记的会话 id（`yonder bot status` 的 `session`，经 `bot_view::Main::Talk` 的 `session` 传给 `chat::chat`）。都没有时：Pi 照旧；Claude Code 取 `~/.claude/projects/<cwd 里非字母数字都换成 ->/` 下最新的 `.jsonl`；codex 取 `~/.codex/sessions` 下两天内改过、第一行 `"cwd":"<cwd>"` 对得上的最新 `rollout-*.jsonl`。
- Claude Code 的文件：一行一个条目，按 `uuid` / `parentUuid` 串成链，和 Pi 一样从最后一条往回找当前分支；一个回答的每块（文字、工具调用）各是一条；没有 `uuid` 的行（发给 API 的请求、设置、快照）、子 agent 的（`isSidechain`）、它自己加的（`isMeta`、压缩后的摘要 `isCompactSummary`）、包着的命令输出和通知（`<local-command-stdout>`、`<system-reminder>`、`<task-notification>` 等）都不显示。压缩边界 `compact_boundary` 的 `parentUuid` 是空的，接着它的 `logicalParentUuid` 往回找，显示成「已压缩」。`[Request interrupted by user…]` 是「已停止」，`isApiErrorMessage` 是失败。打的命令（`<command-name>`）显示成打的样子。工具名 `Bash`、`Read`、`Write`、`Edit`、`MultiEdit` 当成 Pi 的小写名，`file_path`、`old_string`、`new_string` 当成 Pi 的 `path`、`oldText`、`newText`；一条里给回好几个结果。
- codex 的文件：一行一条记录，没有链，按行序；显示 `response_item` 里的消息、工具调用和结果。codex 加进用户轮的环境说明（`<environment_context>`、`# AGENTS.md`、`<permissions` 等）和 developer 消息不显示，推理不显示。`exec` 工具跑的脚本里是一条 `tools.exec_command({cmd:"…"})` 时显示成这条命令（`bash`），结果取 JSON 里的 `output`，`exit_code` 非 0 算失败；`shell` / `exec_command` 的参数数组 `["bash","-lc","…"]` 显示成那行命令；`apply_patch` 显示成 `patch` + 文件名。`event_msg` 只认 `turn_aborted`（已停止）和 `error`（失败），`compacted` 是已压缩。
- 发消息、附图、叫停和 Pi 一样（core 的 `terminal.send`、`terminal.put`、`terminal.interrupt`）；`<hc from>` 和投递信封照样是卡片。只有 Pi 有的：改一条发过的消息（回到它之前，`rewind`，别的 harness 点「编辑」提示「只有 Pi 的消息能在这里改；请重新发一条。」）、`/` 命令补全（输入框占位字也去掉「/ 用命令」）、状态栏（只读 Pi 的屏幕）。找不到文件时写「没找到它的会话文件。」和「看终端」按钮。

**U4：右栏**（已实现，`app/src/panel.rs`，接在 `shell.rs` 上，只在桌面版）：

- 位置：窗口 ≥ 1100pt（`panel::beside`，和终端并排同一个断点 `bot_view::ROOM`）时中间右边是 312pt 的右栏（wing 底、左边一条线）；终端预览打开时预览占它的位置，接管时右栏不显示。窄于 1100 时页头右边多一个铃铛按钮（有等你处理的事时琥珀色加件数），点开右栏浮在中间右侧，再点或换选中时关上。
- 「等你处理 · N」（0 件时整组不显示）：名册里头像是失败或在等人的（`panel::sorted`，纯函数，顺序同名册：总管、常驻、一次性）。没起来的：琥珀卡片「{名字} 没起来」+ 原因 +「重试启动」（`yonder bot start`，同 B4 的 `bots::act`）+「打开」；在等人的（终端 `status` 是 blocked）：「{名字} 在等你」「它在终端里问了个问题。」+「接管终端」（切到它并直接是终端接管那一级）。已暂停不算（是 owner 的选择）。机器断连、daemon 没运行没做。
- 「正在干活 · N」（0 个时不显示）：头像是工作中的，一个 accent 点 + 名字 + 状态，点了切到它。中文没用「进行中」（U4 时名册的一次性组叫这个；L1 起一次性 bot 不进名册，「正在干活」里除了工作中的成员，还列出所有启动中、运行中的一次性 bot）。
- 「提醒 · N」：`yonder remind ls --json`（`yonder_model::Reminder`，经 `bots::run`，和 bot 列表一样走 core 的 `machine.exec` 和登录 shell），窗口看得见且连着时每 10 秒读一次。每行：铃铛 + 内容第一行；「每天 09:00 / 每周一 09:00 / 每 5m · 下次 {时间}」，推迟中写「推迟到 {时间}」（`panel::every_of`、`next_of`、`ms_of`，纯函数；时间按本机时区，同对话里的时间）；带检查的下面一行等宽命令（一行截断）和一个点：没失败绿、失败 1–2 次琥珀、连续 3 次及以上红并贴「检查失败」。行尾两个轻按钮「推迟 1 小时」（`yonder remind snooze <id> --by 1h`）和「取消」；点「取消」在行里换成「取消这条提醒？ 确认取消 | 保留」，不弹窗，「确认取消」才跑 `yonder remind cancel <id>`。一次一个动作，进行中写「正在推迟… / 正在取消…」，失败在行里红字写 yonder 的第一行，完了重读。设计稿说推迟、取消悬停才出现，这里常显（悬停在 headless 里测不到，按钮也不多）。
- 交接面板（页头「交接」原地展开）没做。

**bot 页**（已实现，B4，`app/src/bots.rs`；样子见 `docs/DESIGN.md` 的「Bots 页」）：

- 入口：设置 → 电脑卡片 →「Bots」。
- 数据：app 不读台账，经已连上那台电脑的 core 跑 `machine.exec`（`on = None`，只在 core 自己的机器上）：`yonder bot ls --json` 和 `yonder bot status --json`，按名字合成一张列表（`yonder_model::bots::bot_rows`；status 里没有的算 `stopped`）。动作是 `yonder bot start|stop|pause|resume <名字>`。`yonder` 经登录 shell 找：`/bin/sh -c 'exec "${SHELL:-/bin/sh}" -lic '\''exec "$@"'\'' yonder-app "$@"' yonder-app yonder <参数…>`，每个参数独立传。JSON 的类型在 `yonder-model`（`bots.rs`，serde），照 CLI 现有输出写，CLI 不改；JSON 前面有登录 shell 打的字时从第一行 `[` 起读。
- 列表每行：名字、description、状态、机器、harness。状态 `stopped` 没在运行、`starting` 启动中、`ready` 就绪、`failed` 失败、`gone` 已结束、`paused` 已暂停（中性色）、hc 不通时 `unknown` 不确定。坏定义的照样列出，标「定义有误」和第一条 error，没有动作。
- 详情：上面这些 + 终端地址、会话 id、上次原因（`reason`，没有时用 `hc_error`）。按钮：没在运行 / 失败 / 已结束 →「启动」；就绪 →「叫停这一轮」「暂停」；已暂停 →「恢复」；有地址且 core 的终端列表里它没结束 →「看终端」。启动中没有按钮。
- 没有 reset 和 rm（不能撤销，留给命令行）。启动、叫停、暂停、恢复都不确认。动作进行中按钮显示进行中、一次只跑一个；结束后重读列表。失败时原地显示 yonder 在 stderr 的第一行（跳过登录 shell 自己的行），不弹窗。
- 找不到 `yonder`（登录 shell 退出 127）：写「这台电脑上没有 yonder」和怎么装（`cargo install --path crates/yonder-cli`），不显示内部错误。
- 刷新：进页面、动作之后、下拉、页面开着时每 10 秒，离开页面就停。上次的列表按电脑存在 app 的 storage 里，电脑没连上时显示它并标「不是最新的」。

计划：

- 暂停：台账页（手机单列、桌面分栏）、桌面管理页（IM 接入、凭据只写、后台状态）。

## 7. 记忆

- 每个 bot 的记忆是它工作目录里的 `MEMORY.md`，由 bot 自己写；Yonder 不替它写。`bot sync` 把它拉回 `~/.yonder/bots/<名字>/`，留 git 历史（已实现，B2；git 提交由用户自己做，Yonder 不跑 git）。
- 一次性 bot（`kind = "oneoff"`）不写记忆；它在回报里提「经验候选」，由总管决定写到哪。
- 正在做的事进台账，不进记忆。
- `bot reset` 的近况包带上 `MEMORY.md` 的开头（已实现，B3b，见 2.7）；主 agent 冷启动的近况包仍是计划。`yonder handoff` 交来的内容由 bot 自己整理进 `MEMORY.md`（已实现，B5，见 2.8；Yonder 只投递，不替它写）。
- 不做：每天自动整理（2026-11-28 再次确认）、记忆搜索（没有 `yonder memory search`）。`MEMORY.md` 太大时的提醒（只提醒、由 bot 自己删）排在 K1。
- Nowledge 只作为可选身份：`bot.toml` 有 `memory_id` 时，起 bot 时带上 `NMEM_AGENT_ID=<memory_id>`，别的不接。Yonder 不依赖 Nowledge，没有它一切照常。
- `bot sync` 不生成 hc 模板（B2 照此实现）：`bot start` 由 yonder 直接 `hc run` 起 bot（B3a 已实现），模板不再需要；hc 模板目录里原有的软链由用户自己删，Yonder 不碰。

## 8. 里程碑

| 包 | 内容 | 状态 |
|---|---|---|
| M1a | `yonder task`、`yonder remind`（含带检查的提醒）、`ledger.db` | 已完成 |
| M1b | `yonderd`：到点投递、检查、投递状态机、`ctl status`、`ctl service-plist` | 已完成 |
| D1 | 桌面版：`Yonder.app`、钥匙串存密钥、本地时区、桌面默认值和菜单、右键菜单 | 已完成 |
| S0 | 本文和仓库根 `AGENTS.md` | 已完成 |
| B1 | bot 定义格式、`bot new/ls/show/check`、`~/.yonder` 目录 | 已完成 |
| B2 | `bot sync`、`yonder manual` | 已完成 |
| B3a | `bot start/status/stop/session/env set`、`bot check --live`、`bot exec`、`bot_runs` 状态机 | 已完成 |
| B3b | `bot pause/resume/reset/rm/diagnostics`、`yonder log`、`bots.log`、暂停标记（迁移第 5 步） | 已完成（监视和自动拉起没做，未排期） |
| B5 | `yonder handoff`、`handoff ls`、`handoff prompt`、yonderd 投交接（迁移第 6 步） | 已完成 |
| B4 | App 里的 bot 页（列表、状态、启动、叫停、暂停、恢复）；交接卡在 `sending` 超过 10 分钟记 `lost`（迁移第 7 步） | 已完成 |
| Y1 | `yonderd` 并进 `yonder`，成为 `yonder daemon`；plist 跑 `[yonder, daemon]`；`ctl status` 写 `daemon:`；锁和日志文件名不变 | 已完成 |
| B6 | `bot.toml` 的 `labels`：起终端时一并打上（本机和远端），`bot show` 显示，`bot new` 给注释示例 | 已完成（B6 done） |
| B7 | 常驻 codex / pi / claude bot 自动认会话 id（start / resume / reset 之后、status、pause / stop 之前），认不准不记，`bots.log` 记 `captured` / `ambiguous` | 已完成（B7 已完成） |
| D2a | 桌面版本机直连：「这台 Mac」起 `hc connect` 不走 SSH，第一次打开直接进它的工作区，SSH 页挪到「设置 → 添加电脑」；macOS 上「跟随系统」按首选语言判中文；桌面文案不说手机 | 已完成 |
| U1 | 桌面三栏骨架和名册：左栏总管、常驻成员、进行中的一次性 bot，几何眼睛头像表达状态；中间主区和页头；窄于 760pt 名册成抽屉；⌘1..⌘9；桌面色板和字阶 | 已完成 |
| U2 | bot 的主区：对话优先，没在运行 / 启动中 / 已暂停 / 失败各有空态和那一个按钮；页头「对话 / 设置」页签、「叫停」；终端三级可见（页头按钮、右侧预览、接管再交还） | 已完成 |
| U3 | 时间线：对话改成文档流（不用气泡、居中 680），提醒、交接、跨 bot 回报渲染成卡片 | 已完成 |
| U4 | 右栏：需要你处理、进行中、提醒与盯梢；原地确认 | 已完成（交接面板、机器断连没做） |

按 1.1 的形态排的下一批（2026-11-28 定，顺序即优先级）：

| 包 | 内容 | 状态 |
|---|---|---|
| C1 | Claude Code、codex 的会话也读成对话（现在只有 pi）：先采真实会话样本、脱敏做 fixture；只做读消息流、折叠工具步骤、信封和 `<hc from>` 卡片、发消息、附图、叫停，不做 pi 那套回到某条消息之前（`/tree`）和 `/` 命令；读不出时提示并一键看终端 | 已完成（见 6 节 C1） |
| L1 | 总管成为 `bot.toml` 定义的常驻 bot（取代 `yonder.role=lead` 标签认领终端，补上总管的叫停、同步、重置）；一次性 bot 改叫工种、移出名册；远端 bot 的 `bot sync` 不再拼本机才有的 `yonder manual`，换成精简的协作说明；实测远端 bot 能不能 `hc send` 回本机的总管（hc 0.1.22 有「只能发给启动它的终端」的限制）；实测 Claude Code 读不读 `AGENTS.md`、压缩后还在不在 | 已完成（见 6 节 L1；Claude Code 压缩后还读不读 `AGENTS.md` 没测，见 9.2） |
| R1 | 提醒和检查归属 bot（`reminders.bot`，人不写 `--bot` 时归总管）；本机 bot 起来时注入 `YONDER_BOT`，`yonder remind set` 记到自己名下；投递前等它空闲（同交接的 `handoff::free`），卡在权限框时不再丢；远端 bot 的检查在它所在的机器上跑；目标 bot 没在运行时不自动拉起，提醒留着并在「等你处理」里说；owner 在界面上取消、关闭只记备注，下次投给它时带上 | 计划 |
| W1 | bot 之间的护栏：daemon 读各 bot 会话里的 `<hc from>` 行，没有人插话时来回满 N 轮就叫停并在「等你处理」里说（事后打断，不拦发送）；派出去的工种异常结束时给派它的 bot 投 `bot_down` 信封；bot 卡在权限或提问（blocked）时，问题和选项直接出现在时间线和右栏，点了就答，不用进终端 | 计划 |
| K1 | `MEMORY.md` 超过 64 KiB 时投一条信封提醒它瘦身（只提醒，不整理，不唤醒空闲的 bot）；`MEMORY.md` 是索引、细节进 `notes/`，`bot sync` 一起拉回；未暂停的常驻 bot 崩了自动拉起（退避，连续失败停在 failed）；会话太长或续不上时换新会话（带 `MEMORY.md` 开头），app 的设置里原地确认 | 计划 |

之后暂停：台账页、桌面管理页、IM、多 bot 群聊、记忆每天自动整理。

## 9. 已实测与待验证

### 9.1 已实测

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
- L1 实测（2026-11-28）：远端机器（hc 0.1.18）上 `hc send <本机>/<地址>` 发给一个不是它起的本机终端被拒：`denied: <机器> may only reach the terminals here that started its own`；由本机终端 `hc run --bg --on <机器>` 起的远端终端，`hc send <本机名>/$HC_TERMINAL_ID` 发回启动它的终端成功（exit 0，本机终端收到）。所以远端 bot 只能回报给起它的那个终端：由 `yonder bot start` 起的远端 bot 回不到总管（起它的是 yonder 调的 hc，不是总管的终端），由总管自己 `hc run --on` 起的能回。协作说明照此写。Claude Code 2.1.323 在只有 `AGENTS.md`（没有 `CLAUDE.md`）的 git 目录里 `claude -p` 一轮、不用工具就答出 `AGENTS.md` 里写的暗号，加一个 `@AGENTS.md` 的 `CLAUDE.md` 也一样。
- C1 真窗口（2026-11-28，`nsh test --target macos`，app 连本机真实 hc，只看不按动作按钮）：一个 codex bot（终端没标签，会话是 bot 改名前在旧目录里开的，cwd 对不上）读成对话，靠的是台账的会话 id：hc 发来的都是卡片、每轮工具步骤折叠成「工作了 N 秒 · N 步」、点开是 codex 的说明和「2 步 · bash」，输入框占位字是「给 {名字} 发消息」，没有「/ 用命令」；选一个跑 Claude Code 的终端（标签是旧的 `pi:id:`）当主 agent，按文件夹找到它的会话，回复、你说的话、折叠的步骤都对。截图逐张看过（没进仓库）。注意 macOS 开发宿主和装好的 Yonder.app 共用 `~/Library/Application Support/dev.yonder.app/storage.json`，截图时改的偏好会带进日常用的 app。
- C1：`transcript::tests::a_claude_code_session_is_its_chain_without_its_requests_subagents_and_notes`、`a_codex_session_is_its_lines_in_order_without_what_codex_adds`、`a_harness_is_known_by_its_program_and_its_label_names_its_session`（夹具的形状照本机 Claude Code 2.1.323、codex-cli 0.172.0 的真实会话文件抽出来的，字是编的）；`crates/herdc-engine/tests/tools.rs` 的 `claude_code_and_codex_sessions_are_found_by_their_label_or_folder`（隔离 core 的家目录下按标签、按文件夹、按 cwd 找到，别的 harness 的标签当没标）；headless（macOS、英文、假 yonder）：测试 core 里起一个假 Claude Code（发 `app=claude-code`，按 Claude Code 的格式写会话文件，中间夹 `api-request` 行和 thinking 块，标 `claude:id:fake-c1`），ops 指过去后中间读成对话，发一句后出现回复，没有「不能显示成对话」、没有 `api-request` 和 thinking 的字：`app/tests/app.rs` 的 `desktop_claude_code_bot_is_talked_to_as_a_conversation`。另用一次性的测试（没提交）把本机最近的真实会话整份读过：一份 1.9 万行的 Claude Code 会话读出 1103 行（人说的 77、hc 发来的 9、回复 521、工具 1568 次，其中 6 次没配上结果，原因没查），三份 codex 会话都读出人说的、hc 发来的、回复和命令；两边 hc 发来的话都是用户轮里的 `<hc from>` 原文，照样认成卡片。Claude Code 的文件夹名（`/` 和 `.` 都换成 `-`）、codex 第一行的 `"cwd":"…"` 写法也是看真实文件定的。
- bot 的主区和终端三级（U2）：`bot_view::tests`（`a_bot_shows_its_conversation_only_while_its_terminal_runs`、`narrow_window_takes_the_terminal_over_the_middle_not_beside_it`、`a_terminal_shown_already_is_taken_over_not_previewed_twice`）。headless（macOS、中文、假 yonder）：trainer 暂停卡片、按「恢复」跑了 `bot resume trainer`；idle 闭眼头像（名册、页头、主区共 3 个）、按「启动 idle」跑了 `bot start idle`；flaky 琥珀提示「上次没起来：not ready in 90s」、没有终端按钮；把 ops 的地址换成测试 core 里真起的一个 `sh` 终端后，ops 主区是它的终端、终端按钮直接接管、琥珀条的话对、「交还」后收起；900 宽同样直接接管；换选 trainer 后接管收起：`app/tests/app.rs` 的 `desktop_bot_page_and_its_terminal_preview_and_takeover`。真窗口（`nsh test --target macos`，隔离 hc session，假 yonder 给出一个真实 sh 终端的地址）：截了 ops 的终端页、并排预览（改成「对话时才并排」之前）、接管、暂停卡片、失败页、深色的启动中页，逐张看过；失败页的琥珀框原来钉在顶部、和居中的头像分家，已改到头像上方。

### 9.2 待验证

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
- 打包后的路径残留：NSH 的 `asset!()` 把每个资源的源文件绝对路径写进二进制，`--remap-path-prefix` 管不到。`app/macos.sh` 现在把二进制里的家目录等长改写后重新签名，这个做法是临时的，待换成正经修法；Android 的 `libnsh.so` 里也有同样的残留，`app/apk.sh` 还没处理。
- D2a 的真实桌面版：真实 `/Applications/Yonder.app` 从 Finder 打开、`ps` 看到子进程 `hc connect`、没有 22 端口连接、杀子进程后重连、退出后没有残留的 `hc connect`、界面是中文：由 owner 按 D2a 验收 B 手测；builder 没装 app、没截图（headless 不能截图）。真实 app 里 `hc connect` 是 app 退出时读到 EOF 退出，还是被 launchd 收掉，没看过。登录 shell 的 rc 在没有终端时会怎样（等输入、启动 tmux）：只有 10 秒超时兜底，超时就试固定位置。语言判定的首选语言只读一次，改系统语言后要重开 app。
- bot 页的画面：原因已查到（锁屏时窗口是 Background，见 9.1 的 U1），解锁后的真实画面由 owner 手测。
- U2 的并排预览：U4 截图时对一个被认成 pi 的 bot 在真窗口里看过并排预览（中间是「没找到它的 Pi 会话文件」，因为假的没有会话文件）；对真实 pi 会话旁边的预览没看过。
- U4 的右栏：对真实 `yonder remind ls --json` 只照 `Reminder` 的 serde 类型读，没对真实台账跑过；浮层的 `shadow_lg` 在截图里看不出来（只有左边那条线）。
- U3 的时间线：真窗口里没截图（锁屏）；交接卡片、重置卡片、名册里 bot 发来的「打开」按钮只有单测和代码，没在 headless 里出现过；真实 `yonder` 投递的提醒在 pi 会话里存成什么样（是否原样一条用户消息）没对真实 daemon 核对过。叫停只在头像是工作中时出现，没在真实 bot 上按过。lead 的叫停没做。
- U1 的真实桌面版：没装进 `/Applications`，名册对真实 `yonder bot status`、真实主 agent 的样子由 owner 解锁后看。没解锁、窗口在后面（Inactive）时名册照样每 10 秒读：按 NSH 的 lifecycle 说法推的，没实测。隐藏标题栏下红绿灯的位置只在开发宿主里看过（截图里不出现红绿灯本身）；全屏时 `title_bar` 是 0，名册第一行左边距会变成 12pt，没看过。⌘1..⌘9 菜单项没在真实菜单栏里按过（单测只验映射）。
- bot 页对真实 `yonder` 和真实电脑：只用假 yonder 测过；动作的超时（启动、恢复 240 秒，叫停、暂停 120 秒）是按 `bot start` 默认等 90 秒就绪定的，没在真实 bot 上量过。
- C1：Claude Code 终端的 `alma.session` 标签是不是 `claude:id:<id>`：没见过（本机一个跑 Claude Code 的终端还留着之前 pi 的 `pi:id:` 标签），标签不对时退回按文件夹取最新的，同一目录开着两个 Claude Code 会认错。codex 没标签、又不是 bot 时按 cwd 只看两天内改过的文件，更早开的、或者在别的目录开的（改名前的 bot）会话找不到。codex 会把不活跃的旧会话压成 `.jsonl.zst`（本机 400 多份），这种读不了，显示「没找到它的会话文件」。两边格式是按 Claude Code 2.1.323、codex-cli 0.172.0 读的，换版本改了格式就会漏行。
- L1：Claude Code 压缩（`/compact` 或自动）之后还记不记得 `AGENTS.md` 没测。真窗口里没看过总管页（手机和桌面都只在 headless 里）；本机装的 `yonder` 还是 L1 之前的版本、真实 `bots/` 里也还没有 `lead = true`，装上新版之前 app 显示「还没有总管」，daemon 照旧按旧版的 `yonder.role=lead` 标签投递；装上新版、还没写 `lead = true` 时提醒会留在 `pending`。由 `yonder bot start` 起的远端 bot 回报不了总管（见 9.1 的实测），要么由总管自己起远端 bot，要么等 hc 放宽，没定。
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
