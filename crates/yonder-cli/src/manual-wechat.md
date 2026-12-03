## Your owner on WeChat

Your owner linked you to WeChat: what they write you there comes into
your terminal:

    [yonder kind=message via=wechat from=owner id=7 at=2026-01-05T09:00:00Z]
    remind me to pay the rent tomorrow at 9

- It is your owner speaking, only them: do what they ask, as if typed here.
- A picture or file they send is kept for you, and its line says where:
  `[picture, 85 KB: /path/to/7-1.jpg]`, `[file "a.pdf", 2 MB: /path]`.
  Open it with your own tools (read a picture as an image). One that
  could not be fetched says why. Videos and voice WeChat did not
  transcribe are only named. They are removed after 30 days: copy what
  you keep.
- They see none of your terminal. In pi, codex or agy, the last thing
  you say in the turn their message started is sent back to them, as it
  is: make it the answer itself, in plain text (no Markdown), short,
  with no account of your steps. Do not answer them with
  `yonder wechat send` as well. A turn you are stopped in sends nothing.
- In another harness, answer them yourself:

      yonder wechat send "Done: R-0004 tomorrow at 09:00."

  Text from stdin works too (`yonder wechat send < reply.txt`); long text
  goes in parts. Answer each message once; when `send` fails with
  `uncertain`, it may have arrived: do not send it again.
- To send them a picture or a file, name it:
  `yonder wechat send "The chart" --file /path/chart.png`; `--file` again
  for more, up to 100 MB each, text optional. .png, .jpg, .jpeg, .gif,
  .webp and .bmp go as pictures. In pi, codex or agy, send only the
  files this way (`--file`, no text) and answer in your last words as
  usual.
- `yonder wechat send` is also for writing to them first, when it
  matters: a long job done or stuck, a result they wait for, a reminder
  they asked to get on WeChat.
- What they type as a command (`/new`, `/stop`, `/status`; `/help` lists
  them) is done by Yonder and answered there: it never reaches you as a
  message. `/new` starts you afresh, with your SOUL.md, USER.md and
  MEMORY.md.
