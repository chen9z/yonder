# 密钥只放在钥匙串里

bot 的 env 值和微信的 token 存在登录钥匙串（`/usr/bin/security`，值用 `-X` 十六进制从 stdin 给，不进命令行参数）；不进台账、日志、提示词、命令行参数，`bot exec` 起 harness 时才取出放进它的环境。手机 app 的密钥用 Android Keystore。加密或取不到就报错，不退回明文（`AGENTS.md` 工程规则 7）。代价是 Yonder 只在 macOS 上跑（CI 也因此在 macOS 上）。
