# 一轮里每个 bot 的终端只问 hc 一次，投递前和往里打过字后再问

daemon 一轮里有三处要知道 bot 的终端在哪、在不在忙：`keep_up` 看它起没起来，`deliver` 往里发，`answer_turns` 看那一轮完没完。以前每处都各跑一次 `hc ls --json --label yonder.bot=<name>`，3 个 bot 都 keep、都有要发的、都在等回答，一轮要 fork 9 次 hc。现在 `Daemon` 里加了一张表 `looked`，`tick` 一开始清空，每秒单独跑的 `answer_turns` 一开始也清空。表里存每个 bot 这一轮问到的结果，出错的结果也存。`deliver` 给一个有东西要发的 bot（消息、命令或提醒）决定领什么之前，先删掉它那一项再问一次，不沿用 `keep_up` 问到的：两次之间 bot 可能开始干活了（owner 在终端里给了它活，或者 daemon 正在查、起别的 bot），沿用过时的 `idle` 会让随后到的 `/stop` 不去 `interrupt`，回一句「is not working」就把命令结成 `sent`，再也不做；纯提醒也会在它这一轮中间被放进去。没东西要发的 bot 不在 `deliver` 里，仍用 `keep_up` 那次。往终端里发过东西（`send_to`）、做过一条命令（它可能打了字、停了这一轮或按了 Esc）或者起了它（`start`）之后，也把这个 bot 的那一项删掉，下次用到时重新问。不删的话，`answer_turns` 看到的还是发之前的 `done`：hc 没给 turn 的消息会被当成这一轮已经结束，它的计时从这时就开始了。`deliver` 什么都没往里发时，同一轮的 `answer_turns` 用的是投递前问的那次。`hc ls` 失败时和以前一样：`deliver` 记下原因，`answer_turns` 什么都不做，在等的回答不会被标成 `lost`；有东西要发的 bot 这一轮会因此多问一次。现在一轮里有东西要发而且发了的 bot 问三次（保活、投递前、发过之后），要发但没发出去的问两次，没东西要发的问一次；3 个 bot 都 keep、都有要发的、都在等回答，一轮还是 9 次，没东西要发的一轮从 6 次降到 3 次（`daemon.rs` 的 `each_bot_is_looked_for_once_a_round_and_again_to_send`；投递前重新问由 `a_bot_is_looked_at_again_before_what_waits_for_it_goes` 守着）。

## Considered Options

- 投递也沿用 `keep_up` 问到的结果（一轮最多问两次）：`keep_up` 之后 bot 开始干活，`/stop` 会被当成「没在工作」永久结掉，提醒会插进它正在干的一轮；省下的一次 `hc ls` 换不来这个。
- 一轮只跑一次不带 `--label` 的 `hc ls --json`，所有 bot 共用：hc 0.1.23 的 `hc ls --json` 每行只有 address、agent、cwd、state、status、turn、where、name、parent、template，没有 labels（2026-12-17 在本机实测），分不出哪个终端是哪个 bot 的；`--label` 只能按 `k=v` 精确匹配，多个条件是「都要有」，不能按键匹配，也不能「有其一」。
- 用 `hc connect` 调 `terminal.list`：一次就能拿到每个终端的 labels，但这里的行没有 `agent`，`status` 是 `{app, state, msg}` 这样的对象（同日实测）。要自己从 `status.app`、`foreground`、`argv` 推出 `hc ls` 给的 `agent`，还要和它判断 shell 的规则一致；推错了，信封会被当成命令打进 shell。hc 的源码手边没有，这套推法没法核实。
- 记住 bot 对应的地址，之后每轮只跑一次全量 `hc ls` 看状态：标签会变（`yonder bot exec` 起来时会给自己打标签，`k=` 会去掉标签），同一个 bot 也可能新开一个终端。记住的地址会过时，和「按标签找第一个活着的终端」就不是一回事了。
