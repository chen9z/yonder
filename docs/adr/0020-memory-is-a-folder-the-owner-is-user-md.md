# bot 的记忆是 memory/ 文件夹，owner 是 USER.md，SOUL.md 归 owner

每个 bot 的目录 `~/.yonder/bots/<名字>/` 里，`bot.toml` 和 `SOUL.md`（角色、规矩、不做什么）归 owner，`SOUL.md` 只在 owner 说了才改；`memory/` 整个归 bot，自己随时改，不用审批。记忆照 [Agent Memory Repo](https://github.com/AgentMemoryRepo/agentmemoryrepo) 的格式：`memory/MEMORY.md` 是入口，顶上只放每次都要的，下面 `## Index` 用 `[[路径]]` 链到主题文件；MEMORY.md 和主题文件里的每条都是一行，结尾 `[source: 会话文件; added: YYYY-MM-DD]`（改写过的条目写 `changed:` 也算，owner 定，2026-12-14：bot 改写时自然写 `changed:`，只认 `added:` 让几十条带日期的条目也报警），没有段落、表格和代码块，脚本单独放文件（owner 定，2026-12-03），放在 bot 目录的 `scripts/`，和 `memory/` 并列，用 `[[../scripts/…]]` 链（owner 定，2026-12-04）。所有 bot 共用 `~/.yonder/USER.md`：owner 是谁、要什么，一条一行写成现在要的样子，不带 source 也不带日期（owner 定，2026-12-03），哪个 bot 都能改。每个 bot 都一样。worker（`~/.yonder/workers/<名字>/`，ADR 0034）目录一样，但 `SOUL.md`、`USER.md`、`memory/` 它都只读：几个同时起，谁写都会互相覆盖；它把学到的写在回报末尾，由起它的 bot 判断后记进这个 worker 的 `memory/`（ADR 0034），启动时也不替它补建缺的文件。做到一半的事和流水账不记：bot 的会话由 owner 另接的记忆服务自动沉淀，Yonder 不提它。格式和怎么记写在 manual 的「Your memory」一节（`crates/yonder-cli/src/manual.md`，`yonder manual` 也能看），不另放一份；写不写全靠提示词，Yonder 不提醒、不替它写、不整理。

`yonder bot exec` 把 `SOUL.md`、`USER.md`、`memory/MEMORY.md` 放进系统提示词，每家写法不同：pi 给多次 `--append-system-prompt`，直接指向三个文件（开新会话就重新读）；Claude Code 用 `--append-system-prompt-file`；codex 用 `-c developer_instructions=`（启动时的一份）；agy 没有这类参数，`run/<名字>/` 下四个文件夹各放一个 `AGENTS.md`（说明和 manual 写成文件，另外三个是链到 `SOUL.md`、`USER.md`、`MEMORY.md` 的链接），用 `--add-dir` 给它，它每一轮都重新读（agy 1.5.22 实测）；不知道写法的 harness 不传、警告。各家顺序一样：说明、manual（含怎么记）、`SOUL.md`、`USER.md`、`MEMORY.md`。提示词里那句「改了下次启动才读到」对 pi 和 agy 也保留（owner 定，2026-11-30）；2026-12-07 改成「最迟下次启动读到」：agy 其实每轮都重读，原话会让它以为刚写的不算。`MEMORY.md`、`USER.md` 超过 8 KiB（owner 定，2026-12-05） 时只在启动时叫它自己瘦身（K1）。`yonder bot check` 对不合这个格式的笔记（段落、表格、代码块、没有 `added`/`changed` 日期的条目、链到不存在的文件）给警告，不改它。Yonder 的家是自成一体的 git 仓库时，daemon 每天 23:50 提交一次 `USER.md` 和每个 bot 的 `bot.toml`、`SOUL.md`、`memory/`、`scripts/`（每个 worker 的 `worker.toml` 和同样三样），外加 `bots/`、`workers/` 下 git 认得、已经不在的文件（挪走或删掉的）；超过 1 MiB 的文件和被 `.gitignore` 排除的不提交，前者记一行日志、`bot check` 也警告；别处暂存的不带，不通知；不是就不做，也不替它建仓库。分支有上游时，提交完顺手 `git push` 到那里：盘坏了记忆还在（owner 定，2026-12-05，上游是另一台机器上的裸仓库）；ssh 不问、不久等，推不上去记一行，下次提交后再推；推在 daemon 另起的线程里跑，一次只一个，至多 60 秒，daemon 停时连它起的进程一起杀掉，不挡投递，也不拖过 SIGTERM 后 2 秒的承诺（2026-12-19：远端挂着时曾卡住主循环约 45 秒）。bot 的工作目录一般就是它自己的目录，干活的产物（报告、草稿、下载）放在 `memory/`、`scripts/` 外面，不进历史（owner 定，2026-12-04）。

Yonder 可以在 bot 目录里写自己的文件（比如给没有系统提示词参数的 harness 放它会读的规则文件），自己写的要带标记，不覆盖不是自己写的（2026-12-01 定）；不往 bot 目录以外的工作目录写。

## Considered Options

- `MEMORY.md` 和主题文件直接放在 bot 目录（0019，2026-12-02 换掉）：和 owner 的 `bot.toml`、`SOUL.md` 混在一层，边界只靠提示词，整理记忆时容易碰到。
- 每个 bot 在自己的记忆里各记 owner 的偏好：同一句纠正要说五遍。`USER.md` 只许 owner 改更稳，但学到一次就全体生效更要紧；学错了靠每日提交的历史找回。
- 进行中的事放进 `MEMORY.md` 或单独一个进提示词的文件：衔接最可靠，但每次都要整理；owner 已有自动沉淀会话的记忆服务。
- 定时提醒 bot 收尾、或 harness 钩子在会话结束时提醒：先看只靠提示词的效果。
- 每次改完就 commit（Agent Memory Repo 原版）、改了发微信摘要：bot 不碰 git，owner 要看就看历史。
- 每天 `git add -A` 整个 `bots/`：bot 在自己目录里写的报告、抓包会进历史，进了就清不掉。
- 工作目录另放 `~/.yonder/work/<名字>`，`.git` 改名 `.history` 让 harness 认不出仓库（Rakazo 那样记忆和工作区分开）：多一个目录，看历史要多打参数；白名单已经挡住工作产物，Raft、Orca 也是记忆和工作放在同一个目录（owner 定，2026-12-04）。
- 一次性 bot 不记东西（0018）：同一个 role 一次次重新踩同样的坑；代价是同一 role 同时起几个时会同时改一个 `MEMORY.md`。
- 两个文件都由 bot 随时改（0003）：bot 分不清「原则」和「学到的」，规矩也可能在整理时被改掉。Hermes Agent、Claude Code、Letta 都按谁来写分开。
- 合成一个文件：规矩和要常整理的记忆放在一起，规矩容易在整理时被改掉。
- `MEMORY.md` 上限 64 KiB：每次启动都进系统提示词，太大；Claude Code 的索引只加载 25 KB。25 KiB 也嫌宽：入口只放每次都要的，细节在主题文件，8 KiB 够用（Rakazo 是 4 KB）。
- `bot sync`：往 bot 的工作目录推 `AGENTS.md`、把 `MEMORY.md` 拉回 `~/.yonder`（B2）。S1 删了：身份和记忆直接就在 `~/.yonder`，不用在两处之间来回搬。
