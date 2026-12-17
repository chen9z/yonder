# 提醒不再盯命令

去掉 `yonder remind set --check`（连同 `--once`、`--for`）：提醒只按时间响。删掉的有台账 `reminders` 表的 8 个检查列（`check_cmd`、`check_hash`、`check_once`、`check_until`、`last_checked_at`、`check_failures`、`check_error`、`check_alerted`），daemon 里最多两个并发的检查线程和停机时等它们的那段，`check_changed`、`check_failing`、`check_expired` 三种触发和它们的信封、本机通知文案，manual 里讲检查和 payload 的段落，app 提醒详情里的「检查命令」。`check_exec` 只留 hc、通知、钥匙串还在用的「在自己的进程组里跑一个命令、到时限杀整组」。台账升到第 16 版：重建 `reminders` 去掉这 8 列；升级时还在盯的提醒记 `cancelled`，不让它变成每个间隔都响一次的普通重复提醒；已经结束的 `expired` 提醒、检查留下的投递（`trigger_kind` 为 `check_*` 的行）原样保留，所以这两处的取值约束照旧。原因：20 天里一次都没用过（2026-12-18 查台账），它却占着 8 列、一个线程池和 3 种触发，daemon 的每一轮、停机、`--once` 都要为它多等一步；bot 自己能写脚本定时跑命令、比较输出，用不着 Yonder 替它盯。owner 定，2026-12-18。

## Considered Options

- 保留现状：没人用的代码照样要维护，改 daemon、台账、投递时都得顾着它。
- 降成只看退出码的边沿触发（命令由成功变失败或反过来时提醒一次）：能去掉输出哈希、payload 和输出截断，但线程池、停机等待、触发种类和台账列还在，减掉的不多；真要盯，bot 写个定时跑的脚本就够了。
