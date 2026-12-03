# 微信里的 `/` 命令照原样打进 bot 的终端

`/help`、`/status`、`/stop` 由 Yonder 自己做；其余按 harness 的白名单（pi：`/new`、`/compact`、`/model <名字>`、`/thinking <档位>`、`/session`、`/reload`；codex：`/new` 和 `/clear` 都打 `/clear`、`/compact`、`/model`；agy 同 codex，它的 `/model <名字>` 还会存成默认），只在 bot 不干活时打，回答从屏幕上读。不在白名单的不打、也不当消息给 bot；会弹菜单的（不带参数的 `/model`）不打，弹了就按 Esc。daemon 调 hc 时去掉 `HC_*` 环境变量，否则文字被包成 `<hc from>`，命令就成了一句话。harness 自己的命令行为各不相同，白名单比转发全部安全；Claude Code 只有 Yonder 自己的三条（以后再说）。
