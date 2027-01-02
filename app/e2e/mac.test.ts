import { beforeAll, describe, expect, open, test } from "nsh/test";
import type { App } from "nsh/test";
// Run by mac.sh, which sets up what is talked to.
const OUT = "/tmp/yonder-e2e";
let app: App;
const all = () => app.texts().join("\n");
const until = (what: string, ok: () => boolean, timeout = 20000) =>
  app.waitUntil(ok, { timeout }).catch((e) => { throw new Error(`${what}: ${e}\n${all()}`); });
const field = () => app.value("id:talk") ?? "";
// The conversation in the middle, by the bar's name.
const at = (name: string) => until(`at ${name}`, () => { const t = app.texts(); return (t[t.indexOf("设置") + 1] ?? "").startsWith(name); });
const send = async (words: string) => { await app.type("id:talk", words); await app.keyboard.press("enter"); };
const go = async (key: string, name: string) => { await app.press(`id:${key}`); await at(name); };

describe("mac", () => {
  beforeAll(async () => {
    app = await open("..", { width: 1064, height: 820, locale: "zh-CN" });
    await app.waitFor("id:bot:nova", { timeout: 30000 });
    await app.waitFor("id:talk:t1", { timeout: 30000 });
  }, 60000);

  test("send and answer", async () => {
    await go("talk:t1", "one");
    await send("hello");
    await until("answered", () => all().includes("Done with hello"));
    expect(field()).toBe("");
  }, 60000);

  test("drafts are each conversation's", async () => {
    await app.type("id:talk", "draft of one");
    await go("bot:nova", "nova");
    await until("empty", () => field() === "");
    await app.type("id:talk", "for nova");
    await go("talk:t1", "one");
    await until("back", () => field() === "draft of one");
    await go("bot:nova", "nova");
    await until("nova's", () => field() === "for nova");
    await app.clear("id:talk");
    await go("talk:t1", "one");
    await app.clear("id:talk");
  }, 60000);

  test("a file by @, Return not sending", async () => {
    await app.type("id:talk", "see @main");
    await app.keyboard.press("enter");
    await until("path", () => field().includes("src/main.rs") || app.shows("id:file:src/main.rs"));
    if (!field().includes("src/main.rs")) await app.keyboard.press("enter");
    await until("path in", () => field() === "see src/main.rs ");
    expect(all()).not.toContain("Done with see");
    await app.clear("id:talk");
  }, 60000);

  test("a command by /", async () => {
    await app.type("id:talk", "/mod");
    await app.waitFor("id:cmd:model");
    await app.screenshot(`${OUT}/commands.png`);
    await app.keyboard.press("enter");
    await until("put in", () => field() === "/model ");
    await app.clear("id:talk");
  }, 60000);

  test("a bot's question by its number", async () => {
    await go("bot:nova", "nova");
    await send("pick");
    await app.wait(4000);
    await app.screenshot(`${OUT}/asked-nova.png`);
    await app.keyboard.press("2");
    await until("chosen", () => all().includes("You chose Banana"));
    await go("talk:t1", "one");
  }, 60000);

  test("a question by its number", async () => {
    await send("pick");
    await app.wait(4000);
    await app.screenshot(`${OUT}/asked-one.png`);
    await app.waitFor("id:options", { timeout: 20000 });
    await app.screenshot(`${OUT}/options.png`);
    await app.keyboard.press("2");
    await until("chosen", () => all().includes("You chose Banana"));
  }, 60000);

  test("several questions on one card", async () => {
    await send("survey");
    await app.waitFor("id:question:2", { timeout: 20000 });
    await app.press("id:option:2");
    await app.press("id:option:2:1");
    await app.press("id:option:2:3");
    await app.wait(400);
    await app.screenshot(`${OUT}/questions.png`);
    await app.press("id:questions-send");
    await until("answered", () => all().includes("Noted it all") && app.shows("id:answered"));
    await app.wait(400);
    await app.screenshot(`${OUT}/answered.png`);
  }, 60000);

  test("another model, over its button, by one press", async () => {
    await app.press("id:model");
    await app.waitFor("id:model:fake/model-y", { timeout: 20000 });
    await app.waitFor("id:level:high", { timeout: 20000 });
    await app.wait(400);
    await app.screenshot(`${OUT}/models.png`);
    // Beside it, it goes; nothing is changed.
    await app.keyboard.press("escape");
    await app.waitFor("id:models", { state: "gone" });
    expect(all()).toContain("model-x · 高");
    await app.press("id:model");
    await app.waitFor("id:model:fake/model-y");
    await app.wait(1500);
    await app.press("id:model:fake/model-y");
    await app.waitFor("id:models", { state: "gone", timeout: 5000 });
    await until("on it", () => all().includes("model-y · 高"));
  }, 60000);

  test("words selected, quoted by a press over them", async () => {
    const at = app.layout("text:Noted it all");
    // From beyond its end, in the middle of its row, to near its start.
    await app.drag("text:Noted it all", { x: 8 - at.width / 2, y: 0 });
    await app.waitFor("id:quote-part", { timeout: 5000 });
    await app.wait(300);
    await app.screenshot(`${OUT}/selected.png`);
    const press = app.layout("id:quote-part");
    const words = app.layout("text:Noted it all");
    // Over the words, not on them; the page stays where it was.
    expect(words.y).toBe(at.y);
    expect(press.y + press.height).toBeLessThanOrEqual(words.y + 1);
    await app.press("id:quote-part");
    await app.waitFor("id:quoted");
    await app.waitFor("id:quote-part", { state: "gone" });
    await app.screenshot(`${OUT}/quoted.png`);
    // And one writes on at once.
    await app.wait(300);
    await app.keyboard.press("k");
    await until("typed after it", () => field().endsWith("k"));
    await app.keyboard.press("backspace");
    await app.press("id:unquote");
    await app.waitFor("id:quoted", { state: "gone" });
  }, 60000);

  test("changed files, one line, beside; Escape", async () => {
    await send("edits");
    await until("what it did, and changed", () => app.shows("text:改了 2 个文件") && app.shows("text:Edited them") && app.shows("id:edited"));
    await app.press("id:edited");
    await app.waitFor("id:beside >> text:/three/");
    await app.screenshot(`${OUT}/edited.png`);
    await app.keyboard.press("escape");
    await app.waitFor("id:beside", { state: "gone" });
    expect(app.shows("id:conversation")).toBe(true);
  }, 60000);

  test("the terminal by its key, and typed into", async () => {
    await app.keyboard.press("mod+j");
    await app.waitFor("id:terminal", { timeout: 10000 });
    await app.wait(1500);
    await app.screenshot(`${OUT}/terminal.png`);
    await app.keyboard.press("mod+j");
    await app.waitFor("id:terminal", { state: "gone" });
  }, 60000);

  test("an ask answered over the field", async () => {
    await app.waitFor("id:inbox >> text:/今晚停掉/", { timeout: 20000 });
    await app.screenshot(`${OUT}/inbox.png`);
    await app.press("id:inbox >> text:…");
    await app.waitFor("id:inbox-sheet >> text:/今晚停掉/");
    await app.wait(400);
    await app.screenshot(`${OUT}/inbox-sheet.png`);
    // Escape puts it away, and not the page beside.
    await app.keyboard.press("escape");
    await app.waitFor("id:inbox-sheet", { state: "gone" });
    await app.keyboard.press("mod+shift+e");
    await app.waitFor("id:beside");
    await app.press("id:inbox >> text:…");
    await app.waitFor("id:inbox-sheet");
    await app.keyboard.press("escape");
    await app.waitFor("id:inbox-sheet", { state: "gone" });
    expect(app.shows("id:beside")).toBe(true);
    await app.press("id:beside-close");
    await app.press("id:inbox >> text:…");
    await app.waitFor("id:inbox-sheet");
    await app.press("id:inbox-sheet >> text:留着");
    await app.waitFor("id:inbox", { state: "gone", timeout: 20000 });
  }, 60000);

  test("settings, files, changes", async () => {
    await app.keyboard.press("mod+,");
    await app.waitFor("id:set-up >> text:首页对话");
    await app.screenshot(`${OUT}/settings.png`);
    await app.press("id:set:Scheduled");
    await app.wait(500);
    await app.screenshot(`${OUT}/scheduled.png`);
    // One of them, in the middle; Escape puts away only it.
    await app.press("id:task:R-0001");
    await app.waitFor("id:matter >> text:/gpu-box/");
    await app.wait(300);
    await app.screenshot(`${OUT}/task.png`);
    await app.keyboard.press("escape");
    await app.waitFor("id:matter", { state: "gone" });
    expect(app.shows("id:set-up")).toBe(true);
    await app.press("id:set:Bots");
    await app.press("id:defined:nova");
    await app.waitFor("id:soul", { timeout: 15000 });
    await app.screenshot(`${OUT}/bot.png`);
    // What it runs on, chosen: another program's too; away with the menu alone.
    await app.press("id:change-runs");
    await app.waitFor("id:model:fake/model-y", { timeout: 15000 });
    await app.wait(400);
    await app.screenshot(`${OUT}/runs.png`);
    await app.press("id:model:fake/model-y");
    await app.waitFor("id:level:high");
    await app.wait(300);
    await app.screenshot(`${OUT}/runs-level.png`);
    await app.press("id:level:high");
    await app.waitFor("id:change-runs >> text:/model-y/");
    await app.waitFor("id:change-says");
    await app.wait(300);
    await app.screenshot(`${OUT}/runs-chosen.png`);
    await app.keyboard.press("escape");
    await app.keyboard.press("escape");
    await app.waitFor("id:conversation");
    await app.keyboard.press("mod+shift+e");
    await app.waitFor("id:beside >> text:README.md", { timeout: 15000 });
    await app.press("id:beside >> text:README.md");
    await app.wait(1500);
    await app.screenshot(`${OUT}/file.png`);
    await app.press("id:beside-close");
    await app.keyboard.press("mod+shift+g");
    await app.wait(2500);
    await app.screenshot(`${OUT}/changes.png`);
    await app.press("id:beside-close");
    await app.waitFor("id:beside", { state: "gone" });
  }, 90000);

  test("a bot changed from its row", async () => {
    await go("talk:t1", "one");
    await app.rightClick("id:bot:nova");
    await app.chooseMenuItem("改它的设定");
    await app.waitFor("id:beside >> id:change-runs", { timeout: 15000 });
    await app.press("id:change-runs");
    await app.waitFor("id:model:fake/model-y", { timeout: 15000 });
    await app.wait(400);
    await app.screenshot(`${OUT}/runs-beside.png`);
    await app.press("id:program:codex");
    await app.waitFor("id:model:fake/model-y", { state: "gone" });
    await app.press("id:models-out");
    await app.waitFor("id:models", { state: "gone" });
    await app.press("id:beside-close");
    await app.waitFor("id:beside", { state: "gone" });
  }, 60000);

  test("find: typed, Return, and gone to it", async () => {
    for (let i = 0; i < 5; i++) {
      await go("talk:t1", "one");
      for (const key of ["mod+k", ..."nova", "enter"]) await app.keyboard.press(key);
      await at("nova");
    }
  }, 60000);

  test("left column away, and ⌘1", async () => {
    await app.keyboard.press("mod+b");
    await app.waitFor("id:home", { state: "gone" });
    await app.screenshot(`${OUT}/folded.png`);
    await app.keyboard.press("mod+b");
    await app.waitFor("id:home");
    await app.keyboard.press("mod+2");
    await app.keyboard.press("mod+1");
    await at("nova");
  }, 60000);

  test("left column pulled wider, what a press does, the other button", async () => {
    const wide = () => app.layout("id:home").width;
    const was = wide();
    await app.drag("id:left-edge", { x: 80, y: 0 });
    await until("wider", () => Math.abs(wide() - was - 80) < 4);
    await app.drag("id:left-edge", { x: -80, y: 0 });
    await until("as it was", () => Math.abs(wide() - was) < 4);
    await app.hover("label:文件");
    await app.waitFor("text:⇧⌘E");
    await app.screenshot(`${OUT}/tip.png`);
    await go("talk:t1", "one");
    await app.rightClick("text:hello >> nth=0");
    await app.wait(300);
    await app.chooseMenuItem("放进输入框");
    await until("in the field", () => field() === "hello");
    await app.clear("id:talk");
  }, 60000);

  test("a picture pasted", async () => {
    await go("talk:t1", "one");
    await app.paste("id:talk", { files: [`${OUT}/icon.png`] });
    await app.type("id:talk", "look");
    await app.waitFor("id:attached", { timeout: 20000 });
    await app.wait(500);
    expect(field()).toBe("look");
    await app.screenshot(`${OUT}/pasted.png`);
    await app.press("id:detach");
    await app.waitFor("id:attached", { state: "gone" });
    await app.clear("id:talk");
  }, 60000);

  test("a step opened in place, a note read beside", async () => {
    await app.press("text:跑了 1 条命令 >> nth=0");
    await app.waitFor("id:step-result", { timeout: 20000 });
    await app.wait(500);
    await app.screenshot(`${OUT}/step.png`);
    await send("note");
    await until("the note", () => all().includes("the note"));
    await app.press("text:the note");
    await app.waitFor("id:front", { timeout: 20000 });
    await app.wait(1500);
    await app.screenshot(`${OUT}/note.png`);
    const at = app.layout("text:选丙。");
    await app.drag("text:选丙。", { x: 4 - at.width / 2, y: 0 });
    await app.waitFor("id:quote-file", { timeout: 5000 });
    await app.wait(300);
    await app.screenshot(`${OUT}/note-selected.png`);
    await app.press("id:quote-file");
    await app.waitFor("id:quoted");
    await app.press("id:unquote");
    await app.waitFor("id:quoted", { state: "gone" });
    await app.press("id:beside-close");
    await app.waitFor("id:beside", { state: "gone" });
  }, 90000);

  test("at work, its steps", async () => {
    await send("digs");
    await until("its last step", () => all().includes("daemon.rs"));
    await app.wait(3000);
    await app.screenshot(`${OUT}/at-work.png`);
    expect(all()).not.toContain("left over by a tool");
    await until("what it found", () => all().includes("It starts in"));
  }, 90000);

  test("switching is quick", async () => {
    const took: number[] = [];
    for (let i = 0; i < 6; i++) for (const [key, name] of [["bot:nova", "nova"], ["talk:t1", "one"]]) {
      const from = performance.now(); await go(key, name); took.push(Math.round(performance.now() - from));
    }
    console.log("switching, ms:", JSON.stringify(took));
  }, 60000);

  test("find in the conversation, and a new one", async () => {
    await go("talk:t1", "one");
    await app.keyboard.press("mod+f");
    await app.waitFor("id:find-field");
    await app.type("id:find-field", "Banana");
    await until("one found", () => app.texts("id:find-count").join("").includes("3/3"));
    await app.press("id:find-next");
    await until("the first, around", () => app.texts("id:find-count").join("").includes("1/3"));
    await app.screenshot(`${OUT}/find.png`);
    await app.keyboard.press("escape");
    await app.waitFor("id:find-field", { state: "gone" });
    await app.keyboard.press("mod+n");
    await app.waitFor("id:palette-field");
    await app.wait(500);
    await app.screenshot(`${OUT}/new.png`);
    // No project there yet: not asked in which, and said at once that it starts.
    for (const key of ["p", "i", "enter"]) await app.keyboard.press(key);
    await app.waitFor("id:starting");
    await app.screenshot(`${OUT}/starting.png`);
    // Turned to once it is up: never as what can't be shown.
    let wrong = false;
    await until("there", () => { wrong ||= all().includes("没法显示成对话"); return !app.shows("id:starting"); });
    await at("Pi");
    await send("hello");
    await until("answered", () => { wrong ||= all().includes("没法显示成对话"); return all().includes("Done with hello"); });
    expect(wrong).toBe(false);
    await app.screenshot(`${OUT}/started.png`);
    await go("talk:t1", "one");
    // From a project's name: with whom, and nothing else.
    const before = app.texts().filter((t) => t === "Pi").length;
    await app.press("id:new-in:notes");
    await app.chooseMenuItem("Pi");
    await until("one more there", () => app.texts().filter((t) => t === "Pi").length > before);
    await app.waitFor("id:starting");
    await app.screenshot(`${OUT}/in-project.png`);
    // Another turned to meanwhile, it stays.
    await go("bot:nova", "nova");
    await app.waitFor("id:starting", { state: "gone" });
    await app.wait(500);
    await at("nova");
    await go("talk:t1", "one");
  }, 60000);

  test("dark, narrow", async () => {
    await app.setColorScheme("dark");
    await app.setViewport(760, 600);
    await app.keyboard.press("mod+shift+g");
    await app.wait(500);
    expect(app.shows("id:home")).toBe(false);
    await app.screenshot(`${OUT}/dark.png`);
    await app.press("label:左栏");
    await app.waitFor("id:home");
    // Over the conversation: the page beside stays.
    expect(app.shows("id:beside")).toBe(true);
    await app.screenshot(`${OUT}/lifted.png`);
    await app.press("id:talk:t1");
    await app.waitFor("id:home", { state: "gone" });
    expect(app.shows("id:beside")).toBe(true);
    await app.keyboard.press("mod+shift+g");
    await app.setViewport(1064, 820);
  }, 60000);

  test("closed, only hidden", async () => {
    await app.window("main").pressClose();
    await app.wait(500);
    expect(app.window("main").state().visible).toBe(false);
  }, 30000);
});
