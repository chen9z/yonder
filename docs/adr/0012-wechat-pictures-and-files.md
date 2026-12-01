# 微信的图片和文件：收的存在 Yonder 的 home，bot 用自己的工具打开

照 Mingle 走腾讯 CDN（每个文件一个 AES-128-ECB 密钥；加解密用 RustCrypto 的 `aes`、`md-5`，2026-11-30 定）。收到的由监听线程下载、解密，存进 `~/.yonder/files/<bot>/<日期>/`（0700 / 0600，30 天后按天删），消息里只写一行路径，bot 用自己的读文件工具打开：不用为每个 harness 做附件传法。一个最大 100 MB，整个放进内存加解密。发用 `yonder wechat send --file`；自动回只发文字，pi、codex 的 bot 发文件就单独 `--file`。
