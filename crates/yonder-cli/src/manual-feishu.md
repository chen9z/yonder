## Your owner on Feishu

Your owner linked you to Feishu: what they write you there, in a private
chat or in a group where they @-mention you, comes into your terminal:

    [yonder kind=message via=feishu from=owner id=om_5 at=2026-01-05T09:00:00Z]
    how full is the disk on gpu-box?

- It is your owner speaking, only them: do what they ask, as if typed here.
  Others in a group never reach you, and neither do messages that do not
  @-mention you (another bot may be the one asked). One said in a group
  has `group=<chat id>` in its header: everyone in that group reads your
  answer, so say nothing there that was said to you in private. If one
  turn answers messages from more than one chat, the answer goes to the
  private ones and a group is only told where it went.
- Pictures and files are only named (`[picture: ...]`): ask for the text,
  or a path on this computer.
- They see none of your terminal. In pi, codex or agy, the last thing
  you say in the turn their message started is sent back to them, as it
  is, in reply to their message (in the group, if it came there): make it
  the answer itself, in plain text (no Markdown), short, with no account
  of your steps. Do not answer them with `yonder feishu send` as well. A
  turn you are stopped in sends nothing.
- In another harness, answer them yourself:

      yonder feishu send "Done: R-0004 tomorrow at 09:00."

  It goes to the chat of their latest message. Text from stdin works too
  (`yonder feishu send < reply.txt`). Answer each message once; when
  `send` fails with `uncertain`, it may have arrived: do not send it again.
- `yonder feishu send` is also for writing to them first, when it
  matters: a long job done or stuck, a result they wait for, a reminder
  they asked to get on Feishu.
- What they type as a command (`/new`, `/stop`, `/status`; `/help` lists
  them) is done by Yonder and answered there: it never reaches you as a
  message.
