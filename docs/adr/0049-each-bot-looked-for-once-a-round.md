# 一轮里每个 bot 的终端只问 hc 一次，往里打过字再问

daemon 一轮里有三处要知道 bot 的终端在哪、在不在忙：`keep_up` 看它起没起来，`deliver` 往里发，`answer_turns` 看那一轮完没完。以前每处都各跑一次 `hc ls --json --label yonder.bot=<name>`，3 个 bot 都 keep、都有要发的、都在等回答，一轮要 fork 9 次 hc。现在 `Daemon` 里加了一张表 `looked`，`tick` 一开始清空，每秒单独跑的 `answer_turns` 一开始也清空。表里存每个 bot 这一轮问到的结果，出错的结果也存，同一轮里不会因为 hc 出错再问一遍。往终端里发过东西（`send_to`）、做过一条命令（它可能打了字、停了这一轮或按了 Esc）或者起了它（`start`）之后，就把这个 bot 的那一项删掉，下次用到时重新问。不删的话，`answer_turns` 看到的还是发之前的 `done`：hc 没给 turn 的消息会被当成这一轮已经结束，它的计时从这时就开始了。`hc ls` 失败时和以前一样：`deliver` 记下原因，`answer_turns` 什么都不做，在等的回答不会被标成 `lost`。现在一轮里发过东西的 bot 问两次，没发过的问一次；3 个 bot 的那个例子从 9 次降到 6 次，没东西要发的一轮从 6 次降到 3 次（`daemon.rs` 的 `each_bot_is_looked_for_once_a_round_and_again_once_typed_into`）。

## Considered Options

- 一轮只跑一次不带 `--label` 的 `hc ls --json`，所有 bot 共用：hc 0.1.23 的 `hc ls --json` 每行只有 address、agent、cwd、state、status、turn、where、name、parent、template，没有 labels（2026-12-17 在本机实测），分不出哪个终端是哪个 bot 的；`--label` 只能按 `k=v` 精确匹配，多个条件是「都要有」，不能按键匹配，也不能「有其一」。
- 用 `hc connect` 调 `terminal.list`：一次就能拿到每个终端的 labels，但这里的行没有 `agent`，`status` 是 `{app, state, msg}` 这样的对象（同日实测）。要自己从 `status.app`、`foreground`、`argv` 推出 `hc ls` 给的 `agent`，还要和它判断 shell 的规则一致；推错了，信封会被当成命令打进 shell。hc 的源码手边没有，这套推法没法核实。
- 记住 bot 对应的地址，之后每轮只跑一次全量 `hc ls` 看状态：标签会变（`yonder bot exec` 起来时会给自己打标签，`k=` 会去掉标签），同一个 bot 也可能新开一个终端。记住的地址会过时，和「按标签找第一个活着的终端」就不是一回事了。
