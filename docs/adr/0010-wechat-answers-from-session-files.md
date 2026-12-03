# 微信里的回答由 daemon 从会话文件里取，不靠 hook，也不靠 bot 调工具

bot 在 pi、codex 或 agy 里时，owner 的消息打进终端后记「等回答」；hc 报这一轮结束（`turn` 变大、不在干活）后，daemon 在 harness 的会话文件里按信封找到这条消息，取那一轮最后说的话发回微信。一轮里进来的几条由同一个结尾一起回答；12 小时没结果就算了；被 `/stop` 的不发。Claude Code 和别的 harness 不等回答，bot 自己用 `yonder wechat send`。2026-11-30 定，照 Multica。

## Considered Options

- harness 的 hook（codex 的 `notify` 和 Stop hook、Claude Code 的 Stop hook、pi 的 `agent_settled`）：每家一套，codex 的 Stop hook 还要在 `/hooks` 里点信任。owner 选了 hc 的状态加会话文件，比 hook 和读屏幕简单。
- bot 自己调回复工具（Claude Code Channels 的做法）：I1 第一版就是 bot 用 `wechat send` 回；改成 daemon 发，回答不再靠 bot 记得调、只调一次。没有会话文件读法的 harness 还是这样。
