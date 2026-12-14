# 手册示范给 hc 的文本用单引号

手册（`manual.md`、`manual-worker.md`、`manual-chat.md`）里 `hc send`、`hc run`、`yonder send` 的示范都用单引号，不另写规则。背景：12-13、12-14 两天，主 agent 把带反引号的任务写在 zsh 双引号里，反引号被当成命令执行，`hc run` 挂了 12 分钟，当天的资讯汇总没派出去。它的记忆里 12-13 就写了「严禁双引号」，12-14 照犯；手册自己示范的正是双引号，它 86 次带文本的 hc 命令里 58 次用了双引号，照着示范写。单引号里反引号和 `$(...)` 都不展开。hc 0.1.23 的文本只能是命令行参数，不读 stdin，也没有 `--file`（实测，2026-12-15）。owner 定，2026-12-15；agy、codex 讨论过。

## Considered Options

- `yonder worker run <worker> --file <任务>`，Yonder 把文件原样作为一个参数交给 hc（做过，回退了）：它也只是约定，agent 照样可以绕开它直接 `hc run`；只管起 worker，不管 `hc send` 和起 bot。
- 再写一条「文本里有 `'` 就写进文件、只发路径」：它 26 次用单引号传的任务（约 2 KB 的中文 Markdown）里一次也没有 `'`，有了模型也会自己转义；防一件没发生过的事，不写。
- 每次都把文本写进文件、只发路径：多行文本放在单引号里同样安全。
- 单引号 heredoc（`"$(cat <<'EOF' … EOF)"`）：写法复杂，记忆里有这条规则仍然写错。
- harness 层拦截（agy 的 `PreToolUse` hook 在执行前拒绝双引号里带反引号的 hc 命令）：只管一种 harness，属于 owner 的 agy 配置，不是 Yonder 的。
- 请 hc 支持 `--file` 或 stdin：可以向上游提，不在 Yonder 里绕。
