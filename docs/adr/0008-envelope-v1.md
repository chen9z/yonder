# 投递信封是一行纯文本头

打进 bot 终端的东西是 `[yonder key=value ...]` 一行，下面是正文；bot 在终端里读，人也读得懂，任何 harness 都不用装插件。外部内容（检查输出）放进 `<payload untrusted="true">`；owner 在微信里说的是 owner 自己的话，不放进去。正文里行首的 `[yonder` 转义成 `\[yonder`，头里的值去掉空白和方括号，所以外部内容伪造不了信封头；自动回在会话文件里按行首的信封找 owner 的消息，靠的也是这一点。改格式要同时改 bot 读的 manual 和找回答的代码。
