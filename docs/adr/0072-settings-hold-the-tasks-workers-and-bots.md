# 设置页放定时任务、worker 和 bot；bot 改了要重启才生效

owner 想在 Mac 上按 ⌘, 就能改定时任务、worker 和 bot（2026-12-28）。当时 Mac 的窗口就是网页，所以设置页做在网页里（现在的 Mac app 是手机那个，见 0073）：左边原来放 agent 的地方换成这三组名字，右边是 0071 的原文编辑；窗口菜单有「设置…」⌘,，浏览器会占用 ⌘,，另放一个齿轮。worker 不是任务，从「任务 › 定时」挪了过来；定时任务两边都能改，看结果时会顺手改。手机的设置页也列 worker 和 bot；Mac 的设置占满窗口（0074）。

- bot 能改的是 `bot.toml` 和 `SOUL.md`，读写和 worker 走同一处（`edit.rs`）。
- worker 每次都是新起的，存了下次就生效；bot 一直开着，所以存完另给一个「重启生效」（`yonder bot restart`，`hc.rs` 的 `HcBots::restart`）：结束旧终端，从模板起新的，放回原来的空间。没在跑的，直接起。
- **正在干活就不重启**：它自己或它起的 agent 在 `working` 或 `blocked`，都拒绝，什么也不动。
- **会不会接着原来的对话，按前先说**：只有 `keep = true` 或绑了聊天、并且改之前之后都跑 agy 的会接着（0031），其余从新对话开始。
- 定义读不通不动它。旧的结束了、新的没起来，就把新终端最后一行说给 owner；`keep = true` 的 daemon 会继续拉，其余的改好了再按一次。daemon 抢先拉起来的那个也算。

## Considered Options

- 存了就自动重启：改一个字就可能丢一次对话。
- 只存不提：owner 会以为已经生效了。
- `MEMORY.md`、`USER.md`、`config.toml` 也放进来：`MEMORY.md` 是 bot 自己随时在写的，`USER.md` 不属于哪一个 bot，`config.toml` 很少动。
