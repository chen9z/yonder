# 网页端：daemon 在 tailnet 上提供一个页面，不要令牌

`yonder serve --listen <地址:端口>`，或 daemon 按 `config.toml` 的 `[web] listen`，提供一个网页：列出在跑的 agent（bot 按 `yonder.bot` 标签排在前面），点开是和它的对话（同一个 `herdc_transcript::feed`，见 0039），能发消息（`hc send`，以 Yonder 而不是某个终端的身份）、停止当前一轮（`hc interrupt`）、点开某一步看完整输入和结果；右边是「任务」（0063），请示在那里答，事项在那里收下或退回（`/api/job`、`/api/do`，直接读写台账，和 `yonder` 命令走同一套状态机）。页面是一个文件，编进二进制；HTTP 用 `tiny_http`（不带 TLS：流量走 Tailscale，本身加密）。只能监听本机回环地址或 tailnet 地址（100.64.0.0/10、fd7a:115c:a1e0::/48），不要令牌：能连上 tailnet 的就当是 owner。为防别的网站借浏览器打过来，`Host` 必须是监听的地址（或 `*.ts.net`），改东西的请求必须是 JSON、`Origin` 是页面自己。daemon 每轮重试监听直到成功：登录时 tailnet 地址常比 daemon 晚出现。列表、任务和对话的变化由电脑推过来（`/api/follow`，0075）。背景：owner 要网页端（2026-12-15），像 Loomr 的 `loomr serve`；选了 tailnet 加无令牌。

## Considered Options

- 只监听 127.0.0.1，别的设备走 SSH 隧道：最安全，手机上用起来麻烦。
- tailnet 加令牌（存钥匙串，页面第一次输入）：多一层，owner 认为 tailnet 已够。
- Node/Bun 写的单独服务和前端构建（Loomr 的做法）：多一套工具链和要分发的东西；Yonder 是一个二进制（0006）。
- 先做 Herdr 桌面 mod：owner 定先不做。
