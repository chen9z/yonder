# bot 都在本机跑，别的机器经 hc 操作

所有 bot 都在跑 Yonder 的这台电脑上启动；要动别的机器，bot 自己用 `hc exec --on`、`hc file`、`hc run --on`（管 homelab 的 ops 一直这样）。这样 SOUL、USER.md、记忆和会话文件都在本机，`bot exec`、每日提交、提醒、自动回复不用管远端；不做远端 bot（原来的 R2）。代价是 bot 改远端文件不如本地顺手，`hc exec` 最多 60 秒，长任务要在远端开终端。原来跑在 GPU 机器上的主力 bot 2026-12-03 迁回本机。`bot.toml` 的 `machine` 字段 2026-12-06 去掉：旧文件里的 `machine = "local"` 照样读得通，写别的机器是错误，bot 不启动。owner 会找的 bot（`keep = true`，或绑了微信、飞书）只在一个终端里跑：`yonder bot exec` 看到它已经在别的终端跑着就不起第二个，因为消息和回答只走一个终端，起两个会让对话分叉。别的 bot 是干活用的，要几个起几个（主 agent 每天同时起两个 scout 采资讯）；发给它们的提醒投到找到的第一个。只限一个、不分情况的版本 2026-12-06 上线当天就撤了，它会让第二个 scout 起不来。
