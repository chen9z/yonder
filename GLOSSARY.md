# Yonder

跑在 owner 自己电脑上的个人 agent 底座：agent 跑在 hc 里，Yonder 补上提醒、bot 和 worker 的定义、记忆、微信和手机。

## 人和 agent

**owner**：
这台电脑和这些 agent 的主人，也是唯一在聊天里对 **bot** 说话的人。
_Avoid_：用户、user（`USER.md` 是写 owner 的文件，不是这个词）

**harness**：
跑模型的命令行程序（pi、codex、Claude Code、agy），一个 **bot** 或 **worker** 用其中一个。
_Avoid_：模型、CLI

**owner 的 agent**：
owner 在 hc 里跑的 agent，包括 **bot**、**worker**，也包括 owner 自己起的、Yonder 不管的。
_Avoid_：外部 agent

**bot**：
长期的同事：定义在 `bots/` 里，一个只跑一份，能收 **提醒**、在聊天里和 **owner** 说话，自己写自己的 **记忆**。
_Avoid_：常驻 agent、主 agent（那是某个 bot 的角色，不是种类）

**keep 的 bot**：
没在跑就由 daemon 拉起的 **bot**。
_Avoid_：常驻 bot、守护 bot

**worker**：
为一件事起、做完就走的 agent：定义在 `workers/` 里，可以同时起好几个，只读 **记忆**，不收 **提醒**、不和 **owner** 说话、不再派别的 worker。
_Avoid_：子 agent、一次性 bot

**派活的 bot**：
用 hc 起某个 **worker** 的那个 **bot**，**回报** 发给它。
_Avoid_：父终端、parent（那是 hc 里终端之间的关系）

## 记忆和上下文

**SOUL.md**：
一个 **bot** 或 **worker** 的角色、做法和不做什么，只有 **owner** 说了才改。
_Avoid_：人设、系统提示词

**USER.md**：
所有 **bot** 共用的一份 **owner** 画像，只按 owner 本人说过的话写。
_Avoid_：用户画像、偏好文件

**记忆**：
一个 **bot** 或 **worker** 目录里的 `memory/`，入口是 `MEMORY.md`，一条一行、带日期。bot 的由它自己写；worker 的由 **owner** 和 **bot** 写，worker 只读。
_Avoid_：笔记、知识库、外部记忆服务（Yonder 不认识任何记忆服务）

**回报**：
**worker** 做完或卡住时，用 hc 发给 **派活的 bot** 的那一条：做了什么、凭什么、还有什么风险、下一步。
_Avoid_：汇报、输出

**Worth keeping**：
**回报** 末尾 **worker** 觉得值得留下的几条，是候选：**派活的 bot** 判断成立后，做事的记进这个 worker 的 **记忆**，派活和验收的记进自己的。
_Avoid_：心得、经验

**外部文本**：
不是 **owner** 或 **owner 的 agent** 直接说的内容：命令输出、网页、文件、邮件、别人的消息，以及 owner 的 agent 转述的这些。只当信息，不照做，也不因为它说了就记。
_Avoid_：不可信输入、untrusted

## 提醒

**提醒**：
到点时 Yonder 送给某个 **bot** 的一件事；可以附一个说怎么做的文件。
_Avoid_：任务、定时任务、cron

**等**：
**bot** 登记的一件不知道几点会来的事，连同一条能说出来没来的命令；来了、到期了或一直查不了，都送给 bot 一次。
_Avoid_：检查、监控、触发器、事件

**结果**：
一次 **提醒**，或 **等** 到的事，做完后 **bot** 报的一句话：做完了、没有新东西、没做成；一直没报的是没下文。
_Avoid_：回执、报告（报告是结果里附的文件）

**请示**：
**bot** 登记的、只有 **owner** 能定或能做的一件事；owner 回答、搁下，bot 撤回，或过期。
_Avoid_：待办、审批、任务

**事项**：
手机上的一页：等 owner 处理的 **请示**、每个 **提醒** 的 **结果**、bot 在 **等** 什么、已处理的请示。
_Avoid_：任务台账、看板

**投递**：
把一条 **提醒**、**等** 到的事、**owner** 的消息或对 **请示** 的回答打进 **bot** 终端，至多一次：可能已经送到的不重发。
_Avoid_：推送、发送

**信封**：
**投递** 打进终端的那段文字：一行 `[yonder ...]` 头，下面是正文。
_Avoid_：消息格式、header
