# 对话上方显示上下文里有多少 token，不显示百分比

手机上对话输入框上方原来只有 Pi 有一行状态：从 Pi 的屏幕上抠出模型、思考档位和「上下文 13%」的进度条；codex、agy、Claude Code 什么都没有，而 owner 常用的 bot 里四个有三个不是 Pi。owner 要看的是实际的 token 数，不是百分比。

现在由 `yonder feed` 在电脑上从会话文件里读：最后一次回答说它的上下文里有多少 token、用的什么模型（`Transcript::context`），放在 `log` 行的 `context` 字段里发给手机；手机显示成「模型　131,419 tokens」。各家的数（2026-12-20 在这台电脑上的文件里看过）：
- pi：回答的 `usage.totalTokens`（输入、输出、读缓存、写缓存之和）；模型取回答的 `model`，或 `model_change`。
- codex：`token_count` 事件里 `last_token_usage.total_tokens`（这次请求的输入，含缓存，加输出）；模型在 `turn_context`。
- agy：回答的 `input_tokens + cache_read_tokens + output_tokens`。
- Claude Code：回答的 `usage` 四项之和；它自己补的 `<synthetic>` 消息（四项全是 0）不算。

在当前分支上往回找（pi 回到早先的消息，就是那条分支上的数）；碰到压缩就停，压缩后到下一次回答之前不显示数字，因为压缩前的数已经不对了。模型名去掉 provider 前缀。Pi 的模型和思考档位仍取它屏幕上的（会话文件里没有思考档位）。

协议：`context` 只在这次真的读了文件时才带（什么都没说就是空对象）；没读（文件没变，`unchanged`）就不带，手机沿用上次的。字段是可选的，所以新 `yonder` 配旧 app，旧 app 不认识这个字段，忽略；旧 `yonder` 配新 app，就是没有数字。手机存的对话（ADR 0050）也带着它。

## Considered Options

- 百分比或进度条：owner 不要。要算百分比还得知道窗口，只有 codex 和 Pi 的屏幕给了窗口。快满时变黄、变红的提示也跟着去掉了。
- 继续只从 Pi 屏幕上抠：其他三家没有屏幕可抠，而且屏幕上只有百分比。
- 加一种新的 `Out` 行：旧 app 碰到不认识的类型会整份解析失败，对话就打不开了；`log` 上加一个可选字段不会。
- 用整次会话累计的 token（codex 的 `total_token_usage`）：那是花了多少，不是上下文里现在有多少。
