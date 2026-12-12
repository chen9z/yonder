# agy 的 bot 重起后接着原来的对话

owner 天天说话的 bot（`keep = true` 或绑了聊天的）如果 harness 是 agy，而且它的文件夹是它自己的（`bot.toml` 里写了 `cwd`；别的跑 agy 的 bot 和 worker 都写了自己的 `cwd`、不是同一个文件夹，经过链接解析后也不同；最近一次经 Yonder 在这个文件夹里跑 agy 的不是别人），`yonder bot exec` 启动它时，从 agy 自己的 `~/.gemini/antigravity-cli/history.jsonl` 里找这个文件夹里最后说过话的那个对话 id，带 `--conversation <id>` 接着；只有 owner 说 `/new`（agy 的 `/clear`）才换新对话，之后说的话记到新 id 下，下次就接新的。原因：主 agent 被 daemon 重起、或者 Mac 重启后，以前每次都是新对话，刚聊的事全忘了，只能靠记忆文件补。agy 每一轮都重读规则文件夹（`--add-dir`），接着的对话也能读到新的上下文和手册。id 用 history 里记下的准确值，不用 `--continue` 猜最近的一个（实测：`-p` 模式不写 history；`--conversation ""` 接上的是最近的一个对话，不管是不是这个 bot 的）。出路：五分钟内又在同一个对话里启动（`run/<bot>.resume` 记着上次的时间和 id），就当这个对话坏了，开新的；history 读不到或没有记录，也开新的。agy 的 history 只按文件夹记对话、不记是谁的，所以：只看跑 agy 的定义（pi、codex、Claude Code 不写 agy 的 history，没写 cwd 也不碍事）；别的 agy bot 或 worker 没写 cwd（从哪个文件夹起就在哪，可能就在这里）、`cwd` 解析不了、或者有定义读不全（说不准它跑什么），都算可能共用。每个文件夹记着最近一次经 Yonder 在里面起 agy 的是谁（`run/agy-<路径哈希>.owner`，`bot:<名字>` 或 `worker:<名字>`，bot、worker 不管接不接对话都记，写整个文件再改名）。说不准最后那个对话是不是它的，就开新的，并在 `run/<bot>.resume` 记下 `skip <id>`：这个 id 以后也不接（共用的定义删了、过了五分钟都一样），等 history 里出现新的 id 才接新的。其他 bot 也开新的（每个 bot 都只跑一份是 ADR 0034 的事，和接不接对话无关）；worker 可以同时开好几个，从来不接，每次都是新对话。2026-12-07 用 agy 1.5.22 实测：print 模式和交互模式按 id 接回都记得上一轮说的词。owner 定，2026-12-07。

## Considered Options

- pi、codex、Claude Code 一起做：它们各有按 id 恢复的参数，但会话 id 记在哪里、恢复后会不会重读系统提示词都没实测（Claude Code 的帮助说恢复后沿用旧记录），先只做实测过的 agy。
- 让 bot 自己在交接文件里写下进度：在做的事已有任务目录和 manifest 管（手册也说进行中的事不进记忆），缺的是对话本身。
- 每个 agy bot 都接（ADR 0034 刚写时的做法）：共用文件夹的两个 bot，后起的接上先起的那个的对话。
- 只在共用的定义还在时不接：共用文件夹的 worker 跑完被删掉，bot 下次起来就接上了 worker 留下的对话。
- 没写 cwd、读不全的别人的定义都跳过不看：没写 cwd 的 agy worker 从 bot 的文件夹里起，它的对话就成了 bot 的。
- 用 hc 自己的终端恢复：没实测它在进程退出或被 kill 后管不管，而且它不认识 agy 的对话 id，接不回同一个对话。
