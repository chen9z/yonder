# SOUL.md 归 owner，MEMORY.md 归 bot（一次性的也有），两个文件经系统提示词给它

每个 bot 在 `~/.yonder/bots/<名字>/` 有 `SOUL.md`（角色、规矩、不做什么）和 `MEMORY.md`（它学到的，是索引，细节放在旁边的文件里）。分界按谁说了算：`SOUL.md` 只在 owner 说了才改，bot 觉得该改就去问；`MEMORY.md` 由 bot 自己随时直接改，不用审批。一次性 bot 也一样有 `MEMORY.md`、一样记（2026-12-02 owner 定）：同一个 role 每次起都是新会话，但学到的可以留给下一次；`kind` 只决定 `cwd` 用不用。Yonder 不替它写、不整理，只在每个 bot 的系统提示词里放一段怎么记（`crates/yonder-core/src/memory.md`）。`yonder bot exec` 起 harness 时把两个文件放进系统提示词，每家写法不同：pi 给多次 `--append-system-prompt`，直接指向两个文件（开新会话就重新读）；Claude Code 用 `--append-system-prompt-file`；codex 用 `-c developer_instructions=`（启动时的一份）；不知道写法的 harness 不传、警告。四家顺序一样：说明、manual、`SOUL.md`、`MEMORY.md`。提示词里那句「改了下次启动才读到」对 pi 也保留（owner 定，2026-11-30）。`MEMORY.md` 超过 25 KiB 时只在启动时叫它自己瘦身（K1），不往终端里敲提醒：大小只在启动时要紧。

Yonder 可以在 bot 目录里写自己的文件（比如给没有系统提示词参数的 harness 放它会读的规则文件），自己写的要带标记，不覆盖不是自己写的（2026-12-01 定）；不往 bot 目录以外的工作目录写。

## Considered Options

- 一次性 bot 不记东西、值得记的写进回报（0018，2026-12-02 换掉）：同一个 role 一次次重新踩同样的坑。代价是同一 role 同时起几个时会同时改一个 `MEMORY.md`，后写的可能盖掉先写的。
- 两个文件都由 bot 随时改（0003，2026-12-02 换掉）：bot 分不清「原则」和「学到的」，把经验和决定写进了 `SOUL.md`，规矩也可能在整理时被改掉。Hermes Agent、Claude Code、Letta 都按谁来写分开。
- `SOUL.md` 由 bot 改、改了告诉 owner（OpenClaw 的做法）：规矩什么时候变了 owner 知道，但还是会变。
- 合成一个文件：规矩和要常整理的记忆放在一起，规矩容易在整理时被改掉。
- `MEMORY.md` 上限 64 KiB：每次启动都进系统提示词，太大；Claude Code 的索引只加载 25 KB。
- `bot sync`：往 bot 的工作目录推 `AGENTS.md`、把 `MEMORY.md` 拉回 `~/.yonder`（B2）。S1 删了：身份和记忆直接就在 `~/.yonder`，不用在两处之间来回搬。
