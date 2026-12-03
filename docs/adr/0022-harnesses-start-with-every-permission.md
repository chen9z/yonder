# harness 默认放开全部权限

bot 自己干活，终端前没人点批准，所以 `yonder bot exec` 给每家 harness 默认加上放开权限的参数：codex `--dangerously-bypass-approvals-and-sandbox`，Claude Code 和 agy `--dangerously-skip-permissions`；bot 的 `args` 里写了它，或写了另一种问法（codex 的 `-a`、`-s`、`--approve-for-me`，Claude Code 的 `--permission-mode`，agy 的 `--mode`），就不加。codex 另外默认 `-c features.memories=false`：bot 的记忆在它的 `memory/`。原来每个 codex bot 在 `args` 里各抄一遍，agy 刚接入时只有它默认放开，两边不一致。2026-12-03 定。
