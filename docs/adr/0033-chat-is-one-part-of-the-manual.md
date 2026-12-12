# 聊天只在手册里占一段，消息头不带平台，主动找 owner 用 yonder send

owner 从微信或飞书发来的消息，打进终端时消息头只有 `[yonder kind=message id=<id> at=<时间>]`（飞书群里的再加 `group=`），不再带 `via=<平台> from=owner`；手册里微信和飞书各一段合成一段「Your owner in chat」，由 `manual-chat.md` 里的几块拼成：所有绑了聊天的 bot 都有的（最后一句自动发回、别的轮次的最后一句哪里都不去、怎么主动找 owner、owner 的命令），只在绑了微信时才有的（收发图片和文件），只在绑了飞书时才有的（群里不说私聊的事）；harness 不会自动发回最后一句时，才换成「自己用 `yonder send` 回答」那一条。主动找 owner 用新命令 `yonder send`：发到 owner 最近说话的那个平台，bot 不用知道是哪个；在飞书上发到 owner 和它的私聊，不发进群（2026-12-12 改：最近说话的会话可能是群，bot 主动说的私事会进群里；`yonder feishu send` 同样）；worker 不能用（ADR 0034）；`yonder wechat send`、`yonder feishu send` 还在，手册里不再提。原因：终端里打进来的话 harness 本来就当成用户说的，不用再强调「这是 owner」；平台名 bot 用不上，回复发到哪里由 daemon 按台账定；两段手册大半重复，绑了微信的主 agent 这一段占了 35 行，其中「在别的 harness 里自己回答」对 pi、codex、agy 都是多余的，还可能让它们多发一遍；而真正缺的一句（不是 owner 引起的那一轮，最后一句哪里都不去）没有写，2026-12-07 主 agent 在 muse 回报那一轮里问 owner 的话就这样丢了。代码找回答只靠消息头里的 id（`replies.rs`），以前格式的消息头也还认，接着原来对话的 bot 不受影响。owner 定，2026-12-08。

## Considered Options

- 去掉消息头：找回答要靠它在会话记录里认出 owner 的那条消息，改用 hc 的轮次计数去对，要重写 `replies.rs`，换来的只是少几个字。
- 改成只有调 `yonder send` 才算对 owner 说话、不再自动发回最后一句：bot 忘了调，owner 的问题就没有回答；ADR 0010 选自动发回就是为了防这个。
- daemon 自动转发所有轮次的最后一句：worker 的回报、例行任务的中间进度都会发到 owner 手机上；日报这类跨好几轮的活，该说的那句也不一定在提醒那一轮。
