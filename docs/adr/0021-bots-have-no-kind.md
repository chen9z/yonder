# bot 不再分 persistent 和 oneoff

`bot.toml` 去掉 `kind`：写了 `cwd` 就在那里工作，没写就在终端启动的地方。原来 `kind` 只决定 cwd 必填、切不切目录，记忆、模板、提醒、app 都不看它；常驻还是用一次是怎么用，不是 bot 的属性（标成 oneoff 的写代码的 bot，实际是按项目复用会话）。旧文件里的 `kind` 只给一条警告。只要干净上下文、不攒记忆的一次性工种，用 owner 自己写的 hc 模板就够，不必建成 Yonder 的 bot。2026-12-03 定。
