# agy 答完没有，问 agy 自己

微信里 owner 发给 agy bot 的话，回复要等这一轮结束才发。原来只认 hc：`hc ls` 不再是 working、turn 加了一，才去会话文件里找回复。agy 留了后台命令时，hc 一直报 working，直到后台命令结束、agy 又说了一句才算完。回复因此晚到，后台命令跑多久就晚多久。实测（agy 1.5.31，2026-12-16）：agy 02:32:39 答完，后台 `sleep 75` 还在跑；hc 到 02:33:55 才报 done，中间一直是 working、turn 0。

agy 自己记着答没答完：`~/.gemini/antigravity-cli/conversation_summaries.db` 里，每个对话一行，`status` 在它答完的那一刻变成 `CASCADE_RUN_STATUS_IDLE`；后台还有命令时，`not_fully_idle` 是 1。所以 hc 报 working 时，agy bot 的回复改问 agy。先在全部会话文件里按 `docs/adr/0047` 定下每条消息归哪份文件，再看那份文件里这一轮结束没有：
- transcript 里收尾的 `PLANNER_RESPONSE` 之后，agy 又收进了下一条 `USER_INPUT`：它自己开始了下一轮，这一轮答完了，就发。agy 忙着时 owner 追发的消息排在队里，agy 答完上一条接着就取下一条，中间不一定回到 IDLE。2026-12-19 就是这样：第一条 03:32:21 答完，03:32:46 取了追发的那条，daemon 那 25 秒里一次也没读到 IDLE，第一条的回答扣到 03:36 第二条答完才一起发。实测（这台电脑上一份 11.9 MB 的 agy 会话，2026-12-19）：收尾回复后紧跟 `USER_INPUT` 的 273 处全是新来的消息（Yonder 投的、hc 带来的、终端里打的），没有一处是 agy 自己插的。
- 收尾在文件末尾：那份文件的对话那一行是 IDLE，才发。读不到那个库（没有 agy 在跑时它没有 `-wal`，只读打不开）就当不知道，照旧等 hc。

hc 报 working 时不计「写完了没找到」的时限，那些只在 hc 说结束之后才算。

归属在先：以前 hc 报 working 时先只留 IDLE 的文件，再从中找信封。bot 还在忙、同一种 harness 的 worker 拿着不带包装的原信封先答完时，bot 的文件被剔掉，worker 的话就成了回答。现在 IDLE 只决定胜出那份文件里的回答发不发，不决定归属；一轮里每份文件至多问一次库，下一轮已经开始的不用问。

后台命令结束后 agy 再说的话不发：那是另一轮，不是对 owner 这条消息的回答。

owner 定，2026-12-16；下一轮开始也算结束、先定归属，2026-12-19。

## Considered Options

- 静默 30 秒就当答完（ADR 0041，已删）：是猜，后台命令安静时会误判，owner 不要。
- 只看 transcript 里的收尾就发，不问 agy：transcript 只说写了什么，不说 agy 还在不在跑；用 agy 自己记的状态，才是它说的「答完了」。
