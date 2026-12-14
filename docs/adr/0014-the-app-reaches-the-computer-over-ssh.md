# 手机 app 经 SSH 连电脑上的 herdr-core

app 是 Herdr 桌面版的同级客户端：经 SSH 的 exec 通道跑 `herdr-core connect`，说和桌面一样的 JSON-RPC（分帧多路复用），读写同一份 `herdr-app` 文档。core 没有 TCP 监听，herdr 自己连远程机器也是这样；连上电脑的 core 就看得到它添加的所有机器。SSH 是唯一的鉴权边界：主机指纹第一次确认后固定，变了就拒绝；密码在手机上加密保存，不往电脑写任何东西（不自动装公钥）。只支持 ed25519 和 ECDSA 密钥：russh 的 `rsa` 特性锁定的预发布 `rsa` 和 NSH 的依赖冲突。电脑上除了 Yonder 不另装东西：对话由电脑上的 `yonder feed` 读成行（0039）。手机上的焦点、放大、当前 tab 只记在手机上，不写进共享文档，桌面不会跟着跳。
