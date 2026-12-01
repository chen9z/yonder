# 投递至多一次：可能已经送到的记 lost，不重发

提醒和消息打进 bot 终端用 `hc send`。hc 在打字前就拒绝（错误种类在白名单里）才放回 `pending` 重试；其余失败、超时、被信号打断、daemon 在发送中途退出，都可能已经打进去了，记 `lost`，不再发。再发一遍，bot 可能收到两遍、做两遍；`lost` 在 `yonder ctl status` 里看得到。微信也一样：`send` 超时报 `uncertain`，回答发到一半 daemon 停了记 `failed`，都不重发（iLink 不去重）。
