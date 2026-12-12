# bot 由 hc 模板起，按终端标签找，台账不记运行状态

`yonder bot templates` 给每个 bot 写一个 hc 模板，`command` 是 `exec yonder bot exec <名字>`，worker 的是 `exec yonder worker exec <名字>`（ADR 0034）；用 `hc run <名字>`、Herdr 或手机起。`bot exec` 给终端打 `yonder.bot=<名字>` 标签，`worker exec` 打 `yonder.worker=<名字>`，各自去掉对方的，一个终端不会两个都有；提醒只按 `yonder.bot` 找，worker 收不到。bot 在不在跑只看 hc：带这个标签、活着、前台不是 shell 的终端（harness 退出回到 shell 的不算，否则信封会被当成命令敲进 shell）。

## Considered Options

- Yonder 自己起停 bot、在台账里记运行状态机（B3：`bot start/stop/pause/resume/reset`、`bot_runs`）：S1 删了：起停交给 hc 和 Herdr（0002），运行状态也就以 hc 为准，不在台账里另存一份。
