# 手机连 Mac 时，core 放在桌面会话里启动

macOS 的钥匙串按登录会话解锁：桌面登录只解开桌面会话的，SSH 会话里的一直锁着，里面起的进程也读不到。core 没在跑时，`herdr-core connect` 会顺手把它启动；带着 `SSH_CONNECTION` 时就启动在这个 SSH 会话里，之后每个 agent 都跟着它。2026-12-30 重启后，手机比桌面登录早 4 秒连上，当天 herdr 里的 agy 要重新登录，签名密钥也取不到，直到 owner 手动解锁。

所以手机的连接脚本（`herdc-ssh` 的 `AT_THE_DESKTOP`）在 Mac 上先看有没有人登录了桌面（`launchctl print gui/<uid>`）：有，就去掉 `SSH_CONNECTION`，hc 会经 launchd 把 core 启动在桌面会话（hc 0.1.23，实测）；没有，而开机还不到两分钟，就不连，说一句还在启动，由 app 的重连接着试；超过两分钟，照旧在 SSH 会话里启动，没人登录桌面时手机也连得上，只是钥匙串锁着。已经在跑的 core 不受影响。

只管这个 app 的连接：别的电脑上的 hc 先连过来，仍会把 core 启动在 SSH 会话里。那时在 herdr 之外的终端里跑 `hc server restart`，新开的终端就在桌面会话里，已经开着的要重开。

## Considered Options

- `yonder daemon` 开机后跑一次 `hc server restart`：桌面登录前后 herdr 已经把上次的终端恢复了，它们留在旧会话里。
- 在脚本里一直等到桌面登录：app 等 15 秒就断开重连，留在电脑上的脚本到点还会自己把 core 启动起来。
- 等 core 的 socket 出现：被杀掉的 core 会留下 socket 文件，`hc server status` 又会把 core 启动起来，都看不出它在不在跑。
