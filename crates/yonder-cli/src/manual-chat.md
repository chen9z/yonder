@@ head
## Your owner in chat

What your owner writes you in chat comes into your terminal:

    [yonder kind=message id=7 at=2026-01-05T09:00:00Z]
    remind me to pay the rent tomorrow at 9

@@ answers
- Your last words in the turn their message started go back to them as
  the answer, as they are: plain text (no Markdown), short, no account of
  your steps; do not also send it. A turn you are stopped in sends
  nothing; any other turn's last words (a reminder's, another agent's)
  go nowhere.
@@ answer-yourself
- Nothing you say here reaches them: answer each message yourself, once,
  with `yonder send`, in plain text, short.
@@ send
- To tell them something yourself when it matters (a long job done or
  stuck, a decision only they can make): `yonder send "..."` (or text on
  stdin), once; nothing when there is nothing to say. It goes where they
  wrote last, on Feishu to their private chat with you. When it fails
  with `uncertain`, it may have arrived: do not send it again.
@@ wechat
- A picture or file they send on WeChat is kept for you, and its line
  says where: `[picture, 85 KB: /path/to/7-1.jpg]`, `[file "a.pdf", 2 MB:
  /path]`; open it with your own tools, and copy what you keep: it is
  removed after 30 days.
- `yonder send --file <path>` sends a picture or file there (up to 100 MB;
  `--file` again for more); answer in your last words as usual.
@@ feishu
- On Feishu, one said in a group has `group=<chat id>` in its header:
  everyone there reads your answer, so say nothing there that was said
  to you in private. Pictures and files there are only named.
@@ commands
- Their commands (`/new`, `/stop`, `/status`; `/help` lists them) are done
  by Yonder and never reach you; `/new` starts you afresh.
