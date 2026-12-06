# 台账每天复制一份到 backups/

daemon 每天 23:50 提交 bot 文件之前，先用 SQLite 的 `VACUUM INTO` 把 `ledger.db` 整份复制到 Yonder 家里的 `backups/ledger-<日期>.db`，保留最近 14 天，更早的删掉；复制失败只记一行日志，不影响提交。原因：提醒、微信和飞书的绑定、投递和回答的记录都只在 `ledger.db` 里，每日提交（ADR 0020）按 `.gitignore` 不带它，盘坏了或文件被写坏就没了；家里的 `.gitignore` 早就写着「要备份的走 backups/ 同步到异机」，但没人生成过这个目录（2026-12-07 发现）。`backups/` 不进 git，同步到哪台机器由 owner 定，Yonder 不管。owner 定，2026-12-07。

## Considered Options

- 每天一条提醒让 bot 去备份：备份交给模型做，做没做、做对没有都没保证；daemon 本来每天就在这个时间动手。
- 把 `ledger.db` 放进每日提交：二进制文件每天一版，仓库会越来越大，而且会推到上游。
- 用 `.backup` 或直接复制文件：WAL 模式下直接复制可能不完整；`VACUUM INTO` 在同一个连接里做，结果是一份一致、压实的数据库。
