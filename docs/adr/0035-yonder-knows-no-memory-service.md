# Yonder 不认识任何记忆服务

`bot.toml` 和 `worker.toml` 不再有 `memory_id`：以前 Yonder 读它，作为某一家记忆服务的身份变量交给 harness；现在代码、模板和文档里都不写死哪家记忆服务。旧的 `memory_id` 键和别的不认识的键一样，警告一句、不读（owner 的 bot 都已删掉它，2026-12-13）。harness 要的变量放进 `env`，值经 `yonder bot env set` 存进钥匙串。原因：Yonder 是底座，bot 的记忆是自己目录里的 `memory/`（ADR 0020），用不用、用哪家外部记忆服务是 harness 和 owner 的事；写死一家，换别家或者不用时都得改 Yonder。owner 定，2026-12-13。

## Considered Options

- 留着 `memory_id`、只改说明，不点名哪一家：字段名和它设的变量名还是那一家的。
- 换成通用的明文变量表（`[vars]`）：能用，但要多一种不经钥匙串的 env 来源，以后需要了再说；现在 `env` 已经够用。
