# 不是密钥的变量明文写在定义里

`bot.toml` 和 `worker.toml` 多一个 `vars = { NAME = "value" }`：不是密钥的环境变量（比如 bot 在某个记忆服务里的身份名）连值一起写在定义里，`bot exec`、`worker exec` 起 harness 时放进它的环境，先放 `vars` 再放 `env` 的钥匙串值。`env` 照旧只写名字、值在钥匙串，专给密钥；同一个名字不能既在 `env` 又在 `vars`。什么算密钥由 owner 判断，Yonder 不猜。原因：身份名这类值不是秘密，存进钥匙串要多一步 `env set`、换机器还得重存，也看不出定义里到底给了什么。实测（hc 0.1.23，2026-12-13）：`hc run` 不把调用方的环境带进新终端，`worker exec` 起的 worker 也拿不到派它的 bot 的变量，所以每个 bot、worker 要什么就写在自己的定义里。owner 定，2026-12-13。

## Considered Options

- 身份名也存钥匙串（ADR 0035 原来的说法）：owner 否了，不是密钥的东西不进钥匙串。
- `env` 里写 `NAME=value` 表示明文：一个列表混两种来源，最容易把密钥顺手明文写进去。
- 看着像密钥的 `vars` 报错（按名字里的 `TOKEN`、`API_KEY` 等整段和值的形状判断）：做过，owner 去掉了。owner 的 `bots/` 只推到局域网里自己的机器，写什么由 owner 负责；按名字猜也会误伤正常变量。
