# 只有一个二进制 `yonder`，后台进程是 `yonder daemon`

原来是两个二进制 `yonder` 和 `yonderd`，读写同一个台账，分开升级会版本对不上（`ledger_too_new`）。Y1 把 `yonderd` 并成子命令，launchd 的 plist 跑 `[yonder, daemon]`。为了不动已经装好的 home，锁和日志仍叫 `yonderd.lock`、`logs/yonderd.log`、`logs/yonderd.out`。
