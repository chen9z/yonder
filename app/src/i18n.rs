//! The app's words in the person's language. They are written in English
//! where they are said (`t!("…")`); Chinese is looked up here. The phone's
//! language picks, unless the settings say which.

use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::fmt::Display;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    System,
    English,
    Chinese,
}

/// The language the settings chose (kept with the other [`crate::prefs`]).
pub fn chosen() -> Signal<Language> {
    global::<Language>()
}

/// Whether the app speaks Chinese now. Read in a reactive scope, it
/// follows the setting and the system's language.
pub fn chinese() -> bool {
    match chosen().get() {
        Language::System => locale().as_str().starts_with("zh"),
        language => language == Language::Chinese,
    }
}

/// `en` in the app's language.
pub fn tr(en: &'static str) -> &'static str {
    if chinese() { zh(en).unwrap_or(en) } else { en }
}

/// Words made elsewhere (the engine's notes and questions, the commands'
/// descriptions) in the app's language, when they are known here.
pub fn tr_string(en: &str) -> String {
    chinese().then(|| zh_string(en)).flatten().unwrap_or_else(|| en.to_owned())
}

/// `en`'s Chinese: looked up, or made from a template's, with what filled
/// it (in Chinese too, if known).
fn zh_string(en: &str) -> Option<String> {
    zh(en).map(str::to_owned).or_else(|| {
        let (said, args) = TEMPLATES.iter().find_map(|t| Some((zh(t)?, filled(t, en)?)))?;
        Some(fill(said, &args.iter().map(|a| a as &dyn Display).collect::<Vec<_>>()))
    })
}

/// The engine's words made from a template, as it makes them.
const TEMPLATES: &[&str] = &[
    // A space closed: its name, its tabs, its terminals.
    "{} \u{2014} {}, {}",
    "{} tabs",
    "{} terminals",
    "{} needs you",
    "{} finished",
    "{} failed",
    "{} needs a core update; run hc machine update {}",
    "{} needs login; run hc machine login {}",
    "Commit failed: {}",
    "Cannot read this machine's layout: {}",
    "Herdr has no machine called {}. See hc machine ls; machines added with --temp stay out of Herdr.",
];

/// What filled `template`'s `{}`s to make `said`, if it was made from it.
fn filled(template: &str, said: &str) -> Option<Vec<String>> {
    let mut parts = template.split("{}");
    let mut rest = said.strip_prefix(parts.next()?)?;
    let mut args = Vec::new();
    for part in parts {
        let at = if part.is_empty() { rest.len() } else { rest.find(part)? };
        args.push(zh_string(&rest[..at]).unwrap_or_else(|| rest[..at].to_owned()));
        rest = &rest[at + part.len()..];
    }
    rest.is_empty().then_some(args)
}

/// A template's `{}`s filled in order.
pub fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut args = args.iter();
    let mut rest = template;
    while let Some(at) = rest.find("{}") {
        out.push_str(&rest[..at]);
        if let Some(arg) = args.next() {
            out.push_str(&arg.to_string());
        }
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

/// `t!("Spaces")`, `t!("Forget {}?", name)`: English as written, or what
/// the app's language says.
macro_rules! t {
    ($en:literal) => {
        $crate::i18n::tr($en)
    };
    ($en:literal, $($arg:expr),+ $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($en), &[$(&$arg as &dyn ::std::fmt::Display),+])
    };
}
pub(crate) use t;

/// The Chinese for the app's English.
fn zh(en: &str) -> Option<&'static str> {
    Some(match en {
        "Needs login" => "需要登录",
        "Needs update" => "需要更新",
        "Fold or unfold {}" => "折叠或展开 {}",
        "<1m" => "<1分钟",
        "{}m" => "{}分钟",
        "{}h" => "{}小时",
        "{}d" => "{}天",
        // The computers, and adding one.
        "COMPUTERS" => "电脑",
        "Add a computer" => "添加电脑",
        // A machine with no name to show.
        "Machine" => "机器",
        "Display name" => "显示名称",
        "Edit connection" => "编辑连接",
        "Nothing is called that" => "没有叫这个的",
        "Reading the files…" => "正在读文件…",
        "Go" => "前往",
        "Find anything…" => "查找…",
        "New conversation…" => "新对话…",
        "Next one waiting" => "下一个等你的",
        "Conversation or terminal" => "对话 / 终端",
        "Find in the conversation" => "在对话里找",
        "Left column" => "左栏",
        "Settings…" => "设置…",
        "Back" => "返回",
        "New conversation" => "新对话",
        "Do" => "操作",
        "Change" => "修改",
        "Terminals" => "终端",
        "Find a conversation, a task, anything…" => "找对话、任务、设置…",
        "New conversation with…" => "和谁开新对话",
        "In which project?" => "放在哪个项目？",
        "This Mac" => "这台 Mac",
        "Worker" => "worker",
        "Bot" => "bot",
        "The one before" => "上一处",
        "Press its number, or write your own answer below." => "按数字选，或在下面自己写。",
        "Test and save" => "测试并保存",
        "Leave blank to keep the current login." => "留空沿用当前登录凭据。",
        "Long-press a computer to edit, rename or forget it." => "长按电脑可编辑连接、重命名或移除。",
        "Enter a port from 1 to 65535." => "请输入 1 到 65535 之间的端口。",
        "This connection is already saved." => "此连接已保存。",
        "Connection not found." => "找不到此连接。",
        "Forget {}?" => "忘记 {}？",
        "Its key stays trusted nowhere else; adding it again asks for the password." => "它的主机密钥不再受信任；再次添加时需要输入密码。",
        "Forget" => "忘记",
        "Enter the computer and your user name on it." => "请填写电脑地址和你在它上面的用户名。",
        "Reaching the computer…" => "正在连接电脑…",
        "Trust {}?" => "信任 {}？",
        "{}\n{}\n\nCompare it with what the computer shows for\nssh-keygen -lf /etc/ssh/ssh_host_*_key.pub" => {
            "{}\n{}\n\n请与电脑上这条命令的输出比对：\nssh-keygen -lf /etc/ssh/ssh_host_*_key.pub"
        }
        "Trust" => "信任",
        "Logging in…" => "正在登录…",
        "Reach the computer running Herdr over SSH: its name or address on this network, or its Tailscale name." => {
            "通过 SSH 连接运行 Herdr 的电脑：填写它在局域网里的名字或地址，或者它的 Tailscale 名字。"
        }
        "Computer" => "电脑",
        "User" => "用户名",
        "Port" => "端口",
        "Session" => "会话",
        "Show the source" => "显示源码",
        "Show as it reads" => "显示排版后的样子",
        "No network." => "没有网络。",
        "{} isn't taking SSH connections." => "{} 不接受 SSH 连接。",
        "{} doesn't answer." => "{} 没有回应。",
        "Can't find {} on this network." => "在这个网络上找不到 {}。",
        "Can't reach {}." => "连不上 {}。",
        "Show the password" => "显示密码",
        "Show" => "显示",
        "Hide" => "隐藏",
        "{} didn't take the password kept for it." => "{} 不接受保存的密码。",
        "Enter the password" => "重新输入密码",
        "Password for {}" => "{} 的密码",
        "Wrong user name or password." => "用户名或密码不对。",
        "The computer didn't answer the login." => "电脑没有回应登录。",
        "The computer didn't answer in time" => "电脑太久没有回应",
        "The computer is still starting. Trying again…" => "电脑还在启动，正在重试…",
        "Type a branch name." => "输入一个分支名。",
        "Notes" => "提醒",
        "An agent" => "一个 agent",
        "It is gone" => "它不在了",
        "The agent this was about has stopped." => "这条通知说的 agent 已经停了。",
        "Important only" => "只提醒要紧的",
        "Getting the newest…" => "正在取最新的内容…",
        "Yonder on the computer is too old for this app: update it there." => "电脑上的 Yonder 太旧，请先更新它。",
        "Turned off in the system's settings" => "系统设置里关着",
        "All" => "全部",
        "Off" => "不弹出",
        "This computer's key was never trusted. Edit the connection to check it." => "这台电脑的主机密钥没有确认过。请编辑连接，重新核对。",
        "Git doesn't take that as a branch name." => "git 不接受这个分支名。",
        "Put some letters or digits in the branch name." => "分支名里要有字母或数字。",
        "Move {}" => "移动 {}",
        "A session is letters, digits and . _ - / only." => "会话名只能用字母、数字和 . _ - /。",
        "Optional: another herdr's HC_SESSION on that computer." => "可选：那台电脑上另一个 herdr 的 HC_SESSION。",
        "Password" => "密码",
        "Kept on this phone, sealed: nothing is left on the computer." => "加密保存在手机上，电脑上不留任何东西。",
        "Connect" => "连接",
        "Cancel" => "取消",

        // The line.
        "Connecting to {}…" => "正在连接 {}…",
        "No network. Reconnecting when it's back…" => "没有网络，恢复后自动重连…",
        "{} isn't taking SSH connections. Trying again…" => "{} 拒绝了 SSH 连接，正在重试…",
        "{} doesn't answer. Trying again…" => "{} 没有响应，正在重试…",
        "Can't find {} on this network. Trying again…" => "在当前网络找不到 {}，正在重试…",
        "Can't reach {}. Trying again…" => "连不上 {}，正在重试…",
        "Connection lost. Reconnecting…" => "连接断开，正在重连…",
        "Connected again." => "重新连上了。",
        "Not connected" => "未连接",

        // The workspace.
        "Spaces" => "空间",
        "Agents" => "Agents",
        "Pinned" => "已置顶",
        "Needs you" => "等你处理",
        "Done" => "完成",
        "Working" => "工作中",
        "Idle" => "空闲",
        "GENERAL" => "通用",
        "General" => "通用",
        "Workers" => "Workers",
        "The bot you talk to first is the first listed, and the app first opens on it: one for the phone, the Mac and the web page." => "首页对话的 bot 排在最上面，第一次打开 app 就是它。手机、Mac 和网页共用这一个。",
        "Nobody to talk to yet: bots, and the agents running in Herdr, show up here" => "还没有可以说话的：bot 和 Herdr 里在跑的 agent 会出现在这里",
        // The lead: the bot talked to first (its home tab).
        "Talk to first" => "首页对话",
        "None" => "无",
        // What waits for the person, and what came of things.
        "Tasks" => "任务",
        "Jobs" => "事项",
        "Scheduled" => "定时任务",
        "Scheduled, what was found" => "定时任务有结果",
        "Scheduled, not done" => "定时任务没做成",
        "Needs your word" => "等你定",
        "Nothing needs your word" => "没有等你定的事",
        "{} waits for you to choose" => "{} 停在一个选择上，等你选",
        "For you to look at" => "等你看",
        "{} · for you to look at" => "{} · 等你看",
        "Under way" => "在办",
        "Over" => "办完的",
        "The others" => "其他",
        "Not begun" => "没开始",
        "{} of {} done" => "办完 {}/{}",
        "Being done" => "在做",
        "Being looked at" => "在验收",
        "Finished" => "办完",
        "After {}" => "等 {}",
        ", " => "、",
        "Part of" => "属于",
        "Made a part" => "拆出来的一份",
        "All its parts are over" => "每一份都办完了",
        "Enlarge the picture" => "放大图片",
        "Nothing is scheduled" => "没有定时任务",
        "Tell a bot what to do and when, and it is listed here." => "跟 bot 说什么时候做什么，就会列在这里。",
        "No workers yet" => "还没有 worker",
        "One is made on the computer: yonder worker new." => "在电脑上用 yonder worker new 建一个。",
        "No bots yet" => "还没有 bot",
        "One is made on the computer: yonder bot new." => "在电脑上用 yonder bot new 建一个。",
        "Suggested" => "推荐",
        "{} to look at" => "{} 件等你看",
        "{} under way" => "{} 件在办",
        "Sent back {} times" => "退回改过 {} 次",
        "{} in all" => "共 {} 件",
        "Search" => "搜索",
        "Conversations" => "对话",
        "From WeChat" => "来自微信",
        "It has come" => "等到了",
        "It has not come" => "没等到",
        "Can't tell if it has come" => "看不出等到没有",
        "Put away, no answer" => "你收起了，没回答",
        "A job for it" => "交给它的事项",
        "Check failed" => "检查没过",
        "All its parts are done" => "几份都办完了",
        "Asked to hand it in" => "提醒它交活",
        "From another part" => "做另一份的带话",
        "Handed in, to look at" => "交上来了，要它验收",
        "To see how it goes" => "要它去看看",
        "Being put right" => "退回去在改",
        "Being checked" => "正在检查",
        "{} looks at it" => "{} 在看",
        "{} looked at it" => "{} 看过了",
        "Called off" => "不做了",
        "Nobody was at it" => "一直没人做，放下了",
        "Its check passed" => "检查通过",
        "Its check passed, though changed" => "检查通过（检查改过）",
        "Its check was changed" => "检查改过",
        "Its check failed" => "检查没过",
        "No check" => "没有检查",
        "Checked once handed in" => "交上来以后自动检查",
        "You never looked" => "你没看过",
        "You took it" => "你收下了",
        "It waits for an answer in its terminal" => "它停在终端里等回答",
        "It stopped at an error" => "它出错停下了",
        "It stopped without handing it in" => "它停下了，没有交",
        "Its session is gone" => "做它的会话没了",
        "No word for 12 hours" => "12 小时没有消息",
        "Nobody was given it" => "还没交给谁",
        "Its check failed three times in a row" => "检查连着三次没过",
        "You handed it over" => "你交出去",
        "Given to {}" => "交给 {}",
        "Told that it stopped without handing in" => "它停下了没交，提醒了它",
        "How it goes" => "进展",
        "You added" => "你补充",
        "Handed in" => "交上来",
        "Another check" => "换了检查",
        "Sent back" => "退回",
        "What came of it" => "结果",
        "Done when" => "怎么算做好",
        "Your words" => "你的原话",
        "What happened" => "经过",
        "Not right…" => "不对…",
        "Take it" => "收下",
        "What is not right?" => "哪里不对？",
        "In a line: it goes back with that" => "一句话就行，会带着它退回去改",
        "Not done" => "没办成",
        "Call it off" => "不做了",
        "Call it off?" => "不做了？",
        "Whoever is at it stops; what is changed stays as it is." => "做它的会停下，已经改了的保持原样。",
        "Call off" => "不做了",
        "Messages held up" => "消息积压",
        "Messages for {} are held up" => "发给 {} 的消息积压了",
        "What came for it has waited since {}" => "发给它的消息从 {} 等到现在",
        "It waits in its terminal for you to choose" => "它停在终端里，等你选",
        "In your own words…" => "自己写…",
        "Your answer" => "你的回答",
        "Never mind" => "不用管",
        "Open the file" => "打开文件",
        "Open chat" => "看对话",
        "Latest results" => "最新结果",
        "Watched for" => "在盯着",
        "Stops {}" => "{}不再等",
        "Can't tell since {}" => "从 {} 起查不了",
        "Once it comes: {}" => "等到了就：{}",
        "Every day" => "每天",
        "Every week" => "每周",
        "Every {}" => "每 {}",
        "Next {}" => "下次 {}",
        // A scheduled task or a worker, changed by hand.
        "WORKERS" => "worker",
        "BOTS" => "bot",
        "Restart it" => "重启",
        "Start it" => "启动",
        "Restarting…" => "正在重启…",
        "Goes on as it was till it is restarted" => "重启后生效",
        "At work: it can be restarted once it stops" => "正在干活，停下来才能重启",
        "Restart {}?" => "重启 {}？",
        "It goes on with this conversation." => "它会接着现在的对话。",
        "It begins a new conversation." => "它会从新对话开始，现在聊的不会接着。",
        "It is up again, as changed" => "起来了，改的已经生效",
        "Saved. Restart it to have it so" => "已保存，重启后生效",
        "it, or an agent it started, is at work" => "它或它带的 agent 正在干活",
        "Not restarted: {}" => "没重启成：{}",
        "Not going off any more" => "不再跑的",
        "Change it" => "修改",
        "Run it now" => "现在跑一次",
        "Begun" => "开始跑了",
        "What comes of it shows here once it is done" => "做完结果会出现在这里",
        "{} is still at it" => "{} 正在做，等它做完再跑",
        "Title" => "标题",
        "How to do it" => "做法",
        "Next {}, by the computer's clock" => "下次 {}（电脑时间）",
        "Not a time to come. Write 6h, daily@21:30, weekly:1@09:00 (1 is Monday) or 2030-01-31 09:00" => "看不懂，或者已经过去了。写法：6h、daily@21:30、weekly:1@09:00（1 是周一）、2030-01-31 09:00",
        "Save" => "保存",
        "Saving…" => "保存中…",
        "Saved, from its next time on" => "已保存，下次运行起生效",
        "Not saved: {}" => "没保存：{}",
        "Not saved: it was changed since you opened it, by a bot maybe" => "没保存：你打开之后它被改过（可能是 bot 改的）",
        "Drop mine" => "用现在的，丢掉我的",
        "Save mine over it" => "仍用我的",
        "Your changes from before aren't saved yet" => "上次改的还没保存",
        "Undo my changes" => "放弃修改",
        "Has a result" => "有结果",
        "Didn't work" => "没做成",
        "Waits for its bot" => "等 bot 空下来",
        "May not have arrived" => "可能没送到",
        "Given to its bot" => "已经交给 bot",
        "No result told yet" => "还没报结果",
        "Nothing new" => "没有新东西",
        "nothing new since" => "之后没有新东西",
        "Never said what came of it" => "没下文",
        "No result yet" => "还没有结果",
        "You put it away" => "你说不用管",
        "Taken back: {}" => "它撤回了：{}",
        "Nobody answered in 30 days" => "30 天没人回答，过期了",
        "Then: {}" => "后来：{}",
        "Told to it" => "已经告诉它",
        "Waits till it is free" => "等它空下来就告诉它",
        "You told it in the conversation" => "你在对话里告诉它的",
        // The bots.
        "Bots" => "Bots",
        "First" => "首页",
        "Change how it looks" => "换头像",
        "Shape" => "形状",
        "Shape {}" => "形状 {}",
        "Color" => "颜色",
        "Color {}" => "颜色 {}",
        "Not running" => "没在跑",
        "Forget {}" => "忘记 {}",
        "Started, it is a new session in the space it last ran in (else the one named after it); its SOUL.md and MEMORY.md go with it." => "起来后是一个新会话，开在它上次所在的空间里（没有就开在以它命名的空间里），SOUL.md 和 MEMORY.md 照样带上。",
        "Start it once on the computer (in Herdr, its space's +); after that it starts from here too." => "先在电脑上起它一次（Herdr 里它所在空间的 +），之后在这里也能起。",
        "Start {}" => "起 {}",
        "{} isn't running" => "{} 没在跑",
        // An agent as a conversation.
        "Message {}" => "给 {} 发消息",
        "Message {} · / commands" => "给 {} 发消息，/ 用命令",
        "Show the terminal" => "显示终端",
        "Show the conversation" => "显示对话",
        "Nothing said yet" => "还没说过话",
        "Its conversation shows here once it's sent a message." => "给它发一条消息，对话就会显示在这里。",
        "It is waiting for an answer in its terminal." => "它在终端里等你回答，先去终端处理。",
        "Not sent" => "没发出去",
        "Still open" => "没关掉",
        "Esc didn't close it: look at its terminal." => "按 Esc 没关掉，去终端里看看。",
        "Open in its terminal" => "它的终端里开着这个",
        "Something is open in its terminal, and Esc didn't close it." => "它的终端里开着别的界面，按 Esc 没关掉。",
        "This session, and what is left of its limits" => "这个会话和剩余额度",
        "What is left of its limits" => "剩余额度",
        "What fills its context" => "上下文里装了什么",
        "What runs beside it" => "后台在跑什么",
        "Have the changes looked over" => "审一遍改动",
        "Its skills" => "它的技能",
        "and {} more lines" => "还有 {} 行",
        "What it changed" => "改了什么",
        "Can't show it as a conversation" => "没法显示成对话",
        "Yonder isn't on the computer: the conversation is read there." => "电脑上没有 Yonder：对话要在电脑上读。",
        "Earlier context summed up" => "前面的内容已压缩",
        "Failed: {}" => "出错了：{}",
        "Stopped" => "已中断",
        "{} images" => "{} 张图片",
        "{} steps" => "{} 步",
        "1 step" => "1 步",
        "thought" => "想了想",
        "Thinking" => "思考",
        "Can't show it: {}" => "显示不了：{}",
        "Copy the step" => "复制这一步",
        "Show all" => "展开全部",
        "{} more lines" => "还有 {} 行",
        "{} files" => "{} 个文件",
        "Changed {}" => "改了 {}",
        "Your message before" => "我的上一条消息",
        "Your message after" => "我的下一条消息",
        "Model {}, change it" => "模型 {}，点按更换",
        "Quote it no more" => "去掉引用",
        "Take the picture out" => "去掉图片",
        "The table by itself" => "单独看表格",
        "Table" => "表格",
        "No picture: {}" => "图片不在：{}",
        "No such note" => "没有这篇笔记",
        "Quote in the conversation" => "引用到对话",
        "Quoted" => "已引用",
        "It is over the field." => "在输入框上方。",
        "1 tag" => "1 个标签",
        "{} tags" => "{} 个标签",
        "1 source" => "1 个来源",
        "{} sources" => "{} 个来源",
        "{} things said of it" => "{} 项信息",
        "Copy all of it" => "复制全文",
        "Copy what is shown" => "复制显示的部分",
        "Copy its path" => "复制路径",
        "This file" => "这个文件",
        "It's on the clipboard." => "已在剪贴板里。",
        "Contents" => "目录",
        "edited 1 file" => "改了 1 个文件",
        "edited {} files" => "改了 {} 个文件",
        "ran 1 command" => "跑了 1 条命令",
        "ran {} commands" => "跑了 {} 条命令",
        "read 1 file" => "看了 1 个文件",
        "read {} files" => "看了 {} 个文件",
        "searched once" => "搜了 1 次",
        "searched {} times" => "搜了 {} 次",
        "looked online once" => "上网查了 1 次",
        "looked online {} times" => "上网查了 {} 次",
        "used 1 agent" => "用了 1 个 agent",
        "used {} agents" => "用了 {} 个 agent",
        "{} files are named so" => "有 {} 个文件叫这个名字",
        "No longer among the tasks" => "任务里已经没有它了",
        "No such file on its computer" => "它所在的电脑上没有这个文件",
        "Can't look for it" => "没法去找它",
        "1 message" => "1 条消息",
        "{} messages" => "{} 条消息",
        "{} s" => "{} 秒",
        "{} min" => "{} 分钟",
        "{} h {} min" => "{} 小时 {} 分钟",
        "Working · {}" => "正在工作 · {}",
        "From {}" => "{} 发来",
        "Clear" => "清空",
        "{} tokens" => "{} tokens",
        "{} tokens in its context" => "上下文 {} tokens",
        "Working…" => "正在工作…",
        "Send a picture" => "发图片",
        "Picture not sent" => "图片没发出去",
        "Type an answer" => "输入回答",
        "Still working" => "还在工作",
        "It didn't stop yet; its terminal shows why." => "还没停下来，终端里能看到原因。",
        "Couldn't stop it" => "没能停下",
        "Show earlier messages" => "显示更早的消息",
        "New messages" => "有新消息",
        "Go to the newest" => "回到最新",
        "Your message" => "你的消息",
        "Write it again" => "放进输入框",
        "Edit" => "修改",
        "Editing your message" => "正在修改这条消息",
        "Cancel editing" => "取消修改",
        "Not changed" => "没改成",
        "That message isn't in the conversation any more." => "这条消息已经不在对话里了。",
        "Edit it once it's done, or stop it first." => "等它做完再改，或者先让它停下。",
        "Commands go in once it's done." => "等它做完再用命令。",
        "Going back to before it…" => "正在回到这条消息之前…",
        "Couldn't edit it" => "没能修改",
        "A moment" => "稍等",
        "It is still going back to before your message." => "还在回到那条消息之前，稍等再发。",
        "It is asking something" => "它在问你",
        "Answer it first, then edit." => "先回答它，再修改。",
        "It went back to before that message, but your words didn't go: send them again." => "已经回到那条消息之前，但新的话没发出去，再发一次就行。",
        "Something is open in its terminal; nothing changed." => "它的终端里开着别的东西，什么都没改。",
        "Its session tree didn't open." => "它的会话树没打开。",
        "Its tree didn't show only your messages." => "会话树没切到只看你的消息。",
        "That message isn't where it was in its tree; nothing changed." => "会话树里那条消息的位置对不上，什么都没改。",
        "It didn't go back." => "它没有退回去。",
        "It asked about a summary in a way not known." => "它问是否摘要的方式不认识。",
        "Its field didn't empty." => "它的输入框没清空。",
        "Named “{}”" => "会话改名为“{}”",
        "Model: {}" => "模型换成 {}",
        "Thinking: {}" => "思考强度：{}",
        "Sum up the context so far" => "压缩上下文",
        "Start a new session" => "开始新会话",
        "Name this session" => "给会话起名",
        "Change the model" => "换模型",
        "How hard it thinks" => "调整思考强度",
        "Go back to an earlier point" => "回到之前某一步",
        "A new session from an earlier message" => "从之前的消息分出新会话",
        "Copy this session" => "复制当前会话",
        "Open another session" => "打开另一个会话",
        "This session's details" => "查看会话信息",
        "Save the session as a file" => "把会话导出成文件",
        "Pi's settings" => "Pi 的设置",
        "Load extensions and skills again" => "重新加载扩展和技能",
        "The message is on the clipboard." => "消息已复制到剪贴板。",
        "Sending…" => "发送中…",
        "Queued: it reads it once this step is done" => "已排队，这一步做完它就会看到",
        "Sent" => "已发送",
        "What it was given and gave back is on the clipboard." => "输入和结果已复制到剪贴板。",
        "Space bar" => "空格",
        "Tab key" => "Tab 键",
        "{} is asking" => "{} 在问你",
        "Open the terminal" => "打开终端",
        "The keys go to its terminal; what you write below answers there too." => "按键直接发到它的终端；在下面写的字也会作为回答发过去。",
        "Yesterday {}" => "昨天 {}",
        "in {}" => "{}后",
        "Due" => "到点了",
        "When" => "什么时候",
        "{}/{} {}" => "{}月{}日 {}",
        "No agent status yet. Agents show up here when they report their status. Older versions and agents inside tmux may not." => "还没有 agent 状态。agent 报告状态后会出现在这里；旧版本和 tmux 里的 agent 可能不会报告。",
        "Fold or unfold its sub-agents" => "折叠或展开它的子 agent",
        "Spaces and agents" => "空间和 Agents",
        "New space on {}" => "在 {} 上新建空间",
        "New space there" => "在这台机器上新建空间",
        "Loading…" => "加载中…",
        "More" => "更多",
        "New space" => "新空间",
        "No spaces yet" => "还没有空间",
        "Loading spaces…" => "正在加载空间…",
        "Herdr's layout is unavailable here" => "这里无法使用 Herdr 的布局",
        "It shows on the desktop." => "它显示在桌面端。",
        "The {} pane" => "{} 面板",
        "Open" => "打开",
        "Put away" => "收起",
        "Put away tab" => "收起标签页",
        "{} put away" => "已收起 {} 个",
        "Worktrees…" => "工作树…",
        "{} more spaces" => "还有 {} 个空间",
        "{} of {}" => "{} / {}",
        "Previous file" => "上一个文件",
        "Next file" => "下一个文件",
        "open" => "已打开",
        "detached" => "游离",
        "Switch space" => "切换空间",
        "All spaces and agents" => "全部空间和 agent",
        "{} more" => "还有 {} 条",
        "Fewer" => "收起",
        "Cannot load the phone's key: {}" => "读不到手机的密钥：{}",
        "Rename" => "重命名",
        "Rename {}" => "重命名 {}",
        "More options" => "更多选项",
        "Close" => "关闭",
        "Not now" => "稍后",
        "Tab" => "标签页",
        "{} tabs" => "{} 个标签页",
        "{} ago" => "{}前",
        "1 tab" => "1 个标签页",
        "{} \u{2014} {}, {}" => "{} \u{2014} {}，{}",
        "{} terminals" => "{} 个终端",
        "New tab here" => "在这里新建标签页",
        "Add a machine…" => "添加机器…",

        // The more sheet.
        "Split right" => "向右分屏",
        "Split down" => "向下分屏",
        "Zoom" => "放大",
        "Pane size" => "窗格大小",
        "Unzoom" => "取消放大",
        "Files" => "文件",
        "Changes" => "改动",
        "Worktrees" => "工作树",
        "Rename tab" => "重命名标签页",
        "Settings" => "设置",
        "Close pane" => "关闭面板",
        "Close pane?" => "关闭面板？",
        "Close tab?" => "关闭标签页？",
        "{} is {}. Closing the tab ends it." => "{}：{}。关闭标签页会结束它。",
        "{} is {}. Closing the pane ends it." => "{}：{}。关闭面板会结束它。",

        // The terminal.
        "{} lines back" => "已回看 {} 行",
        "Back to the latest output" => "回到最新输出",
        "Ended" => "已结束",
        "Ended (exit {})" => "已结束（退出码 {}）",
        "Select text" => "选择文字",
        "Open {}" => "打开 {}",
        "Copy all" => "全部复制",
        "Copied" => "已复制",
        "Copy the reply" => "复制这段回复",
        "Quote the reply" => "引用这段回复",
        "Phrases" => "常用话",
        "Saved" => "已存",
        "It's in your phrases." => "已存进常用话。",
        "Save what's written" => "把输入框里的话存为常用",
        "Remove one…" => "删掉一句…",
        "Remove a phrase" => "删掉哪一句",
        "No phrases yet" => "还没有常用话",
        "Write one, then save it here; or hold a message of yours." => "先在输入框里写好，再点这里存下；或者长按你发过的消息。",
        "Save as a phrase" => "存为常用话",
        "You: {}" => "我：{}",
        "Unread" => "未读",
        "The reply is on the clipboard." => "回复已复制到剪贴板。",
        "{}, switch bot" => "{}，切换 bot",
        "Add it to ~/.ssh/authorized_keys on the computer." => "把它加到电脑的 ~/.ssh/authorized_keys 里。",
        "The terminal's text is on the clipboard." => "终端文字已复制到剪贴板。",
        "What the program copied is on the clipboard." => "程序复制的内容已放到剪贴板。",
        "Paste" => "粘贴",
        "Write a message" => "写消息",
        "Jump to a terminal" => "跳到终端",
        "A space, an agent, a folder…" => "空间、agent、目录…",
        "No terminal is called that" => "没有这样的终端",
        "helper" => "子 agent",
        "Type, paste or speak it" => "输入、粘贴，或用语音输入",
        "It goes in as one paste, then Enter." => "整段粘贴进去，再按回车。",
        "Key bar" => "按键栏",
        "Show the key bar" => "显示按键栏",
        "{} keys" => "{} 个键",
        "ON THE BAR" => "栏上的键",
        "MORE KEYS" => "更多按键",
        "YOUR OWN" => "自定义",
        "Words it types, like /compact" => "要输入的文字，如 /compact",
        "Add the key" => "添加这个键",
        "Then press Enter" => "输完按回车",
        "{}, then Enter" => "{}，然后回车",
        "As at first" => "恢复默认",
        "{} earlier" => "{} 前移",
        "{} later" => "{} 后移",
        "Take {} off" => "移除 {}",
        "Enter" => "回车",
        "Hide keyboard" => "收起键盘",
        "Left" => "左",
        "Down" => "下",
        "Up" => "上",
        "Right" => "右",
        "Pipe" => "竖线",
        "Tilde" => "波浪号",
        "Slash" => "斜杠",
        "Dash" => "减号",

        // Agents.
        "Pin to the top" => "置顶",
        "Unpin" => "取消置顶",
        "Stop it" => "停止",
        "Stop this agent?" => "停止这个 agent？",
        "It ends with its sub-agents." => "它和它的子 agent 都会结束。",
        "Stop" => "停止",
        "{}, sub-agent" => "{}，子 agent",
        "Keep" => "保留",
        "Go to" => "前往",
        "Send" => "发送",
        "blocked" => "等你处理",
        "working" => "工作中",
        "done" => "完成",
        "idle" => "空闲",

        // Commands and the new-menu.
        "New" => "新建",
        "Terminal" => "终端",
        "Conversation" => "对话",
        "New worktree…" => "新建工作树…",
        "Open worktree…" => "打开工作树…",
        "Remove worktree…" => "删除工作树…",
        "{} failed" => "{} 失败",
        "{} needs you" => "{} 等你处理",
        "{} finished" => "{} 完成了",
        "{} needs a core update; run hc machine update {}" => "{} 需要更新 core：运行 hc machine update {}",
        "{} needs login; run hc machine login {}" => "{} 需要登录：运行 hc machine login {}",
        "Commit failed: {}" => "提交失败：{}",
        "Cannot read this machine's layout: {}" => "读不了这台机器的布局：{}",
        "Herdr has no machine called {}. See hc machine ls; machines added with --temp stay out of Herdr." => "Herdr 里没有叫 {} 的机器。看看 hc machine ls；用 --temp 加的机器不在 Herdr 里。",
        "Sure?" => "确定吗？",
        "OK" => "好",

        // Settings.
        "TERMINAL" => "终端",
        "Font size" => "字号",
        "Goes once connected" => "连上后发出",
        "Goes once its question is answered" => "等它的问题答完再发",
        "Waiting to go" => "等着发出",
        "Take back" => "收回",
        "Your message to {}" => "给 {} 的消息",
        "It may have got there" => "可能已经送到",
        "It may have got there: no word of it came back." => "可能已经送到：没等到回音。",
        "No word of it came back: look before sending it again." => "没等到回音：看一眼再决定要不要重发。",
        "Not sent: it waited more than a day." => "没发出去：等了一天多。",
        "It asks something: answer it once connected." => "它在提问：连上后再回答。",
        "Not answered" => "没答上",
        "No answer" => "没有回答",
        "Skip" => "跳过",
        "Model" => "模型",
        "Find a model" => "找模型",
        "Choose a model" => "选模型",
        "Now" => "在用",
        "Lately" => "最近用过",
        "Switch" => "切换",
        "No thinking" => "不思考",
        "Minimal" => "最低",
        "Low" => "低",
        "Medium" => "中",
        "High" => "高",
        "Very high" => "很高",
        "Most" => "最高",
        "Asking for its models…" => "正在读它的模型…",
        "Its models can't be listed: {}" => "读不到它的模型：{}",
        "For this conversation only." => "只改这个对话。",
        "agy keeps it for new conversations too." => "agy 以后的新对话也会用它。",
        "Not changed: {}" => "没换成：{}",
        "It asks something: answer it first." => "它在提问，先回答它。",
        "Its terminal doesn't say that it changed: look there." => "终端上没看到换成了，去终端看看。",
        "Submit" => "提交",
        "Something else…" => "自己写…",
        "Your words don't show in its terminal, so Enter wasn't pressed: choose with the keys." => "它的终端里没出现你写的字，所以没按回车：用按键选。",
        "Its terminal shows something else now: look there." => "它的终端现在显示的是别的：去看一眼。",
        "Or write your own answer below." => "也可以在下面自己写。",
        "Quote the selected words" => "引用选中的文字",
        "Conversation text" => "对话文字",
        "Smaller conversation text" => "缩小对话文字",
        "Larger conversation text" => "放大对话文字",
        "{} pt" => "{} 磅",
        "Smaller text" => "缩小字号",
        "Larger text" => "放大字号",
        "Fit terminals to the phone" => "终端按手机尺寸排版",
        "Fitted, the terminal you look at takes the phone's rows and columns; else it keeps the desktop's size, drawn smaller." => "打开时，正在看的终端按手机的行列排版；关掉则保持电脑上的尺寸，缩小显示。",
        "Copy the public key" => "复制公钥",
        "On a computer, in ~/.ssh/authorized_keys, it logs the phone in without the password." => "放进电脑的 ~/.ssh/authorized_keys，手机就不用密码登录。",
        "Reorder spaces" => "调整顺序",
        "Show all {}" => "显示全部 {} 个",
        "Pin" => "置顶",
        "Pin or unpin" => "置顶或取消置顶",
        "Home folder" => "主目录",
        "COMPUTER" => "电脑",
        "Connecting…" => "正在连接…",
        "Leave this computer" => "断开这台电脑",
        "THIS PHONE'S KEY" => "这台手机的密钥",
        "Copy" => "复制",
        "ABOUT" => "关于",
        "Copy diagnostics" => "复制诊断信息",
        "Paste it where you tell what went wrong." => "报告问题时粘贴进去即可。",
        "Language" => "语言",
        "System" => "跟随系统",
        "Appearance" => "外观",
        "Light" => "浅色",
        "Dark" => "深色",

        // Files and changes.
        "Loading files…" => "正在加载文件…",
        "No files" => "没有文件",
        "Loading file…" => "正在加载文件…",
        "Empty file" => "空文件",
        "File list limited to {} entries per folder and {} total" => "文件列表最多显示每个文件夹 {} 项、共 {} 项",
        "Loading changes…" => "正在加载改动…",
        "No uncommitted changes" => "没有未提交的改动",
        "Showing the first {} changed files" => "只显示前 {} 个改动的文件",
        "Commit message" => "提交说明",
        "Commit" => "提交",
        "Committing…" => "正在提交…",
        "Loading diff…" => "正在加载 diff…",

        // Worktrees.
        "Worktrees of {}" => "{} 的工作树",
        "Reading worktrees…" => "正在读取工作树…",
        "filter worktrees" => "筛选工作树",
        "No worktree matches" => "没有匹配的工作树",
        "main checkout" => "主检出",
        "New worktree" => "新建工作树",
        "New worktree of {}" => "新建 {} 的工作树",
        "branch name" => "分支名",
        "Create" => "创建",
        "Creating worktree…" => "正在创建工作树…",
        "Remove worktree" => "删除工作树",
        "Remove worktree {}?" => "删除工作树 {}？",
        "Remove" => "删除",
        "Closes the space and deletes {}. The branch stays." => "会关闭这个空间并删除 {}，分支保留。",
        "\n\nIt has uncommitted changes: they will be lost." => "\n\n它有未提交的改动，会丢失。",
        "\n\nSubmodule {} has commits that aren't pushed anywhere: they will be lost." => "\n\n子模块 {} 有没推送到任何地方的提交，会丢失。",
        "There is more to lose now. Remove it anyway?" => "现在会丢失更多内容。仍然删除吗？",
        "It changed since this opened" => "打开之后它已经变了",
        "This is the repository's main checkout, not a worktree." => "这是仓库的主检出，不是工作树。",
        "Not in a git repository" => "不在 git 仓库里",
        "Not a git repository" => "不是 git 仓库",

        // Adding a machine.
        "Add a machine" => "添加机器",
        "Its terminals and spaces show here beside this computer's. The computer dials it over ssh, so it is reached as the computer reaches it." => {
            "它的终端和空间会和这台电脑的显示在一起。由电脑通过 ssh 连接它，所以电脑怎么连得到，这里就怎么连。"
        }
        "READING ~/.SSH/CONFIG…" => "正在读取 ~/.ssh/config…",
        "YOUR SSH CONFIG LISTS NO HOSTS" => "你的 ssh 配置里没有 host",
        "FROM YOUR SSH CONFIG" => "来自你的 ssh 配置",
        "OR TYPE HOW SSH REACHES IT" => "或者填写 ssh 连接它的方式",
        "Add" => "添加",
        "Added" => "已添加",
        "Add {}" => "添加 {}",
        "Add the machine typed" => "添加填写的机器",
        "also {}" => "也叫 {}",
        "{} is a Mac: allow its folders once" => "{} 是 Mac：需要授权一次文件夹访问",
        "macOS asks on its own screen before anything reads Desktop, Documents or Downloads, and waits. Give {} Full Disk Access there." => {
            "macOS 在读取桌面、文稿或下载文件夹前会在它自己的屏幕上询问并一直等待。请在那台 Mac 上给 {} 完全磁盘访问权限。"
        }
        "Open the setting there" => "在那台 Mac 上打开设置",
        "Open the setting" => "打开设置",

        // The engine's questions and notes.
        "Rename space" => "重命名空间",
        "Empty: named after its folder" => "留空：用文件夹名命名",
        "Empty: its number" => "留空：用它的编号",
        "Close space?" => "关闭空间？",
        "Layout unavailable" => "布局不可用",
        "Layout changed elsewhere" => "布局在别处改了",
        "The other screen's layout is shown." => "现在显示的是另一块屏幕的布局。",
        "This machine's layout is unavailable. Try again when it reconnects." => "这台机器的布局不可用，重连后再试。",
        "Terminal failed to start" => "终端启动失败",
        "Could not change terminal pane" => "无法更换终端所在的面板",
        "This terminal already has a pane change in progress." => "这个终端的面板正在更换中。",
        "A terminal's pane must stay on its own machine." => "终端的面板必须留在它自己的机器上。",
        "Cannot preview this diff (too large or unreadable)" => "无法预览这个 diff（太大或无法读取）",
        "Cannot preview this file (binary, too large, or unreadable)" => "无法预览这个文件（二进制、太大或无法读取）",
        "Binary file · no text diff" => "二进制文件 · 没有文本 diff",
        "Binary file changed" => "二进制文件有改动",
        "No text diff available" => "没有可显示的文本 diff",
        "Type a commit message." => "请填写提交说明。",
        "This file is no longer available" => "这个文件已经不在了",
        "Binary file · no text preview" => "二进制文件 · 无法预览文本",
        "Cannot list this folder" => "无法列出这个文件夹",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_fill_in_order() {
        assert_eq!(fill("{} is {}. Closing the pane ends it.", &[&"Codex", &"working"]), "Codex is working. Closing the pane ends it.");
        assert_eq!(fill("{}：{}。关闭面板会结束它。", &[&"Codex", &"工作中"]), "Codex：工作中。关闭面板会结束它。");
        assert_eq!(fill("no args", &[]), "no args");
    }

    #[test]
    fn words_made_from_a_template_have_theirs() {
        assert_eq!(zh_string("Codex needs you").as_deref(), Some("Codex 等你处理"));
        assert_eq!(zh_string("mini needs login; run hc machine login mini").as_deref(), Some("mini 需要登录：运行 hc machine login mini"));
        assert_eq!(zh_string("Commit failed: nothing to commit").as_deref(), Some("提交失败：nothing to commit"));
        assert_eq!(zh_string("Something else"), None);
        assert_eq!(zh_string("home \u{2014} 1 tab, 3 terminals").as_deref(), Some("home \u{2014} 1 个标签页，3 个终端"));
        for t in TEMPLATES {
            assert!(zh(t).is_some_and(|z| z.matches("{}").count() == t.matches("{}").count()), "{t}");
        }
    }

    /// Every `t!("…")` in the app's sources has its Chinese, with as many `{}`.

    #[test]
    fn every_word_said_has_its_chinese() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let mut missing = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with("i18n.rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            // `t!(` itself, not the end of `format!(`.
            for said in source.split("t!(\"").skip(1).zip(source.split("t!(\"")).filter(|(_, before)| !before.ends_with(|c: char| c.is_alphanumeric())).map(|(said, _)| said) {
                let Some(end) = said.find("\"") else { continue };
                let en = said[..end].replace("\\n", "\n");
                match zh(&en) {
                    Some(zh) if zh.matches("{}").count() == en.matches("{}").count() => {}
                    _ => missing.push(format!("{}: {en:?}", path.file_name().unwrap().to_string_lossy())),
                }
            }
        }
        assert!(missing.is_empty(), "no Chinese for:\n{}", missing.join("\n"));
    }

    /// What the palette shows of every command, and the engine's questions.
    #[test]
    fn the_engines_words_are_known() {
        for en in ["Close space?", "Rename tab", "Rename space", "Not a git repository"] {
            assert!(zh(en).is_some(), "{en}");
        }
    }
}
