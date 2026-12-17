# 微信不收的话先留着，owner 再说话时发

iLink 发消息要带 owner 最近一条消息的 `context_token`。owner 太久没说话，`sendmessage` 就回 `ret` -2，什么都发不出去，直到 owner 再发一条。实测（主 bot 每天早上用 `yonder wechat send` 发的速览，2026-12）：距 owner 上次说话 19.7、23.1 小时都发出去了，31.8、55.8 小时都被拒（-2）；owner 一说话又能发。Tencent/openclaw-weixin #286、#309 和 hermes-agent 几个 issue 记的是同一回事，各家量出的时限不一（有人量到 2 分钟，有人 24 小时），这里没有按时限推算，只看 -2。

现在被 -2 拒的文字不丢：记进台账的 `held` 表。listener 一听到 owner 的新消息，就用这条消息的 `context_token` 按顺序发出去，早于 bot 自己的回答。一次领一条、发完再领下一条，领的时候核对还在一天之内、绑定还是听到消息的那个；一轮只发到开始时最新的那条。状态：
- `held` → `sending` → `sent`；
- 发的时候又是 -2：回到 `held`，只留下原文从被拒那段起的部分（前面收下的段不再发），从这时重新计时，等下一条；
- 别的错误：`failed`，不再发；
- listener 停下时还在 `sending` 的：`failed`，因为可能已经到了，iLink 不会去重；一次只领一条，没领到的还是 `held`；
- `held` 超过一天：`expired`，因为一天的消息到那时已经有新的了；没来得及标的也不再领。

`yonder wechat send` 碰到 -2 时：
- 只有文字：把原文从被拒那段起的部分留下，告诉 bot 留着了、owner 说话时发，退出码 0；
- 带文件：文件不留，因为上传到 CDN 的东西多久失效没实测过。报错 `stale`，让 bot 等 owner 说话后再发。

daemon 自己的回答（`listen::answer`）不走这条路：owner 刚说过话，回答最多等 12 小时，没见过它被拒。

owner 定，2026-12-16。

## Considered Options

- 照 codeg 存在内存里：daemon 一重启就丢；台账里的才有出路。
- 不带 `context_token` 发：openclaw-weixin #286 实测一样是 -2。
- 按 owner 上次说话的时间预先判断、提醒 owner 说句话：是猜，时限没有准数。
