# bot 都在本机跑，别的机器经 hc 操作

所有 bot 都在跑 Yonder 的这台电脑上启动；要动别的机器，bot 自己用 `hc exec --on`、`hc file`、`hc run --on`（管 homelab 的 ops 一直这样）。这样 SOUL、USER.md、记忆和会话文件都在本机，`bot exec`、每日提交、提醒、自动回复不用管远端；不做远端 bot（原来的 R2）。代价是 bot 改远端文件不如本地顺手，`hc exec` 最多 60 秒，长任务要在远端开终端。原来跑在 GPU 机器上的主力 bot 2026-12-03 迁回本机。`bot.toml` 的 `machine` 字段 2026-12-06 去掉：旧文件里的 `machine = "local"` 照样读得通，写别的机器是错误，bot 不启动。同一个 bot 也只在一个终端里跑：`yonder bot exec` 看到它已经在别的终端跑着就不起第二个，因为提醒和消息只投一个终端，起两个只会让其中一个收不到。
