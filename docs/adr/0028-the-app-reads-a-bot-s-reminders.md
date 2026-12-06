# 手机在 bot 页上只读它的提醒

bot 页的标题下面一排列出这个 bot 还没结束的提醒，每条一个小块（重复规则、还有多久、内容开头；写还有多久而不写几点，因为手机和电脑可能不在一个时区，`daily@08:00` 是电脑的时间），点开看全文和检查命令。在页面打开时读一次，只读，要改还是在电脑上用 `yonder remind`。读的办法：从这个 bot 的 hc 模板命令（`exec <yonder> bot exec <名字>`）里取出 yonder 那一段，包括模板带的 `YONDER_HOME` 等环境变量，经 core 的 `machine.exec` 跑 `<那一段> remind ls --json`，再按 `bot` 字段挑出这个 bot 的。core 的 PATH 里没有 yonder（实测），用模板里的绝对路径正好；模板改到哪个 Yonder，读的就是哪个。读不到（没有模板、命令跑失败、输出读不懂）就不显示这一排，只写日志。原因：提醒是 bot 自己的例行任务，owner 在手机上和 bot 说话时想知道它还挂着哪些事（参照 xAI Grok Bot 把 Routines 放在 bot 主界面）；owner 定，2026-12-06，只读、只放 bot 页，Bots 列表不变。这样 app 第一次读 Yonder，但只认 `remind ls --json` 这一个命令和它的几个字段，app 仍然不依赖 `yonder-*`。

## Considered Options

- 在手机上也能延后、取消：app 头一回写 Yonder 的台账，要确认框和更多测试；owner 先只要看。
- Bots 列表每行也显示提醒：列表会更挤；owner 选了只放 bot 页。
- daemon 把提醒写进 hc 的标签或文档，app 只读 core：Yonder 多一处要保持同步的状态，提醒改了还得等它写过去。
- 跑 `sh -lc 'yonder ...'` 靠登录 shell 的 PATH：取决于 owner 的 shell 配置，模板里已经有确定的路径。
