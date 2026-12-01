# 手机 app 只做 Android，复刻 core 和内置 mods 的功能，界面按手机重做

app 用 NSH（纯 Rust）写，只出 Android 包（arm64，Android 9 起）；桌面直接用 Herdr。core 的能力和 Herdr 内置 mods 的功能（spaces、tabs、agents、files、changes、worktree 等）都做，界面按手机重新设计；用户自己的 JS mods 和 layout 不在手机上跑（它们依赖桌面的 gpui-shell 运行时），窗口类命令（最小化、更新、遥测）不做。系统通知和后台常驻做不了：NSH 0.4 没有通知 API，打包的 APK 不能加 Java 写前台服务。

## Considered Options

- macOS 桌面版（D1、D2a、U1–U4）：做过，S1 删了，见 0002。
- 命令面板：做过，它做的事 `+`、「更多」、搜索和长按菜单都有，删了；引擎的命令表（`herdc_engine::COMMANDS`）还在。
