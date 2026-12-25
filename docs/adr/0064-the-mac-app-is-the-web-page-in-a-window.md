# Mac 上的 app 就是网页，外面套一个窗口

`mac/main.swift` 一个文件：WKWebView 打开 daemon 提供的网页（0040，地址从 `~/.yonder/config.toml` 的 `[web] listen` 读），Dock 角标是等 owner 定的有几件，窗口不在前面时有新的就发系统通知，点了打开那一件。什么算新的、怎么说，由页面决定（`index.html` 的 `news`、`reveal`），外壳只管递出去，所以网页改了它不用重装。关掉窗口不退出；看不见时页面自己的定时器会歇着，外壳每 15 秒叫它读一次。owner 要一个独立的 Mac app，不想在浏览器里找标签页（2026-12-26）；先做这个小的试用。

`sh mac/build.sh --install` 用本机的 `swiftc` 编，临时签名（ad-hoc），只给自己这台用，装到 `~/Applications`。macOS 26 实测：同一个包放在别处运行，通知权限直接被拒（`UNErrorDomain 1`）；在 `~/Applications` 里才会问 owner 要不要允许。

## Considered Options

- 手机那套 Rust 界面打成 Mac 窗口（本地分支 `desktop` 试过）：对话页没有标题栏，手机的排法在宽屏上不合用，三栏要另做一遍；网页已经有三栏。
- Electron 或 Tauri：多一套工具链，要的只是一个窗口、一个角标和通知。
- 浏览器的「添加到程序坞」：tailnet 上是 http，浏览器不给通知权限。
