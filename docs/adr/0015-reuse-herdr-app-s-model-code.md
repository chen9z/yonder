# 原样复用 herdr-app 的模型代码

`crates/herdc-model` 是 herdr-app 的 `layout.rs`、`model.rs`、`mirror.rs`（Apache-2.0，见 `app/NOTICE`），不按文档重写：文档格式、分屏增删的权重、命名规则、attention 规则都和桌面逐行一致，还直接带上它们的单元测试。手机和桌面读写同一份文档，差一点就会互相改坏。代价是这几个文件跟着 herdr-app 走，不按本仓库的写法改。
