const {
  c,
  pose,
  point,
  layer,
  label,
  mono,
  box,
  dot,
  glow,
  path,
  gradient,
  badge,
  render,
  ease,
  smooth,
  clamp,
} = require("./film.cjs");
const black = "#111214",
  white = "#fafafa",
  teal = "#76e2c6",
  mint = "#7df6d1",
  orange = "#ff6737";
const { sin, cos, PI } = Math;
function center(s, x, y, size, color = white, weight = 700) {
  label(s, x, y, size, color, "center", weight);
}
function move(x, y, s, draw) {
  layer(1, () => {
    c.translate(x, y);
    c.scale(s, s);
    draw();
  });
}
function card(x, y, w, h, r, color = "#171b20") {
  layer(1, () => {
    c.shadowColor = "#00142c20";
    c.shadowBlur = 48;
    c.shadowOffsetY = 22;
    box(x, y, w, h, r, color);
  });
}
function heading(u, a, b, night = true) {
  const p = ease(u / 0.65);
  layer(p, () =>
    move(960, 0, 1, () => {
      center(a, 0, 161 + 65 * (1 - p), 94, night ? white : black);
      layer(ease((u - 0.5) / 0.6), () =>
        center(b, 0, 245, 41, night ? "#b5b6bc" : "#636568", 500),
      );
    }),
  );
}
function hero(u, end) {
  const p = ease(u / 1.48),
    q = ease((u - 0.65) / 1.1);
  move(960, 450 + 75 * (1 - q), 1 + 0.025 * u, () => {
    glow(0, -90, 500, end ? "#008d8338" : "#98bdb841");
    move(0, -112, 1 + 7 * (1 - p), () => {
      c.rotate(-0.21 * (1 - p));
      card(-123, -123, 246, 246, 58, "#00292a");
      badge(0, 0, 246);
    });
    layer(q, () => center("Yonder", 0, 178 + 60 * (1 - q), 190, white));
    layer(ease((u - 1.3) / 0.8), () =>
      center(
        end ? "你的电脑，你的 Agent。" : "跑在自己电脑上的个人 Agent 底座",
        0,
        292,
        51,
        white,
        500,
      ),
    );
  });
}
function orbit(u) {
  heading(
    u,
    "熟悉的工具，照常用。",
    "Herdr 运行各类 CLI，Yonder 为它们加上记忆和提醒。",
    true,
  );
  pose(0, -100, -290 + u * 45, 0.46, -0.1, 0.07);
  const at = (a) => point(665 * sin(a), 0, 460 * cos(a));
  for (let n = 0; n < 4; n++) {
    const pts = Array.from({ length: 171 }, (_, i) =>
      point(
        (665 + n * 14) * sin((i * PI) / 85),
        0,
        (460 + n * 12) * cos((i * PI) / 85),
      ),
    );
    path(pts, n ? "#25514d" : "#93d5c7", 1.8);
  }
  glow(960, 625, 350, "#22cda448");
  badge(960, 625, 190);
  const nodes = ["Codex", "pi", "Claude Code", "agy"].map((s, i) => {
    const a = (i * PI) / 2 + 0.26 + 0.21 * u;
    return { s, a, p: at(a) };
  });
  for (const { s, a, p } of nodes.sort((a, b) => a.p[1] - b.p[1])) {
    move(...p, 0.93 + 0.15 * cos(a), () => {
      const w = s.length * 24 + 110;
      box(
        -w / 2,
        -53,
        w,
        106,
        53,
        gradient(0, -53, 0, 53, "#353638", "#151617"),
        "#75777a",
      );
      center(s, 0, 15, 42, white, 600);
    });
  }
}
function memory(u) {
  heading(
    u,
    "偏好共享，记忆各自保留。",
    "角色、偏好和记忆都写在本地文件里，启动时读入。",
  );
  const rows = [
    ["SOUL.md", "你来定角色", "分派、核验、汇报"],
    ["USER.md", "Bot 与 Worker 共享", "先说结论，再给细节"],
    ["memory/", "每个 Bot 各自维护", "按主题保存项目经验"],
  ];
  rows.forEach(([file, caption, example], i) => {
    const p = ease((u - 0.4 - 0.34 * i) / 1.15);
    layer(p, () =>
      move(
        960 + (i - 1) * 536 * p,
        631 + 260 * (1 - p) + 8 * sin(u + i),
        0.96 + 0.04 * p,
        () => {
          c.rotate((i - 1) * 0.22 * (1 - p));
          card(-242, -243, 484, 486, 38, i === 1 ? "#00332f" : "#181c20");
          const ink = white;
          mono(file, -192, -146, 42, i === 1 ? mint : teal);
          label(caption, -192, -47, 39, ink);
          path(
            [
              [-192, 9],
              [192, 9],
            ],
            "#98999b55",
            2,
          );
          layer(ease((u - 1.6 - 0.5 * i) / 0.5), () => {
            label(example, -192, 95, 34, ink, "left", 400);
            box(-192, 151, 250, 11, 5, "#9babb74d");
            box(-192, 179, 176, 11, 5, "#9babb74d");
          });
        },
      ),
    );
  });
}
function steps(u) {
  heading(
    u,
    "步骤更新，提醒也跟着变。",
    "提醒到点时，Yonder 会读取最新的步骤文件，全文交给指定 Bot。",
  );
  const q = smooth((u - 1.6) / 0.75),
    p = smooth((u - 3.25) / 0.92);
  move(960, 640 - 89 * p, 1 - 0.07 * p, () => {
    card(-542, -248, 1084, 496, 42);
    mono("reminders/1.md", -453, -149, 39, teal);
    label("每日构建检查", -452, -53, 54, white);
    label("01    查看最新构建结果", -453, 45, 42, white, "left", 500);
    layer(1 - q, () => label("02    每天发送报告", -453, 137, 42, "#bdc4ca"));
    layer(q, () => {
      box(-470, 76, 940, 91, 22, "#073c37");
      label("02    只在状态变化时通知我", -453, 137, 42, teal);
    });
  });
  layer(p, () =>
    move(960, 883 + 70 * (1 - p), 1, () => {
      badge(-369, 0, 88);
      label("09:00   ·   nova 收到完整步骤", -289, 17, 47, white);
    }),
  );
}
function priority(u) {
  heading(
    u,
    "你先说，提醒等一等。",
    "消息和提醒分开投递，避免把后台任务的结果当成回复。",
    true,
  );
  const swap = smooth((u - 1.4) / 0.88),
    done = smooth((u - 4.25) / 0.72);
  const row = (y, title, state, active, alpha) => {
    layer(alpha, () =>
      move(
        960 + (active ? 1 : -1) * 480 * clamp(4 * sin(PI * swap)),
        y,
        1 - 0.26 * clamp(4 * sin(PI * swap)),
        () => {
          box(-584, -96, 1168, 192, 42, active ? "#073c37" : "#222326");
          dot(-496, 0, 17, active ? orange : "#7f8287");
          label(title, -439, 18, 48, white);
          label(state, 499, 14, 39, active ? teal : "#b4b7bd", "right", 500);
        },
      ),
    );
  };
  row(
    506 + 246 * (swap - smooth((u - 4.85) / 0.62)),
    "定时提醒  ·  检查构建",
    u > 5.35 ? "空闲后投递" : "等待中",
    u > 5.35,
    1,
  );
  row(
    752 - 246 * swap - 112 * done,
    "你的消息  ·  先看测试结果",
    swap > 0.65 ? "优先投递" : "刚收到",
    true,
    ease((u - 0.68) / 0.4) * (1 - done),
  );
}
function chat(u) {
  heading(
    u,
    "从哪里问，就回到哪里。",
    "同一个 Bot 可以连微信和飞书。在飞书群里，@ 谁就交给谁。",
  );
  ["个人微信", "飞书群聊"].forEach((s, i) => {
    const q = ease((u - i * 0.35) / 0.9);
    layer(q, () =>
      move(540 + 840 * i, 642 + 90 * (1 - q), 1, () => {
        card(-389, -271, 778, 542, 50);
        dot(-302, -184, 16, i ? "#3779ff" : "#17bd67");
        label(s, -258, -169, 42, white);
        path(
          [
            [-320, -118],
            [320, -118],
          ],
          "#36383b",
          2,
        );
        const line = (a, y, w, own, start) => {
          const p = ease((u - start) / 0.52);
          layer(p, () =>
            move(own ? 320 - w : -320, y + 39 * (1 - p), 1, () => {
              box(0, 0, w, 103, 36, own ? "#003b37" : "#303338");
              label(a, 31, 66, 36, white, "left", 500);
            }),
          );
        };
        line(
          i ? "@nova  测试结果呢？" : "构建怎么样？",
          -67,
          i ? 443 : 291,
          true,
          0.76 + i * 2.08,
        );
        line(
          i ? "nova   24 项测试全部通过。" : "nova   构建已恢复。",
          80,
          i ? 530 : 390,
          false,
          1.85 + i * 2.08,
        );
      }),
    );
  });
}
function phone(u) {
  const q = ease(u / 1.85);
  pose(
    412 * q,
    0,
    820 * (1 - q) - 77,
    0.06,
    -0.93 + 0.65 * q + 0.023 * u,
    -0.14 + 0.009 * u,
  );
  const outline = (z, w, h, r) =>
    Array.from({ length: 4 }, (_, k) =>
      Array.from({ length: 17 }, (_, i) => {
        const a = ((k + i / 16) * PI) / 2;
        return point(
          (k === 0 || k === 3 ? w - r : r - w) + r * cos(a),
          (k < 2 ? h - r : r - h) + r * sin(a),
          z,
        );
      }),
    ).flat();
  for (let z = -45; z <= 0; z += 1.5) {
    const edge = outline(z, 248, 492, 76);
    path(
      [...edge, edge[0]],
      "#0000001a",
      1,
      gradient(
        0,
        0,
        0,
        1080,
        "#353534",
        "#fffefa",
        "#868589",
        "#d7d6d1",
        "#696969",
        "#f0f0ef",
        "#484749",
      ),
    );
  }
  const rim = outline(1, 244, 487, 73);
  path([...rim, rim[0]], "#aaa9a5", 3, "#080809");
  const screen = outline(2, 229, 471, 64);
  path(screen, null, 0, "#101419");
  function on(y, draw) {
    const [x1, y1] = point(-210, y, 3),
      [x2, y2] = point(210, y, 3);
    layer(1, () => {
      c.translate((x1 + x2) / 2, (y1 + y2) / 2);
      c.rotate(Math.atan2(y2 - y1, x2 - x1));
      const s = Math.hypot(x2 - x1, y2 - y1) / 420;
      c.scale(s, s);
      draw();
    });
  }
  on(431, () => dot(0, 0, 13, "#030c11"));
  const terminal = smooth((u - 3.45) / 0.48) - smooth((u - 7.92) / 0.48);
  on(343, () => {
    badge(-164, 0, 62);
    label("nova", -118, 12, 37, white);
    for (const t of [3.4, 7.86]) {
      const s = clamp((u - t + 0.16) / 0.7);
      layer(sin(PI * s), () => {
        dot(150, 0, 24 + 44 * s, "#43ffca28");
        dot(150, 0, 11, mint);
      });
    }
    center(terminal > 0.5 ? "对话" : "终端", 150, 12, 32, mint);
  });
  on(278, () => box(-199, 0, 398, 2, 1, "#394049"));
  layer(1 - terminal, () => {
    on(179, () => {
      box(-119, -55, 314, 88, 27, "#104b42");
      label("验收进展怎么样？", -86, 2, 31, white);
    });
    on(46, () => label("nova", -183, 0, 31, mint));
    on(-18, () => label("24 项测试全部通过。", -183, 0, 32, white));
    layer(ease((u - 8.67) / 0.55), () => {
      on(-144, () => {
        box(-93, -55, 285, 84, 27, "#104b42");
        label("把证据发给我。", -59, 0, 31, white);
      });
      on(-263, () => label("nova", -183, 0, 31, mint));
      on(-332, () => label("已附上测试报告。", -183, 0, 32, white));
    });
  });
  layer(terminal, () => {
    [
      "nova  /  agy",
      "> 验收进展怎么样？",
      "Worker  验收报告",
      "cargo test",
      "24 passed; 0 failed",
      "> 24 项测试全部通过。",
    ].forEach((text, i) =>
      on(183 - i * 80, () =>
        mono(text, -186, 0, 28, i === 4 || !i ? mint : white),
      ),
    );
    if (sin(u * 8) > 0) on(-302, () => box(-185, 0, 15, 31, 2, mint));
  });
  on(-423, () => box(-79, 0, 158, 7, 3, "#9ca3ac"));
  const phases = [
    ["对话里，", "直接问。", "Android 通过 SSH 连回你的电脑。"],
    ["切到终端，", "看执行细节。", "点一下「终端」，查看同一会话的输出。"],
    ["切回对话，", "接着聊。", "不用重开会话，也不用重述任务。"],
  ];
  phases.forEach(([a, b, d], i) => {
    const q =
      ease((u - [0.72, 3.72, 8.18][i]) / 0.62) *
      (1 - smooth((u - [3.33, 7.78, 13][i]) / 0.38));
    layer(q, () =>
      move(148, 425 + 48 * (1 - q), 1, () => {
        label(a, 0, 0, 108, white);
        label(b, 0, 143, 108, mint);
        label(d, 0, 276, 42, "#b5bac3", "left", 500);
      }),
    );
  });
}
function pane(x, y, w, h, accent = false) {
  box(
    x,
    y,
    w,
    h,
    38,
    gradient(
      x,
      y,
      x + w,
      y + h,
      ...(accent ? ["#0c403a", "#082622"] : ["#202328", "#111419"]),
    ),
    accent ? "#206155" : "#35383e",
  );
}
function definition(u) {
  heading(
    u,
    "一个 Bot，从一个目录开始。",
    "主 Bot 理解请求、分派任务，核验后再向你汇报。",
  );
  const q = ease((u - 0.23) / 0.9);
  layer(q, () =>
    move(960, 629 + 100 * (1 - q), 1, () => {
      pane(-740, -276, 1480, 575);
      mono("bots/nova/", -653, -166, 49, mint);
      ["bot.toml", "SOUL.md", "memory/"].forEach((s, i) => {
        if (!i) box(-668, -99, 440, 92, 20, "#15413b");
        mono(s, -625, -38 + i * 110, 40, i ? "#b8bdc6" : white);
      });
      box(-158, -216, 2, 458, 1, "#3b4346");
      ['name = "nova"', 'harness = "agy"', "keep = true"].forEach((line, i) =>
        layer(ease((u - 0.9 - i * 0.48) / 0.54), () =>
          mono(line, -61, -128 + i * 93, 45, i === 2 ? mint : white),
        ),
      );
      layer(ease((u - 2.7) / 0.62), () =>
        label(
          "常驻运行，意外退出后自动尝试重启。",
          -61,
          192,
          38,
          "#c4c9cc",
          "left",
          500,
        ),
      );
    }),
  );
}
function team(u) {
  heading(
    u,
    "分工不同，各有专长。",
    "主 Bot 负责核验。谁来改代码、谁只读审查，都写在各自的角色定义里。",
  );
  const names = [
    ["构建", "pi", "按允许的范围改代码并自测"],
    ["审查", "Codex", "只读检查，指出问题"],
    ["验收", "Codex", "按既定标准验证，附上证据"],
  ];
  badge(960, 407, 146);
  names.forEach(([role, cli, task], i) => {
    const x = 960 + (i - 1) * 553,
      p = ease((u - 0.65 - i * 0.57) / 1.05);
    layer(p, () => {
      const route = Array.from({ length: 55 }, (_, k) => {
        const f = k / 54;
        return [960 + (x - 960) * smooth(f), 478 + 145 * f];
      });
      path(route, "#37776e", 3);
      const [a, b] = route[Math.floor(54 * p)];
      dot(a, b, 9, mint);
      move(x, 762 + 60 * (1 - p), 1, () => {
        pane(-258, -140, 516, 280);
        center(role + " Bot", 0, -45, 54);
        mono(cli, 0, 25, 36, mint, "center");
        center(task, 0, 92, 32, "#c2c6cd", 500);
      });
    });
  });
}
function signal(points, progress, color) {
  path(points, "#31504e", 3);
  if (progress <= 0 || progress >= 1) return;
  const index = Math.round((points.length - 1) * progress);
  path(points.slice(Math.max(0, index - 14), index + 1), color, 5);
  const [x, y] = points[index];
  glow(x, y, 59, color + "66");
  dot(x, y, 11, color);
}
function exchange(u) {
  heading(
    u,
    "Bot 之间，直接对话。",
    "通过 Herdr 互发消息，构建、审查和验收都有来有回。",
  );
  const rows = [
    ["构建 Bot", "审查 Bot", "修改已提交，请复核。"],
    ["审查 Bot", "构建 Bot", "已复核，建议补测断线重连。"],
    ["构建 Bot", "验收 Bot", "请验证断线后的消息投递。"],
    ["验收 Bot", "构建 Bot", "收到，我来跑回归测试。"],
  ];
  rows.forEach(([from, to, msg], i) => {
    const v = u - 0.34 - i * 1.34,
      p = ease(v / 0.49),
      reverse = i % 2;
    layer(p, () =>
      move(960, 391 + i * 158 + 33 * (1 - p), 1, () => {
        const color = reverse ? "#ff995e" : mint;
        [-1, 1].forEach((side) => {
          const sending = side === (reverse ? 1 : -1);
          pane(side * 620 - 150, -55, 300, 110, sending);
          center(sending ? from : to, side * 620, 16, 44, white);
        });
        const d = reverse ? -1 : 1;
        center(msg, 0, -5, 40, white, 500);
        signal(
          Array.from({ length: 121 }, (_, k) => [
            d * (-428 + (856 * k) / 120),
            34,
          ]),
          clamp((v - 0.1) / 0.99),
          color,
        );
        path(
          [
            [409 * d, 21],
            [430 * d, 34],
            [409 * d, 47],
          ],
          color,
          4,
        );
      }),
    );
  });
}
function parallel(u) {
  heading(
    u,
    "一个 Bot，三个 Worker 同时开工。",
    "验收 Bot 从同一份 worker.toml 启动三个实例，各跑一组测试。",
  );
  const tasks = [
    ["断线重连", 8, 4.92],
    ["消息投递", 10, 6.48],
    ["会话恢复", 6, 5.65],
  ];
  const received = tasks.filter(([, , t]) => u >= t + 1).length;
  const total = tasks.reduce(
    (n, [, count, t]) => n + (u >= t + 1 ? count : 0),
    0,
  );
  tasks.forEach(([task, count, finish], i) => {
    const y = 413 + 202 * i;
    const pts = Array.from({ length: 121 }, (_, k) => {
      const f = k / 120;
      return [655 + 438 * f, 615 + (y - 615) * smooth(f)];
    });
    const progress = clamp((u - 1.6) / (finish - 1.6));
    const returning = u >= finish;
    signal(
      returning ? pts.reverse() : pts,
      returning ? u - finish : u - 0.6,
      returning ? "#ff995e" : mint,
    );
    layer(ease((u - 0.18) / 0.52), () => {
      pane(1093, y - 83, 669, 166, returning);
      mono("Worker 0" + (i + 1), 1134, y - 11, 32, mint);
      label(task, 1393, y - 9, 38, white);
      label(
        returning ? count + " 项通过" : u < 1.6 ? "启动中" : "运行中",
        1720,
        y - 10,
        30,
        returning ? mint : "#c1c8cc",
        "right",
        500,
      );
      box(1136, y + 33, 580, 9, 4, "#374447");
      if (progress > 0) box(1136, y + 33, 580 * progress, 9, 4, mint);
    });
  });
  pane(124, 444, 531, 342, true);
  center("验收 Bot", 389, 547, 61);
  center("已收回 " + received + " / 3 份报告", 389, 637, 41, mint);
  center(
    received === 3 ? "合计 " + total + " 项通过" : "汇总测试证据",
    389,
    716,
    36,
    "#c1cdcd",
    500,
  );
  const q = smooth((u - 7.45) / 0.48);
  layer(1 - q, () =>
    center("测试在后台并行，Bot 还能继续和你对话。", 960, 986, 43, white, 500),
  );
  layer(q, () =>
    center("三份报告汇齐，验收 Bot 把结果发回构建 Bot。", 960, 986, 43, mint),
  );
}
function report(u) {
  heading(
    u,
    "Bot 汇总报告，决定记什么。",
    "同类 Worker 共享只读记忆。任务结束或遇阻时，向启动它的 Bot 汇报。",
  );
  [
    ["结果", "24 项测试全部通过"],
    ["证据", "cargo test  ·  24 passed"],
    ["风险", "尚未在真机上验证"],
    ["建议", "发布前补跑真机测试"],
  ].forEach(([a, b], i) => {
    const q = ease((u - 0.45 - i * 0.45) / 0.6);
    layer(q, () =>
      move(215 + 55 * (1 - q), 433 + i * 126, 1, () => {
        label(a, 0, 0, 39, mint);
        label(b, 144, 0, 42, white, "left", 500);
      }),
    );
  });
  const p = ease((u - 2.9) / 0.9);
  layer(p, () =>
    move(1390, 613 + 120 * (1 - p), 1, () => {
      pane(-340, -222, 680, 444, true);
      mono("Worth keeping", -270, -119, 45, mint);
      label("发布前要做真机验证。", -270, -12, 46, white);
      label("由 Bot 核实后写入", -270, 96, 37, "#b9cbc8");
      mono("memory/", -270, 163, 40, mint);
    }),
  );
}
function folder(u) {
  heading(
    u,
    "记忆，是一整个目录。",
    "启动时读入 MEMORY.md。需要细节时，沿着索引打开主题文件。",
  );
  const p = smooth((u - 0.78) / 1.12);
  move(960 - 393 * p, 617 - 212 * p, 1, () => {
    box(-268, -62, 121, 49, 14, "#358c7c");
    box(-268, -44, 536, 123, 25, "#0d443d", "#368779");
    mono("memory/", 0, 35, 61, mint, "center");
  });
  const names = ["MEMORY.md", "projects/", "procedures/", "machines/"];
  names.forEach((name, i) => {
    const q = ease((u - 1.57 - i * 0.27) / 0.55);
    layer(q, () => {
      const y = 559 + i * 99;
      path(
        [
          [365, 483],
          [365, y],
          [433, y],
        ],
        "#4e8079",
        3,
      );
      mono(name, 465, y + 14, 42, i === 2 ? mint : white);
    });
  });
  const r = ease((u - 2.5) / 0.7);
  layer(r, () =>
    move(1347 + 120 * (1 - r), 628, 1, () => {
      pane(-406, -267, 812, 558);
      mono("# Memory: nova", -339, -161, 44, white);
      mono("## Index", -339, -60, 42, mint);
      mono("[[procedures/release.md]]", -339, 24, 40, white);
      const a = ease((u - 4.18) / 0.67);
      layer(a, () => {
        box(-348, 88, 695, 137, 22, "#0b4038");
        label("发布检查", -309, 144, 34, mint);
        label("发布前，先在真机上验证。", -309, 198, 35, white);
      });
    }),
  );
}
const shots = [
  [5, hero],
  [5, orbit],
  [7.5, definition],
  [7.5, team],
  [7.5, exchange],
  [10, parallel],
  [7.5, report],
  [7.5, memory],
  [7.5, folder],
  [7.5, steps],
  [7.5, priority],
  [7.5, chat],
  [12.5, phone],
  [5, (u) => hero(u, true)],
];
function frame(t) {
  c.fillStyle = "#07080b";
  c.fillRect(0, 0, 1920, 1080);
  glow(960 + 180 * sin(t * 0.6), 710, 980, "#12353650");
  for (const [len, draw] of shots) {
    if (t < len) {
      layer(smooth((len - t) / 0.3) * smooth(t / 0.24), () => draw(t));
      return;
    }
    t -= len;
  }
}
render(
  frame,
  shots.reduce((n, [s]) => n + s, 0),
  "Yonder-Team.mp4",
  [
    3, 8, 15, 23, 31, 36, 38.9, 41, 48, 55, 63, 70, 75.5, 85.5, 89.8, 93, 97,
    103,
  ],
  "team.jpg",
);
