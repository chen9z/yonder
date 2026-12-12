# 飞书走扫码建的 PersonalAgent 应用，群里 @ 谁就是对谁说

`yonder feishu link <bot>` 在终端里显示二维码，owner 用飞书扫码，确认后飞书给这个 bot 建一个 PersonalAgent 应用（`accounts.feishu.cn/oauth/v1/app/registration`，`begin` 再 `poll`），给回应用的 id、secret 和扫码人的 open_id：secret 只进钥匙串（ADR 0013），扫码人就是 owner，只认他的消息。收消息走长连接：用 id 和 secret 换一个 WebSocket 地址（`/callback/ws/endpoint`），帧是 `pbbp2` 的 protobuf，手写编解码，不引入飞书 SDK 和 prost；事件写进台账后才回执，没回执的飞书会重推，按 `(bot, message_id)` 去重。一个 bot 一个应用，在飞书里是单独的联系人；把几个 bot 的应用拉进同一个群，owner @ 谁，消息就只进谁的终端，别的 bot 不收（群里认 bot 用它的 open_id、union_id 和名字，建链接时从 `/bot/v3/info` 取，记在 `links.me`）。回答照 ADR 0010 从会话文件取，用「回复这条消息」发回去，所以私聊里问的回私聊、群里问的回群里；飞书不让回复（消息删了之类）时，发到那条消息原来所在的会话：信封头带 `group=` 就发回那个群，不带就发 owner 的私聊，不再退到 owner 最近说话的那个会话（`links.context`，可能是别的群）。飞书重推的、已经去重丢掉的消息也不再改 `links.context`。一个 bot 可以同时绑微信和飞书，绑定按 `(bot, platform)` 记（台账第 12 版），回答回到消息来的那边。第一版只收发文字，图片和文件只写名字。owner 定，2026-12-05。协议照 Multica 的 `server/internal/integrations/lark` 读出来，帧的字节和它钉住官方 SDK 的 golden 一致。没实测过：个人飞书账号能不能扫出 PersonalAgent、它建出来的应用是不是默认就开了长连接和 `im.message.receive_v1`（Multica 的排错文档说可能要去开发者后台打开并发版）、离线期间的消息会不会补推、多个 bot 在同一个群里 mentions 的 id 各自看到的是不是对得上（Multica 说 open_id 对不上，改用 union_id，所以也比名字）。

群里来的消息，信封头上带 `group=<群 id>`。一轮回答如果涉及不止一个会话（微信、飞书私聊、各个群各算一个），回答只发到私聊的那几个；群里只回一句「答案在私聊里」，没有私聊时说在终端里。原因：bot 的同一个会话里，私聊和群的消息会排进同一轮，回答可能用到私聊里说的话，原样发进群就泄露给群里其他人了（codex 和 agy 评审时指出，2026-12-07 修）。

## Considered Options

- 一个飞书机器人带所有 bot，按「@名字」或话题分派：只要扫一次码，但回答要标上是谁说的，群里也分不清谁在说话；每个 bot 一个应用，飞书自己就把人分开了。
- 群里没 @ 谁就交给主 agent：PersonalAgent 收不收没 @ 它的群消息不清楚，收到了也会让每条群消息都进主 agent 的终端；先只认 @。
- 用飞书官方 Go SDK 的做法起一个 sidecar：多一个进程和一门语言；长连接协议只有两个 protobuf 结构，自己写更小。
- 绑定还是一个 bot 一条、换平台就覆盖：主 agent 要么留在微信、要么进飞书群，不能两边都在。
