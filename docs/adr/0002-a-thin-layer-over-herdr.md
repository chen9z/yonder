# Yonder 只做 herdr 之上的薄层

agent 跑在 herdr-core（`hc`）的终端里，多台机器、多种 CLI、agent 之间互发消息（`hc send`）、起停和排查（`hc ls`、`hc read`、`hc interrupt`、`hc kill`）都是 herdr 的；人在桌面上直接用 Herdr。Yonder 只补它没有的：bot 的定义和 `SOUL.md` / `MEMORY.md`、提醒、个人微信、Android app。2026-11-29 定（S1）。

明确不做：自己调模型或当 harness；bot 的起停、暂停、重置、运行状态；「总管」：不判断活该派给谁、不拆活（owner 交出去的事跟到了结，见 0063）；Herdr 桌面 mod（网页可以有，见 0040）；记忆搜索、每天自动整理、改记忆要审批。手机首页对着哪个 bot 是手机自己的设置，不是 Yonder 的总管。

## Considered Options

- 照 Grok Bot / Mingle 做一个完整的桌面 app（C1、L1、U1–U4、D1、D2a、B3b–B7：自己的 bot 起停和状态机、任务、交接、总管、桌面三栏、本机直连）：做出来、装上了，又在 S1 删掉，因为这些 herdr 都已经有，两套并存只会对不上。代码在 git 历史里。
