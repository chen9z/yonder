const THREE = require("three");
const { createCanvas, loadImage } = require("@napi-rs/canvas");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const fs = require("node:fs");
const W = 1920,
  H = 1080,
  fps = 24;
const canvas = createCanvas(W, H),
  c = canvas.getContext("2d");
const ivory = "#fff6e5",
  mint = "#97f8da",
  pale = "#b3d6cf",
  orange = "#ff7847",
  dark = "#00292a";
const { sin, cos, PI } = Math,
  tau = PI * 2;
const clamp = (x) => Math.max(0, Math.min(1, x));
const smooth = (x) => ((x = clamp(x)), x * x * (3 - 2 * x));
const ease = (x) => 1 - (1 - clamp(x)) ** 4;
const camera = new THREE.PerspectiveCamera(39, 16 / 9, 1, 9000);
camera.position.z = 1525;
camera.updateMatrixWorld();
const root = new THREE.Group(),
  v = new THREE.Vector3();
function pose(x, y, z, a, b, d) {
  root.position.set(x, y, z);
  root.rotation.set(a, b, d);
  root.updateMatrixWorld();
}
function point(x, y, z) {
  v.set(x, y, z).applyMatrix4(root.matrixWorld).project(camera);
  return [(1 + v.x) * 960, (1 - v.y) * 540];
}
function layer(alpha, draw) {
  if (alpha <= 0) return;
  c.save();
  c.globalAlpha *= clamp(alpha);
  draw();
  c.restore();
}
function label(
  s,
  x,
  y,
  size,
  color = ivory,
  align = "left",
  weight = 600,
  font = "Helvetica Neue",
) {
  c.fillStyle = color;
  c.textAlign = align;
  c.font = weight + " " + size + 'px "' + font + '", "Hiragino Sans GB"';
  c.fillText(s, x, y);
}
function mono(s, x, y, size, color = mint, align = "left") {
  label(s, x, y, size, color, align, 500, "Menlo");
}
function box(x, y, w, h, r, color, stroke, width = 2) {
  c.beginPath();
  c.roundRect(x, y, w, h, r);
  if (color) {
    c.fillStyle = color;
    c.fill();
  }
  if (stroke) {
    c.strokeStyle = stroke;
    c.lineWidth = width;
    c.stroke();
  }
}
function dot(x, y, r, color) {
  c.beginPath();
  c.arc(x, y, r, 0, tau);
  c.fillStyle = color;
  c.fill();
}
function glow(x, y, r, color) {
  const g = c.createRadialGradient(x, y, 0, x, y, r);
  g.addColorStop(0, color);
  g.addColorStop(1, color.slice(0, 7) + "00");
  c.fillStyle = g;
  c.fillRect(x - r, y - r, 2 * r, 2 * r);
}
function path(pts, color, w, fill) {
  c.beginPath();
  for (const p of pts) c.lineTo(...p);
  if (fill) {
    c.fillStyle = fill;
    c.fill();
  }
  if (w) {
    c.strokeStyle = color;
    c.lineWidth = w;
    c.stroke();
  }
}
function lamp(x, y, r) {
  glow(x, y, 6 * r, "#ff642875");
  dot(x, y, r, orange);
  dot(x - r * 0.24, y - r * 0.27, r * 0.32, "#ffe0ad");
}
function gradient(x, y, u, v, ...colors) {
  const g = c.createLinearGradient(x, y, u, v);
  colors.forEach((color, i) => g.addColorStop(i / (colors.length - 1), color));
  return g;
}
let icon;
function badge(x, y, size) {
  layer(1, () => {
    box(x - size / 2, y - size / 2, size, size, size * 0.24, dark);
    c.clip();
    c.drawImage(icon, x - size / 2, y - size / 2, size, size);
  });
}
function ocean(t, wide) {
  c.fillStyle = gradient(0, 0, 1300, 1080, "#001617", "#003233", "#001718");
  c.fillRect(0, 0, W, H);
  glow(1320 + 160 * cos(t), 400, 790, "#10897d46");
  pose(0, -335, -440, 0.21, 0.1 * sin(t * 0.5), 0.065 * cos(t * 0.5));
  for (let j = 0; j < 38; j++) {
    const z = j * 105 - 3120,
      pts = [];
    for (let k = -64; k <= 64; k++) {
      const x = k * 48;
      const y =
        130 * sin(0.0025 * x + 0.002 * z + t) +
        52 * cos(x * 0.004 - z * 0.003 - t * 0.8) +
        80 * sin(0.001 * x + t * 0.5);
      pts.push(point(x, y, z));
    }
    layer((wide ? 0.43 : 0.19) * (0.4 + (0.6 * j) / 38), () => {
      path(pts, "#4ee0c5", 1);
      c.fillStyle = mint;
      for (const [x, y] of pts) c.fillRect(x, y, 2, 2);
      if (j % 9 === 0) {
        const k = Math.floor((t * 11 + j * 15) % 126);
        lamp(...pts[k], 5);
      }
    });
  }
  glow(500, 490, 840, "#001b1bf2");
}
function copy(i, u, title, sub, desc) {
  const enter = ease(u / 0.75);
  layer(enter, () => {
    c.translate(145, 410 + 55 * (1 - enter));
    mono("0" + i + "   /   " + title, 0, -62, 26, orange);
    label(sub, 0, 70, 82);
    layer(ease((u - 0.3) / 0.7), () =>
      label(desc, 2, 159, 36, pale, "left", 400),
    );
  });
}
function files(u) {
  const slide = ease(u / 1.1);
  pose(380, 0, -166 + u * 20, 0.48 + 0.09 * sin(u), -0.34 + 0.055 * u, -0.07);
  for (let j = 0; j < 3; j++) {
    const h = (j - 1) * (60 + 185 * slide) + 10 * sin(u * 2 + j);
    const corners = (dy) =>
      Array.from({ length: 5 }, (_, k) =>
        point(
          [-345, 345, 345, -345][k % 4],
          h + dy,
          [-186, -186, 186, 186][k % 4],
        ),
      );
    const top = corners(0),
      bot = corners(-42);
    for (const k of [1, 2, 3]) {
      path(
        [top[k], top[k + 1], bot[k + 1], bot[k], top[k]],
        "#52bba8",
        1,
        "#064442",
      );
    }
    path(
      top,
      mint,
      2,
      gradient(...top[0], ...top[2], "#2da68f", "#063838", "#0b5550"),
    );
    for (let n = -3; n <= 3; n++)
      path([point(n * 84, h, -185), point(n * 84, h, 185)], "#8fffdd28", 1);
    const [x, y] = point(-285, h, 113),
      [a, b] = point(285, h, 113);
    layer(1, () => {
      c.translate(x, y);
      c.rotate(Math.atan2(b - y, a - x));
      mono(["MEMORY.md", "USER.md", "SOUL.md"][j], 0, -12, 38, ivory);
    });
    lamp(...point(266, h, 30), 12);
  }
}
function clock(u) {
  pose(425, 47, -130 + 25 * u, -0.15, 0.75 - 0.13 * u, 0.08);
  const polar = (angle, r, z = 0) => point(sin(angle) * r, cos(angle) * r, z);
  const ring = (r, z) =>
    Array.from({ length: 181 }, (_, k) => polar((tau * k) / 180, r, z));
  for (let z = -54; z <= 0; z += 6) path(ring(316, z), "#42ab99", 2, "#003434");
  path(ring(304, 1), mint, 2, "#042827");
  for (let k = 0; k < 60; k++) {
    const a = (k * tau) / 60;
    path(
      [polar(a, k % 5 ? 266 : 244), polar(a, 282)],
      k % 5 ? "#518e86" : ivory,
      k % 5 ? 3 : 7,
    );
  }
  const p = smooth(u / 2.25);
  path(
    [
      polar(-2.1 + p * 0.53, 152, 10),
      point(0, 0, 10),
      polar(-tau * (1 - p), 219, 10),
    ],
    orange,
    13,
  );
  lamp(...point(0, 0, 20), 19);
  const q = ease((u - 2.14) / 0.6);
  layer(q, () => {
    c.translate(1030, 685 + 65 * (1 - q));
    box(0, 0, 660, 116, 32, ivory);
    mono("09:00", 40, 74, 37, dark);
    label("nova  ·  检查构建状态", 194, 73, 34, dark);
  });
}
function bubble(x, y, w, s, own, q) {
  layer(q, () => {
    c.translate(x, y + 60 * (1 - q));
    box(0, 0, w, 98, 30, own ? mint : "#115451", own ? null : "#41847b");
    label(s, 32, 63, 34, own ? dark : ivory, "left", 500);
  });
}
function messages(u) {
  const q = ease(u / 0.8);
  layer(q, () => {
    c.translate(1010 + 120 * (1 - q), 263 + 12 * sin(u));
    badge(47, 43, 86);
    label("nova", 111, 60, 46);
    bubble(
      169,
      127,
      528,
      "@nova  今天的构建怎么样？",
      true,
      ease((u - 0.5) / 0.6),
    );
    bubble(
      0,
      261,
      517,
      "构建成功，全部测试通过。",
      false,
      ease((u - 1.8) / 0.55),
    );
    bubble(0, 384, 382, "要看看测试报告吗？", false, ease((u - 2.7) / 0.55));
  });
}
function phone(u) {
  pose(
    378,
    -4,
    -90 + u * 22,
    0.07 * sin(u),
    0.68 - 0.17 * u,
    -0.09 + 0.024 * u,
  );
  const outline = (z) =>
    Array.from({ length: 4 }, (_, k) =>
      Array.from({ length: 13 }, (_, i) => {
        const a = ((k + i / 12) * PI) / 2;
        return point(
          (k === 0 || k === 3 ? 144 : -144) + 57 * cos(a),
          (k < 2 ? 367 : -367) + 57 * sin(a),
          z,
        );
      }),
    ).flat();
  for (let z = -32; z <= 0; z += 4)
    path(
      [...outline(z), outline(z)[0]],
      z === 0 ? ivory : "#73b7af",
      3,
      "#031315",
    );
  const [x, y] = point(0, 0, 2),
    [a, b] = point(180, 0, 2),
    [d, e] = point(0, -400, 2);
  layer(1, () => {
    c.transform(
      (a - x) / 180,
      (b - y) / 180,
      (d - x) / 400,
      (e - y) / 400,
      x,
      y,
    );
    box(-187, -404, 374, 808, 49, dark);
    dot(0, -381, 9, "#010808");
    badge(-124, -311, 62);
    label("Yonder", -78, -298, 36);
    mono("nova  /  terminal", -149, -215, 24);
    box(-166, -176, 332, 464, 19, "#00181a");
    const lines = [
      "$ git status",
      "On branch main",
      "working tree clean",
      "",
      "$ cargo test",
      "running 24 tests",
      "24 passed; 0 failed",
      "$ ",
    ];
    lines.forEach((s, j) =>
      layer(ease((u - 0.5 - j * 0.35) / 0.32), () =>
        mono(s, -142, -119 + j * 46, 22, j === 6 ? mint : ivory),
      ),
    );
    if (u > 3 && sin(u * 9) > 0) box(-112, 185, 13, 22, 1, orange);
    box(-68, 371, 136, 6, 3, ivory);
  });
}
function frame(t) {
  const i = Math.floor(t / 5),
    u = t % 5;
  c.lineCap = "round";
  c.lineJoin = "round";
  ocean(t, !i || i === 5);
  layer(
    smooth((5 - u) / 0.42) * (i > 0 && i < 5 ? smooth(u / 0.25) : 1),
    () => {
      if (!i || i === 5) {
        const p = ease(u / 1.1);
        layer(p, () => {
          c.translate(960, 487 + 50 * (1 - p));
          c.scale(0.92 + 0.08 * p + 0.008 * u, 0.92 + 0.08 * p + 0.008 * u);
          glow(0, -140, 420, "#00988555");
          badge(0, -155, 216);
          label("Yonder", 0, 113, 178, ivory, "center", 700);
          layer(ease((u - 0.65) / 0.8), () =>
            label(
              i
                ? "电脑上运行，手机上接着用。"
                : "跑在自己电脑上的个人 Agent 底座",
              0,
              220,
              47,
              ivory,
              "center",
              500,
            ),
          );
        });
      } else {
        badge(171, 108, 67);
        label("Yonder", 221, 123, 39);
        const data = [
          ["MEMORY", "让它记住你的习惯", "每个 Agent 都有自己的角色和记忆。"],
          ["REMINDERS", "到点自动检查", "构建状态有变化时，再提醒你。"],
          ["MESSAGES", "在微信和飞书里聊", "在飞书群里，@ 谁就由谁回答。"],
          ["ANDROID", "把终端带出门", "用手机连回电脑，接着上次的进度。"],
        ];
        copy(i, u, ...data[i - 1]);
        const q = ease(u / 0.7);
        layer(q, () => {
          c.translate(80 * (1 - q), 0);
          [files, clock, messages, phone][i - 1](u);
        });
      }
    },
  );
}
function music(duration) {
  const rate = 48000,
    samples = new Float32Array(rate * duration);
  function note(t, midi, length, amp, type) {
    const f = 440 * 2 ** ((midi - 69) / 12);
    for (
      let k = 0;
      k < rate * length && k + Math.round(t * rate) < samples.length;
      k++
    ) {
      const s = k / rate,
        a = tau * f * s;
      const tone =
        type === "kick"
          ? sin(tau * (51 * s + 1.6 * (1 - Math.exp(-48 * s)))) *
            Math.exp(-17 * s)
          : type === "pad"
            ? (sin(a) + sin(a * 1.004) + 0.26 * sin(2 * a)) *
              sin((PI * s) / length) ** 2
            : type === "hat"
              ? sin(85231 * s + 21 * sin(6753 * s)) * Math.exp(-55 * s)
              : (sin(a + 1.2 * sin(2 * a) * Math.exp(-9 * s)) +
                  0.22 * sin(3 * a)) *
                Math.exp((-4 * s) / length) *
                Math.min(1, s * 130);
      samples[k + Math.round(t * rate)] +=
        amp * tone * clamp((length - s) * 30);
    }
  }
  for (let bar = 0; bar < duration / 2.5; bar++) {
    const t = bar * 2.5,
      chord = [
        [50, 57, 61, 66, 69],
        [45, 52, 59, 61, 64],
        [47, 54, 57, 62, 66],
        [43, 50, 57, 59, 62],
      ][bar === duration / 2.5 - 1 ? 0 : bar % 4];
    for (const m of chord) note(t, m, 3.6, 0.046, "pad");
    note(t, chord[0] - 12, 2.5, 0.23);
    for (let k = 0; k < 8; k++) {
      const beat = t + k * 0.3125;
      if (bar < duration / 2.5 - 1 && (!k || (bar > 1 && k === 4)))
        note(beat, 0, 0.42, 0.32, "kick");
      if (bar > 1 && bar < duration / 2.5 - 2 && k % 2)
        note(beat, 0, 0.15, 0.045, "hat");
      if ((bar < duration / 2.5 - 1 || !k) && [0, 3, 4, 6].includes(k)) {
        const m = chord[[3, 0, 0, 2, 4, 0, 1][k]] + (k === 6 ? 12 : 0);
        note(beat, m, 1.35, 0.14);
        note(beat + 0.469, m, 1.3, 0.045);
      }
    }
  }
  for (let k = 0; k < samples.length; k++)
    samples[k] *= clamp((samples.length - k) / 70000);
  return Buffer.from(samples.buffer);
}
async function render(draw, duration, output, times, preview) {
  icon = await loadImage(__dirname + "/../app/icon.png");
  if (process.argv.includes("--preview")) {
    const sheet = createCanvas(1440, 405 * Math.ceil(times.length / 2)),
      ctx = sheet.getContext("2d");
    for (let i = 0; i < times.length; i++) {
      draw(times[i]);
      ctx.drawImage(canvas, (i % 2) * 720, Math.floor(i / 2) * 405, 720, 405);
    }
    fs.writeFileSync(preview, sheet.toBuffer("image/jpeg", 95));
    return;
  }
  const ff = spawn(
    "ffmpeg",
    [
      "-loglevel",
      "error",
      "-y",
      "-f",
      "rawvideo",
      "-pix_fmt",
      "rgba",
      "-s",
      "1920x1080",
      "-r",
      String(fps),
      "-i",
      "pipe:0",
      "-f",
      "f32le",
      "-ar",
      "48000",
      "-ac",
      "1",
      "-i",
      "pipe:3",
      "-c:v",
      "libx264",
      "-preset",
      "veryfast",
      "-crf",
      "16",
      "-pix_fmt",
      "yuv420p",
      "-c:a",
      "aac",
      "-b:a",
      "160k",
      "-movflags",
      "+faststart",
      output,
    ],
    { stdio: ["pipe", "inherit", "inherit", "pipe"] },
  );
  ff.stdio[3].end(music(duration));
  for (let k = 0; k < fps * duration; k++) {
    draw(k / fps);
    if (!ff.stdin.write(Buffer.from(canvas.data())))
      await once(ff.stdin, "drain");
    if (k % 120 === 0) console.log(k / fps);
  }
  ff.stdin.end();
  process.exitCode = (await once(ff, "close"))[0];
}
if (require.main === module)
  render(
    frame,
    30,
    "Yonder.mp4",
    [3.6, 8.6, 13.6, 18.6, 23.6, 28.6],
    "preview.jpg",
  );
module.exports = {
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
};
