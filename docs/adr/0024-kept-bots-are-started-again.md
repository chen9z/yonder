# 标了 keep 的 bot 由 daemon 拉起

`bot.toml` 里 `keep = true` 的 bot，没有活终端时 daemon 用它的 hc 模板起一个（`hc run --bg --no-parent <名字>`）：机器重启、bot 崩溃或被关掉之后不用人去起，微信和提醒照常送到（owner 定，2026-12-05，先只给主 agent，示例里的 nova）。状态机是 `daemon.rs` 的 `Keeping`：起的那个终端还活着就不再起第二个（bot 启动时给终端打上标签，找到了就算起来了）；终端没等到 bot 起来就没了，或者起不了，隔一会儿再试，从 1 分钟翻倍到最多 30 分钟；起来了就从头算；只记在内存里，daemon 重启后也从头算。等它起来的时候，发给它的命令和消息一起排队，不再回「没在运行」。不加 hc 的 `--keep`：hc core 重启后，它可能把终端恢复成一个还带着 bot 标签的 shell，消息会被打进 shell。要让一个 keep 的 bot 停下，先去掉 `keep`，不然会被马上拉起。worker 不能 keep（ADR 0034），`worker.toml` 写了 `keep = true` 是错误。字段有了具体的行为才加，这就是那个行为。

## Considered Options

- 巡检脚本按名字重起（主 agent 的巡检脚本原来管另外两个常驻 bot）：一天一次，也不管主 agent 自己。
- 只靠 hc 的 `--keep`：它只管 core 重启后恢复终端，bot 进程退出了不管，而且可能恢复成 shell。
- 所有常驻 bot 都标上：owner 先只要主 agent，其他的掉了等人看。
