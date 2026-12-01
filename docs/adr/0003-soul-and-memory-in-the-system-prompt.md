# bot 的身份和记忆是自己目录里的两个文件，经系统提示词给它

每个 bot 在 `~/.yonder/bots/<名字>/` 有 `SOUL.md`（它是谁）和 `MEMORY.md`（它记住的），由它自己随时直接改，不用审批，Yonder 不替它写、不整理。`yonder bot exec` 起 harness 时把两个文件放进系统提示词，每家写法不同：pi 给多次 `--append-system-prompt`，直接指向两个文件（开新会话就重新读）；Claude Code 用 `--append-system-prompt-file`；codex 用 `-c developer_instructions=`（启动时的一份）；不知道写法的 harness 不传、警告。提示词里那句「改了下次启动才读到」对 pi 也保留（owner 定，2026-11-30）。`MEMORY.md` 超过 64 KiB 时只在启动时叫它自己瘦身（K1），不往终端里敲提醒：大小只在启动时要紧。

Yonder 可以在 bot 目录里写自己的文件（比如给没有系统提示词参数的 harness 放它会读的规则文件），自己写的要带标记，不覆盖不是自己写的（2026-12-01 定）；不往 bot 目录以外的工作目录写。

## Considered Options

- `bot sync`：往 bot 的工作目录推 `AGENTS.md`、把 `MEMORY.md` 拉回 `~/.yonder`（B2）。S1 删了：身份和记忆直接就在 `~/.yonder`，不用在两处之间来回搬。
