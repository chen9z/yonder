# 个人微信走腾讯官方的 iLink 机器人服务

照 Mingle（`earayu/Mingle` 的 `src/channels/wechat/wechat.ts`，MIT）走 `ilinkai.weixin.qq.com`：扫码绑定、长轮询收、`sendmessage` 回，不用逆向的个人号协议。只认扫码的那个账号（owner），别人的消息丢掉；token 只进钥匙串；只连腾讯的 https 地址、不跟重定向，token 不会发到别处。HTTPS 用 `ureq` + rustls（2026-11-30 定）。只做私聊，不做群；Telegram、Discord 之后。iLink 的协议没有文档，字段全照 Mingle，没抓过真实的包。
