/**
 * The app in a real browser.
 *
 * `ui.mjs` drives the same app in jsdom, which has no layout, no focus
 * rules, no pointer capture, no input methods and no fonts. This runs the
 * production build in a browser engine through Playwright and checks what
 * only an engine can show: that typing lands where the caret is, that a
 * drag stays where it was dropped, that pixels appear, that files come out.
 *
 *   pnpm --filter @graphicgene/web browser            (after pnpm build)
 *   ENGINE=firefox|webkit     another engine; Chromium by default
 *   ONLY=text,files           some groups alone
 *   SHOTS=/some/folder        keep a screenshot at each `shot()`
 *
 * Each group has a page of its own, so they run side by side.
 */
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateSync } from "node:zlib";
import playwright from "playwright";

const ENGINE = process.env.ENGINE ?? "chromium";
const ONLY = process.env.ONLY?.split(",");
const SHOTS = process.env.SHOTS;
const MOD = "Control";

// ---- The production build, served as Pages would --------------------------------

const DIST = fileURLToPath(new URL("../dist", import.meta.url));
const TYPES = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".wasm": "application/wasm",
  ".svg": "image/svg+xml",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
};
// "/" here, "/<repo>/" in CI's build for Pages: wherever the page looks for its files.
const BASE = /src="([^"]*\/)assets\//.exec(await readFile(join(DIST, "index.html"), "utf8"))[1];
const server = createServer(async (request, response) => {
  const path = normalize(new URL(request.url, "http://x").pathname.replace(BASE, "/"));
  try {
    const body = await readFile(join(DIST, path === "/" ? "index.html" : path));
    response.writeHead(200, { "content-type": TYPES[extname(path === "/" ? ".html" : path)] ?? "text/html" });
    response.end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const URL_ = `http://127.0.0.1:${server.address().port}${BASE}`;

// ---- One page and what a user does with it --------------------------------------

class Editor {
  constructor(name, context, page, log) {
    Object.assign(this, { name, context, page, log, problems: [] });
    page.on("console", (message) => {
      // Reading the canvas back is these checks' doing, not the app's.
      if (message.text().includes("willReadFrequently")) return;
      // Firefox says this about Playwright's own evaluate calls.
      if (message.text().includes("microtasks on this page was reordered")) return;
      if (["error", "warning"].includes(message.type())) this.problems.push(message.text());
    });
    page.on("pageerror", (error) => this.problems.push(String(error)));
  }

  check(ok, label) {
    this.log.push([!!ok, label]);
  }

  async open() {
    await this.page.goto(URL_);
    await this.page.waitForFunction(() => {
      const canvas = document.querySelector("canvas");
      return canvas && canvas.width > 300 && document.querySelector("[data-artboard]");
    });
    // At 100% artboard points are whole pixels, in every engine.
    // Pressed until it takes: the page may still be starting.
    for (let i = 0; i < 20; i++) {
      await this.key(`${MOD}+Digit0`);
      if ((await this.page.locator("[data-viewport]").getAttribute("data-view"))?.startsWith("1 ")) break;
      await this.page.waitForTimeout(100);
    }
    await this.page.waitForFunction(() => {
      const canvas = document.querySelector("canvas");
      return canvas.getContext("2d").getImageData(canvas.width >> 1, canvas.height >> 1, 1, 1).data[0] === 255;
    });
  }

  /** Two frames: whatever the last input changed has been drawn. */
  frames = () =>
    this.page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r()))));

  /** An artboard point, in page coordinates. */
  async at(x, y) {
    return this.page.evaluate(
      ([x, y]) => {
        const surface = document.querySelector("[data-viewport]");
        const box = surface.getBoundingClientRect();
        const [zoom, panX, panY] = surface.dataset.view.split(" ").map(Number);
        return [box.left + x * zoom + panX, box.top + y * zoom + panY];
      },
      [x, y],
    );
  }

  async click(x, y, options) {
    await this.page.mouse.click(...(await this.at(x, y)), options);
    await this.frames();
  }

  async doubleClick(x, y) {
    await this.page.mouse.dblclick(...(await this.at(x, y)));
    await this.frames();
  }

  async drag(from, to, { steps = 6, before, during, screen = false } = {}) {
    const [a, b] = screen ? [from, to] : [await this.at(...from), await this.at(...to)];
    await before?.();
    await this.page.mouse.move(...a);
    await this.page.mouse.down();
    await this.page.mouse.move(...b, { steps });
    await during?.();
    await this.page.mouse.up();
    await this.frames();
  }

  async key(...keys) {
    for (const key of keys) await this.page.keyboard.press(key);
    await this.frames();
  }

  button = (label) => this.page.getByRole("button", { name: label, exact: true });
  field = (label) => this.page.getByRole("textbox", { name: label, exact: true });
  menuItem = (label) => this.page.locator('[role^="menuitem"]').filter({ hasText: label }).first();

  async set(label, value) {
    const field = this.field(label);
    await field.fill(String(value));
    await field.press("Enter");
    await this.frames();
  }

  async value(label) {
    return this.field(label).inputValue();
  }

  async press(label) {
    await this.button(label).click();
    await this.frames();
  }

  async status() {
    return this.page.locator("footer").innerText();
  }

  layers = () => this.page.locator('aside[aria-label="Layers"] li').count();

  async download(act) {
    const [download] = await Promise.all([this.page.waitForEvent("download"), act()]);
    return { name: download.suggestedFilename(), data: await readFile(await download.path()) };
  }

  async doc() {
    const { data } = await this.download(() => this.button("Download project file").click());
    return JSON.parse(data.toString("utf8"));
  }

  async export(item) {
    await this.page.getByRole("button", { name: "Export", exact: true }).click();
    return this.download(() => this.menuItem(item).click());
  }

  /** The canvas's colour at an artboard point, as [r, g, b]. */
  async pixel(x, y) {
    return this.page.evaluate(
      ([x, y]) => {
        const surface = document.querySelector("[data-viewport]");
        const canvas = document.querySelector("canvas");
        const [zoom, panX, panY] = surface.dataset.view.split(" ").map(Number);
        const scale = canvas.width / surface.getBoundingClientRect().width;
        const at = [x * zoom + panX, y * zoom + panY].map((v) => Math.floor(v * scale));
        return [...canvas.getContext("2d").getImageData(...at, 1, 1).data].slice(0, 3);
      },
      [x, y],
    );
  }

  /** How many canvas pixels in an artboard rectangle are not white. */
  async ink(x0, y0, x1, y1) {
    return this.page.evaluate(
      ([x0, y0, x1, y1]) => {
        const surface = document.querySelector("[data-viewport]");
        const canvas = document.querySelector("canvas");
        const [zoom, panX, panY] = surface.dataset.view.split(" ").map(Number);
        const scale = canvas.width / surface.getBoundingClientRect().width;
        const [l, t, r, b] = [x0 * zoom + panX, y0 * zoom + panY, x1 * zoom + panX, y1 * zoom + panY].map((v) =>
          Math.round(v * scale),
        );
        const { data } = canvas.getContext("2d").getImageData(l, t, r - l, b - t);
        let count = 0;
        for (let i = 0; i < data.length; i += 4) if (data[i] + data[i + 1] + data[i + 2] < 720) count++;
        return count;
      },
      [x0, y0, x1, y1],
    );
  }

  /** The rightmost dark pixel in an artboard rectangle, in viewport pixels. */
  async inkRight(x0, y0, x1, y1) {
    return this.page.evaluate(
      ([x0, y0, x1, y1]) => {
        const surface = document.querySelector("[data-viewport]");
        const canvas = document.querySelector("canvas");
        const [zoom, panX, panY] = surface.dataset.view.split(" ").map(Number);
        const scale = canvas.width / surface.getBoundingClientRect().width;
        const [l, t, r, b] = [x0 * zoom + panX, y0 * zoom + panY, x1 * zoom + panX, y1 * zoom + panY].map((v) =>
          Math.round(v * scale),
        );
        const { data, width } = canvas.getContext("2d").getImageData(l, t, r - l, b - t);
        let right = 0;
        for (let i = 0; i < data.length; i += 4) if (data[i] < 128) right = Math.max(right, (i / 4) % width);
        return (l + right + 1) / scale;
      },
      [x0, y0, x1, y1],
    );
  }

  async shot(name) {
    if (SHOTS) await this.page.screenshot({ path: join(SHOTS, `${ENGINE}-${this.name}-${name}.png`) });
  }
}

const near = (a, b, by = 1) => Math.abs(Number(a) - Number(b)) <= by;
const like = (a, b, by = 6) => a.every((v, i) => Math.abs(v - b[i]) <= by);

/** A small PNG in one colour. */
function png(width, height, [r, g, b]) {
  const crcTable = Array.from({ length: 256 }, (_, n) => {
    for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1;
    return n >>> 0;
  });
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    let crc = 0xffffffff;
    for (const byte of body) crc = crcTable[(crc ^ byte) & 255] ^ (crc >>> 8);
    const out = Buffer.alloc(body.length + 8);
    out.writeUInt32BE(data.length, 0);
    body.copy(out, 4);
    out.writeUInt32BE((crc ^ 0xffffffff) >>> 0, body.length + 4);
    return out;
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 2, 0, 0, 0], 8);
  const row = Buffer.concat([Buffer.from([0]), Buffer.from(Array(width).fill([r, g, b]).flat())]);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(Buffer.concat(Array(height).fill(row)))),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}
const pngSize = (data) => [data.readUInt32BE(16), data.readUInt32BE(20)];

// ---- What is checked --------------------------------------------------------------

const GROUPS = {
  async start(e) {
    e.check(like(await e.pixel(10, 10), [255, 255, 255]), `the artboard is white on the canvas (${await e.pixel(10, 10)})`);
    await e.shot("empty-light");
    await e.page.getByRole("button", { name: /^Preferences/ }).click();
    await e.menuItem("Dark").click();
    await e.frames();
    e.check(await e.page.evaluate(() => document.documentElement.classList.contains("dark")), "the dark theme applies");
    const [zoomed] = [await e.pixel(-30, -30)];
    e.check(zoomed.every((v) => v < 100), `and the core paints the dark backdrop (${zoomed})`);
    await e.shot("empty-dark");
    // Every tool's button is inside the window and shows its tooltip.
    const dock = await e.page.getByRole("toolbar", { name: "Tools" }).boundingBox();
    const size = e.page.viewportSize();
    e.check(dock.x >= 0 && dock.x + dock.width <= size.width, "the tool dock fits the window");
    await e.button("Rectangle").hover();
    await e.page.getByRole("tooltip").waitFor();
    e.check((await e.page.getByRole("tooltip").innerText()).includes("R"), "a tool's tooltip names its key");
    await e.page.mouse.move(5, 5);
  },

  async narrow(e) {
    // What the canvas holds as each frame begins, while the window changes size.
    await e.page.evaluate(() => {
      window.blanks = 0;
      const look = () => {
        const canvas = document.querySelector("canvas");
        const [red] = canvas.getContext("2d").getImageData(canvas.width >> 1, canvas.height >> 1, 1, 1).data;
        if (red === 0) window.blanks++;
        requestAnimationFrame(look);
      };
      look();
    });
    for (const width of [1300, 1200, 1100, 1000, 900]) {
      await e.page.setViewportSize({ width, height: 600 });
      await e.page.waitForTimeout(80);
    }
    e.check((await e.page.evaluate(() => window.blanks)) === 0, "the canvas never goes blank while the window is resized");
    const stage = await e.page.locator("[data-viewport]").boundingBox();
    const dock = await e.page.getByRole("toolbar", { name: "Tools" }).boundingBox();
    e.check(
      dock.x >= stage.x - 1 && dock.x + dock.width <= stage.x + stage.width + 1,
      `at 900 px wide the dock stays between the panels (${Math.round(dock.x)}–${Math.round(dock.x + dock.width)} in ${Math.round(stage.x)}–${Math.round(stage.x + stage.width)})`,
    );
    e.check(
      await e.page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
      "and the page does not scroll sideways",
    );
    await e.shot("900");
  },

  async draw(e) {
    await e.key("r");
    await e.drag([100, 100], [300, 220]);
    e.check((await e.value("Width")) === "200" && (await e.value("Height")) === "120", `a rectangle is drawn to size (${await e.value("Width")} × ${await e.value("Height")})`);
    e.check(!like(await e.pixel(200, 160), [255, 255, 255]), "and is on the canvas");

    // The drags that sprang back (v0.9.1): move it, many times over.
    let stayed = true;
    for (let i = 0; i < 6; i++) {
      const [x, y] = [Number(await e.value("X")), Number(await e.value("Y"))];
      const [dx, dy] = i % 2 ? [-31, -23] : [31, 23];
      await e.drag([x + 40, y + 40], [x + 40 + dx, y + 40 + dy], {
        steps: 1 + i,
        before: () => e.page.keyboard.down("Control"),
        during: () => e.page.keyboard.up("Control"),
      });
      stayed &&= near(await e.value("X"), x + dx) && near(await e.value("Y"), y + dy);
    }
    e.check(stayed, "six drags in a row stay where they were dropped");

    await e.drag([200, 160], [260, 160]);
    // Released outside the window: the drag is kept, and the next press works.
    const x = Number(await e.value("X"));
    const [px, py] = await e.at(x + 50, 160);
    await e.page.mouse.move(px, py);
    await e.page.mouse.down();
    await e.page.mouse.move(px + 30, py, { steps: 3 });
    await e.page.mouse.move(px + 30, -50, { steps: 3 });
    await e.page.mouse.up();
    await e.frames();
    e.check(!near(await e.value("Y"), 100), "a drag released outside the window is kept");
    await e.key(`${MOD}+z`);

    // Handles: the bottom-right corner, then a turn from just outside it.
    await e.set("X", 100);
    await e.set("Y", 100);
    await e.drag([300, 220], [400, 280]);
    e.check(near(await e.value("Width"), 300) && near(await e.value("Height"), 180), "a corner handle scales it");
    await e.drag([411, 291], [330, 360]);
    e.check(Math.abs(Number(await e.value("Rotation"))) > 5, "a press just outside the corner turns it");
    await e.key(`${MOD}+z`);

    await e.set("Corner radius", 40);
    e.check(like(await e.pixel(103, 103), [255, 255, 255]), "a corner radius rounds the corner");

    // Alt pressed during the drag copies.
    const before = await e.layers();
    await e.drag([200, 180], [200, 420], {
      during: async () => {
        await e.page.keyboard.down("Alt");
        await e.frames();
      },
    });
    await e.page.keyboard.up("Alt");
    e.check((await e.layers()) === before + 1, "Alt pressed mid-drag moves a copy");
    await e.shot("shapes");
    // Nothing in the panel sticks out of it, and no label runs into its value.
    const panel = await e.page.evaluate(() => {
      const aside = document.querySelector('aside[aria-label="Properties"]');
      const right = aside.getBoundingClientRect().right;
      const out = [...aside.querySelectorAll("button, input")].filter((b) => b.getBoundingClientRect().right > right);
      const over = [...aside.querySelectorAll("input")].filter((input) => {
        const label = input.previousElementSibling;
        if (!label) return false;
        const range = document.createRange();
        range.selectNodeContents(label);
        return range.getBoundingClientRect().right > input.getBoundingClientRect().left + 0.5;
      });
      return [...out, ...over].map((b) => b.getAttribute("aria-label"));
    });
    e.check(panel.length === 0, `everything in the properties panel fits${panel.length ? `: ${panel}` : ""}`);

    await e.key(`${MOD}+a`, "Delete");
    for (const [tool, y] of [
      ["Polygon", 60],
      ["Star", 240],
    ]) {
      await e.press(tool);
      await e.drag([60, y], [200, y + 140]);
    }
    e.check((await e.value("Points")) === "5", "a star keeps its points");
    await e.key("\\");
    await e.drag([260, 60], [400, 200]);
    await e.key("n");
    await e.drag([260, 240], [420, 380], {
      steps: 12,
      during: () => e.page.mouse.move(700, 500, { steps: 8 }),
    });
    e.check((await e.layers()) === 4, "polygon, star, line and pencil each make a layer");
    await e.key("p");
    await e.click(480, 100);
    await e.drag([600, 100], [650, 160]);
    await e.click(600, 260);
    await e.click(480, 100);
    e.check((await e.layers()) === 5, "the pen draws and closes a path");
    await e.shot("tools");

    // Points: double-click edits, a drag moves one, a click away ends it (issue #1).
    await e.key("v");
    await e.key("Escape");
    await e.doubleClick(540, 180);
    e.check((await e.status()).includes("Drag points"), "a double-click edits the path's points");
    await e.click(740, 560);
    e.check(!(await e.status()).includes("Drag points"), "a click away from it ends point editing (issue #1)");
  },

  async gradient(e) {
    await e.key("r");
    await e.drag([100, 100], [400, 300]);
    await e.press("Linear gradient");
    const handles = e.page.getByTestId("gradient-handles").locator("circle");
    e.check((await handles.count()) === 2, "a gradient shows its two ends on the canvas");
    const start = await handles.first().boundingBox();
    const at = [start.x + start.width / 2, start.y + start.height / 2];
    const before = await e.value("Gradient angle");
    await e.drag(at, [at[0] + 60, at[1] + 90], { screen: true });
    e.check((await e.value("Gradient angle")) !== before, "dragging an end turns the gradient");
    await e.shot("gradient");
    // The picker: a drag in the square is one undo step.
    await e.press("Solid fill");
    await e.button("Fill colour").click();
    const square = e.page.locator('[role="slider"]').first();
    const box = await square.boundingBox();
    const hex = await e.value("Fill hex");
    await e.drag([box.x + 10, box.y + 10], [box.x + box.width - 20, box.y + 20], { screen: true });
    const after = await e.value("Fill hex");
    e.check(after !== hex, "a drag in the colour picker changes the fill");
    await e.shot("picker");
    const panel = await e.page.locator('[data-slot="popover-content"], [role="dialog"]').first().boundingBox();
    e.check(panel.x >= 0 && panel.y >= 0 && panel.y + panel.height <= 800, "the picker opens inside the window");
    await e.key("Escape");
    await e.key(`${MOD}+z`);
    e.check((await e.value("Fill hex")) === hex, "and is one undo step");
  },

  async text(e) {
    await e.key("t");
    await e.click(100, 100);
    e.check(await e.page.evaluate(() => document.activeElement?.tagName === "TEXTAREA"), "a click starts typing");
    await e.page.keyboard.type("Hello", { delay: 5 });
    await e.frames();
    await e.page.waitForTimeout(400);
    e.check((await e.ink(95, 95, 300, 160)) > 60, "what is typed is drawn");
    await e.key("Escape");
    e.check((await e.layers()) === 1, "Escape keeps the text as a layer");

    // Again and again: the typing that went nowhere (v0.9.1).
    let typed = 0;
    for (let i = 0; i < 5; i++) {
      await e.key("t");
      await e.click(100, 170 + i * 50);
      await e.page.keyboard.type(`line ${i}`);
      await e.click(700, 560);
      await e.key("v");
      typed += (await e.layers()) === i + 2 ? 1 : 0;
    }
    e.check(typed === 5, `five texts typed one after another all stay (${typed})`);

    // A box that wraps.
    await e.key("t");
    await e.drag([420, 100], [560, 200]);
    await e.page.keyboard.type("These words wrap inside the box");
    await e.frames();
    const [fieldHeight, line] = await e.page.evaluate(() => {
      const t = document.querySelector("textarea");
      return [t.scrollHeight, parseFloat(getComputedStyle(t).lineHeight)];
    });
    e.check(fieldHeight > line * 2, "a dragged box wraps what is typed");
    await e.key("Escape");
    await e.shot("text");

    // Chinese, by an input method.
    if (ENGINE === "chromium") {
      const cdp = await e.context.newCDPSession(e.page);
      await e.key("t");
      await e.click(420, 320);
      for (const text of ["ㄋ", "ㄋㄧ", "ㄋㄧˇ"]) {
        await cdp.send("Input.imeSetComposition", { text, selectionStart: text.length, selectionEnd: text.length });
      }
      await cdp.send("Input.insertText", { text: "你好，世界" });
      await e.frames();
      await e.page.waitForTimeout(900);
      e.check((await e.page.locator("textarea").inputValue()) === "你好，世界", "an input method's text lands whole");
      e.check((await e.ink(415, 315, 640, 370)) > 200, "and is drawn in Chinese");
      await e.shot("chinese");
      await e.key("Escape");
      await e.key("v");
      await e.key("Escape");
      // Single keys with Zhuyin on: the place, not the character.
      await e.page.evaluate(() =>
        document.body.dispatchEvent(
          new KeyboardEvent("keydown", { key: "ㄐ", code: "KeyR", bubbles: true, cancelable: true }),
        ),
      );
      await e.frames();
      e.check((await e.button("Rectangle").getAttribute("aria-pressed")) === "true", "tools change with Zhuyin on");
      await e.key("v");
    }
  },

  async styles(e) {
    // Mixed sizes: where is the caret?
    await e.key("t");
    await e.click(100, 200);
    await e.page.keyboard.type("AAAA BBBB");
    await e.page.waitForTimeout(400);
    await e.page.evaluate(() => document.querySelector("textarea").setSelectionRange(0, 4));
    await e.frames();
    const size = e.field("Font size");
    await size.fill("64");
    await size.press("Enter");
    await e.frames();
    const big = await e.ink(100, 150, 330, 300);
    e.check(big > 1500, "a size set on selected characters changes only them");
    await e.shot("mixed");
    const alive = await e.page.evaluate(() => !!document.querySelector("textarea"));
    e.check(alive, "and typing goes on after the panel was used");
    // No field can set two sizes on a line, so the page draws the caret.
    const typed = () => e.page.locator("textarea").inputValue();
    const caret = () => e.page.getByTestId("caret").evaluate((l) => ["x1", "y1", "x2", "y2"].map((k) => Number(l.getAttribute(k))));
    e.check((await e.page.getByTestId("text-selection").getAttribute("d")) !== "", "the selection shows on the glyphs");
    await e.page.locator("textarea").focus();
    await e.key("End");
    // The ink's right edge, from the canvas: where the caret has to be.
    const right = await e.inkRight(100, 150, 500, 300);
    const drift = Math.abs((await caret())[0] - right);
    e.check(drift < 6, `the caret stands at the end of the glyphs, beside another size (${drift.toFixed(1)} px off)`);
    await e.click(104, 230);
    await e.page.keyboard.type("Z");
    e.check((await typed()) === "ZAAAA BBBB", `a click puts the caret where it lands (${await typed()})`);
    await e.doubleClick(140, 230);
    await e.page.keyboard.type("Big");
    e.check((await typed()) === "Big BBBB", `a double-click takes the word (${await typed()})`);
    e.check((await e.ink(100, 190, 330, 300)) > 900, "what replaces it keeps its size");
    await e.drag([102, 230], [160, 230]);
    await e.page.keyboard.press("Backspace");
    e.check((await typed()).length < 8 && (await typed()).endsWith(" BBBB"), `a drag selects (${await typed()})`);
    if (ENGINE === "chromium") {
      const cdp = await e.context.newCDPSession(e.page);
      for (const text of ["ㄋ", "ㄋㄧ"]) {
        await cdp.send("Input.imeSetComposition", { text, selectionStart: text.length, selectionEnd: text.length });
      }
      await cdp.send("Input.insertText", { text: "你" });
      await e.frames();
      e.check((await typed()).includes("你"), "an input method types there too");
    }
    await e.shot("mixed-caret");
    await e.page.locator("textarea").focus();
    await e.key("Escape", "Escape", "v");
    await e.key(`${MOD}+a`, "Delete");

    // On a path.
    await e.key("o");
    await e.drag([420, 120], [640, 340]);
    await e.key("t");
    await e.click(100, 480);
    await e.page.keyboard.type("Around the circle");
    await e.key("Escape", "v");
    await e.key(`${MOD}+a`);
    await e.page.locator('aside[aria-label="Layers"] li').first().click({ button: "right" });
    await e.menuItem("Put text on path").click();
    await e.page.waitForTimeout(300);
    e.check((await e.layers()) === 1, "text goes onto the path, which goes");
    e.check((await e.ink(380, 80, 700, 400)) > 200, "and is drawn round it");
    await e.shot("on-path");
    await e.doubleClick(530, 118);
    await e.key("Home");
    const [x0, y0, x1, y1] = await caret();
    await e.key("ArrowRight", "ArrowRight", "ArrowRight", "ArrowRight", "ArrowRight", "ArrowRight");
    const later = await caret();
    e.check(Math.hypot(later[0] - x0, later[1] - y0) > 20, "the caret moves along the path");
    const lean = (c) => Math.atan2(c[3] - c[1], c[2] - c[0]);
    e.check(Math.abs(lean(later) - lean([x0, y0, x1, y1])) > 0.1, "and turns with it");
    await e.page.keyboard.type("!");
    e.check((await typed()) === "Around! the circle", `typing goes in there (${await typed()})`);
    await e.shot("on-path-caret");
    await e.key("Escape");

    // Tracking, then shapes.
    await e.key("v");
    await e.set("Tracking", 200);
    e.check((await e.value("Tracking")) === "200", "tracking is set from the panel");
    await e.key(`${MOD}+Shift+o`);
    const { document: made } = await e.doc();
    e.check((await e.layers()) === 17, `Create outlines leaves a group of glyphs (${await e.layers()} rows, ${Object.keys(made).length > 0})`);
    e.check((await e.ink(380, 80, 700, 400)) > 200, "drawn where the text was");
    await e.shot("outlined");
  },

  async clipboard(e) {
    if (ENGINE === "chromium") await e.context.grantPermissions(["clipboard-read", "clipboard-write"]);
    await e.key("r");
    await e.drag([100, 100], [200, 200]);
    await e.key(`${MOD}+c`, `${MOD}+v`);
    e.check((await e.layers()) === 2, "Ctrl+C and Ctrl+V copy a layer");
    await e.key(`${MOD}+x`);
    e.check((await e.layers()) === 1, "Ctrl+X takes it away");
    await e.key(`${MOD}+v`);
    e.check((await e.layers()) === 2, "and Ctrl+V brings it back");
    await e.click(150, 150, { button: "right" });
    await e.menuItem("Copy").click();
    await e.page.waitForTimeout(150);
    await e.click(600, 450, { button: "right" });
    // The release of a quick right-click near the bottom picks nothing.
    await e.page.waitForTimeout(400);
    await e.shot("menu");
    e.check((await e.layers()) === 2 && (await e.menuItem("Paste").count()) === 1, "a quick right-click only opens the menu");
    await e.menuItem("Paste").click();
    await e.page.waitForTimeout(250);
    e.check((await e.layers()) === 3, "the right-click menu copies and pastes");
    if (ENGINE === "chromium") {
      await e.page.evaluate(() =>
        navigator.clipboard.writeText(
          '<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"><circle cx="25" cy="25" r="20" fill="#f00"/></svg>',
        ),
      );
      await e.key(`${MOD}+v`);
      await e.page.waitForFunction(() => document.querySelector("footer").innerText.includes("Pasted the SVG"));
      e.check((await e.layers()) >= 4, "SVG markup on the clipboard pastes as layers");
    }
  },

  async files(e) {
    await e.key("r");
    await e.drag([100, 100], [300, 220]);
    await e.set("Fill hex", "ff0000");
    await e.page.locator('input[aria-label="Picture to place"]').setInputFiles({
      name: "blue.png",
      mimeType: "image/png",
      buffer: png(40, 40, [0, 0, 255]),
    });
    await e.page.waitForFunction(() => document.querySelector("footer").innerText.includes("Placed blue.png"));
    e.check(like(await e.pixel(400, 300), [0, 0, 255]), "a placed picture is drawn in the middle");
    e.check((await e.layers()) === 2, "as a layer");

    const svg = await e.export("SVG");
    const text = svg.data.toString();
    e.check(svg.name === "graphicgene.svg" && text.includes("<image") && /#ff0000|#f00/i.test(text), "SVG comes out with both");
    const image = await e.export("2×");
    e.check(image.name === "graphicgene@2x.png" && pngSize(image.data).join() === "1600,1200", "PNG at 2× is 1600 × 1200");
    const pdf = await e.export("PDF");
    e.check(pdf.data.subarray(0, 5).toString() === "%PDF-", "PDF comes out");
    await e.page.getByRole("button", { name: "Export", exact: true }).click();
    await e.menuItem("Selection only").click();
    const [alone] = await Promise.all([
      e.page.waitForEvent("download"),
      e.menuItem("1×").click(),
    ]);
    e.check(alone.suggestedFilename() === "graphicgene-selection.png", "the selection exports alone");
    e.check(pngSize(await readFile(await alone.path())).join() === "40,40", "cropped to it");

    // Autosave, then a reload.
    await e.key(`${MOD}+s`);
    await e.page.waitForFunction(() => document.querySelector("footer").innerText.includes("Saved"));
    await e.page.reload();
    await e.page.waitForFunction(() => document.querySelectorAll("aside li").length === 2);
    await e.page.waitForTimeout(300);
    e.check(like(await e.pixel(150, 150), [255, 0, 0]), "a reload brings the work back");
    e.check(like(await e.pixel(400, 300), [0, 0, 255]), "pictures too");

    await e.page.locator('input[type="file"]').first().setInputFiles({
      name: "in.svg",
      mimeType: "image/svg+xml",
      buffer: Buffer.from(
        '<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"><rect x="20" y="20" width="100" height="100" fill="#00ff00"/></svg>',
      ),
    });
    await e.page.waitForFunction(() => document.querySelector("footer").innerText.includes("Opened in.svg"));
    e.check((await e.status()).startsWith("300 × 200"), "an SVG opens as a document");
    e.check(like(await e.pixel(60, 60), [0, 255, 0]), "drawn as it was");
  },

  async view(e) {
    const zoom = () => e.page.locator("[data-viewport]").getAttribute("data-view");
    const at = await e.at(400, 300);
    const start = await zoom();
    await e.page.mouse.move(...at);
    await e.page.keyboard.down("Control");
    await e.page.mouse.wheel(0, -300);
    await e.page.keyboard.up("Control");
    await e.frames();
    const zoomed = await zoom();
    e.check(Number(zoomed.split(" ")[0]) > Number(start.split(" ")[0]), "Ctrl and the wheel zoom in");
    const now = await e.at(400, 300);
    e.check(near(now[0], at[0], 2) && near(now[1], at[1], 2), "about the pointer");
    await e.page.mouse.wheel(0, 100);
    await e.frames();
    e.check((await zoom()) !== zoomed, "the wheel pans");
    await e.key("Shift+Digit1");
    await e.key("Shift+R");
    const ruler = await e.page.locator('[data-ruler="horizontal"]').boundingBox();
    await e.drag([ruler.x + 300, ruler.y + 8], await e.at(300, 200), { screen: true });
    e.check((await e.page.locator('line[data-guide="horizontal"]').count()) === 1, "a guide pulls out of the ruler");
    await e.key(`${MOD}+Quote`);
    e.check(await e.page.getByTestId("grid").isVisible(), "the grid shows");
    await e.shot("rulers");
    await e.key("r");
    await e.drag([105, 205], [205, 295]);
    e.check(near(await e.value("Y"), 200, 0.6), "a shape drawn near the guide snaps to it");
    await e.page.keyboard.down("Space");
    const before = await zoom();
    await e.drag([500, 400], [450, 350]);
    await e.page.keyboard.up("Space");
    e.check((await zoom()) !== before, "Space and a drag pan");
  },

  async looks(e) {
    await e.key("r");
    await e.drag([100, 100], [300, 300]);
    await e.set("Fill hex", "ff0000");
    await e.key("o");
    await e.drag([200, 200], [400, 400]);
    await e.set("Fill hex", "0000ff");
    await e.button("Blend mode").click();
    await e.menuItem("Multiply").click();
    await e.frames();
    e.check(like(await e.pixel(270, 270), [0, 0, 0]), "multiply blends red and blue to black");
    await e.button("Add shadow").click();
    await e.set("Shadow Y", 40);
    await e.set("Shadow blur", 4);
    await e.set("Shadow alpha", 100);
    e.check((await e.ink(290, 410, 310, 430)) > 100, "a drop shadow falls below the shape");
    await e.shot("shadow");
    await e.button("Remove shadow").click();
    await e.set("Layer blur", 20);
    e.check(!like(await e.pixel(300, 405), [255, 255, 255], 2), "a layer blur spreads past the edge");
    await e.set("Layer blur", 0);

    await e.key(`${MOD}+a`);
    for (const [how, inside, cut] of [
      ["Intersect", [270, 270], [120, 120]],
      ["Minus front", [120, 120], [290, 290]],
      ["Unite", [380, 330], [390, 210]],
      ["Exclude", [120, 120], [270, 270]],
    ]) {
      await e.press(how);
      await e.page.waitForFunction(() => document.querySelectorAll("aside li").length === 1, null, { timeout: 8000 });
      await e.frames();
      const ok = !like(await e.pixel(...inside), [255, 255, 255]) && like(await e.pixel(...cut), [255, 255, 255]);
      e.check(ok, `Pathfinder: ${how}`);
      await e.key(`${MOD}+z`, `${MOD}+a`);
    }
    await e.key(`${MOD}+a`, `${MOD}+Digit7`);
    e.check(like(await e.pixel(120, 120), [255, 255, 255]), "a clipping mask hides what is outside it");
    await e.key(`${MOD}+Alt+Digit7`);
    e.check(!like(await e.pixel(120, 120), [255, 255, 255]), "releasing it shows everything again");

    // Releasing leaves an ordinary group.
    await e.key(`${MOD}+Shift+g`);
    e.check((await e.layers()) === 2, "ungrouping puts the two shapes back");
    await e.key(`${MOD}+a`, `${MOD}+g`);
    e.check((await e.layers()) === 3, "a group appears in the layers panel");
    const rows = e.page.locator('aside[aria-label="Layers"] li');
    const [last, first] = [await rows.nth(2).boundingBox(), await rows.nth(1).boundingBox()];
    const names = () => rows.allInnerTexts();
    const order = (await names()).join();
    await e.drag([last.x + 60, last.y + 10], [first.x + 60, first.y + 2], { screen: true });
    e.check((await names()).join() !== order, "dragging a row reorders the layers");
  },

  async artboards(e) {
    await e.key(`${MOD}+Minus`, `${MOD}+Minus`);
    await e.key("Shift+O");
    await e.drag([850, 0], [1150, 200]);
    await e.key(`${MOD}+Alt+Digit0`);
    e.check((await e.page.locator("[data-artboard]").count()) === 2, "a second artboard is drawn");
    await e.shot("two");
    await e.field("Artboard name").fill("Card");
    await e.field("Artboard name").press("Enter");
    await e.frames();
    e.check((await e.page.locator('[data-artboard="Card"]').count()) === 1, "and renamed");
    await e.set("Artboard width", 320);
    e.check((await e.status()).startsWith("320 × 200"), "and sized in the panel");
    await e.key("v");
    await e.page.getByRole("button", { name: "Export", exact: true }).click();
    await e.menuItem("All artboards").click();
    const names = [];
    const listen = (d) => names.push(d.suggestedFilename());
    e.page.on("download", listen);
    await e.menuItem("SVG").click();
    await e.page.waitForTimeout(800);
    e.page.off("download", listen);
    e.check(names.sort().join() === "graphicgene-Artboard-1.svg,graphicgene-Card.svg", `every artboard exports (${names})`);
    const pdf = await e.export("PDF");
    e.check((pdf.data.toString("latin1").match(/\/Type\s*\/Page\b/g) ?? []).length === 2, "a PDF has a page for each");

    // The list under the layers.
    const boards = e.page.locator('section[aria-label="Artboards"] [role="listitem"]');
    const names2 = () => boards.evaluateAll((rows) => rows.map((r) => r.dataset.board).join());
    e.check((await names2()) === "Artboard 1,Card", `the artboards are listed (${await names2()})`);
    await boards.nth(1).click();
    e.check((await e.button("Artboard").getAttribute("aria-pressed")) === "true", "a click picks one, with its tool");
    e.check((await e.page.locator('[data-board="Card"][data-selected]').count()) === 1, "and shows it picked");

    // Its handles: the bottom-right corner, then undo keeps it picked.
    await e.drag([1170, 200], [1250, 300]);
    // Zoomed out to fit both, a whole mouse pixel is more than one unit.
    e.check(/^(399|400|401) × 300/.test(await e.status()), `a handle resizes it (${(await e.status()).split("\n")[0]})`);
    await e.shot("resized");
    await e.key(`${MOD}+z`);
    e.check((await e.status()).startsWith("320 × 200"), "undo puts it back");
    e.check((await e.page.locator('[data-board="Card"][data-selected]').count()) === 1, "and leaves it picked");

    await boards.nth(1).click({ button: "right" });
    await e.menuItem("Move up").click();
    await e.frames();
    e.check((await names2()) === "Card,Artboard 1", `it moves up the order (${await names2()})`);
    await e.press("Add artboard");
    e.check((await names2()) === "Card,Artboard 1,Artboard 3" || (await names2()) === "Card,Artboard 1,Artboard 2", `one is added (${await names2()})`);
    await boards.nth(2).dblclick();
    await e.field("Artboard in list").fill("Poster");
    await e.field("Artboard in list").press("Enter");
    await e.frames();
    e.check((await names2()) === "Card,Artboard 1,Poster", `and renamed in the list (${await names2()})`);
    await e.shot("list");
    await boards.nth(2).click({ button: "right" });
    await e.menuItem("Delete").click();
    await e.frames();
    e.check((await boards.count()) === 2, "and deleted from it");
    await boards.nth(0).hover();
    await e.button("Go to Card").click();
    await e.frames();
    const card = await e.page.locator('[data-artboard="Card"]').boundingBox();
    e.check(card.width > 600, `Go to fits it in the view (${Math.round(card.width)} px wide)`);
  },

  async paths(e) {
    const until = async (count) => {
      for (let i = 0; i < 60 && (await e.layers()) !== count; i++) await e.page.waitForTimeout(50);
      return (await e.layers()) === count;
    };
    const box = async () => Promise.all(["X", "Y", "Width", "Height", "Rotation"].map((name) => e.value(name)));
    // A shape that shows which way it faces: a square with a bite out of its left.
    await e.key("r");
    await e.drag([100, 100], [200, 200]);
    await e.key("r");
    await e.drag([80, 130], [140, 170]);
    await e.key(`${MOD}+a`);
    await e.press("Minus front");
    e.check(await until(1), "a square with a bite out of its left");
    const before = await box();
    e.check((await e.pixel(110, 150))[0] === 255 && (await e.pixel(190, 150))[0] < 255, "open on the left");
    await e.key("Shift+H");
    e.check((await e.pixel(110, 150))[0] < 255 && (await e.pixel(190, 150))[0] === 255, "Shift+H flips it: open on the right");
    e.check((await box()).join() === before.join(), `and its box reads the same (${await box()})`);
    await e.key(`${MOD}+z`);
    await e.press("Flip vertical");
    e.check((await box()).join() === before.join(), `Flip vertical keeps it too (${await box()})`);
    await e.shot("flipped");
    await e.key(`${MOD}+a`, "Delete");

    // The knife, across two shapes with nothing selected.
    await e.key("r");
    await e.drag([100, 100], [300, 160]);
    await e.key("o");
    await e.drag([100, 200], [300, 300]);
    await e.key("Escape", "k");
    e.check((await e.button("Knife").getAttribute("aria-pressed")) === "true", "K takes the knife");
    await e.drag([200, 80], [210, 330], {
      during: async () => {
        await e.frames();
        e.check((await e.page.getByTestId("knife").count()) === 1, "its stroke shows as it is drawn");
        await e.shot("knife");
      },
    });
    e.check(await until(4), `it cuts both in two (${await e.layers()} layers)`);
    e.check((await e.status()).includes("4 selected"), "the pieces selected");
    await e.shot("pieces");
    await e.key(`${MOD}+z`);
    e.check((await e.layers()) === 2, "in one undo step");
    await e.drag([350, 80], [360, 330]);
    await e.page.waitForTimeout(100);
    e.check((await e.status()).includes("Nothing there to cut"), "a stroke that meets nothing says so");
    await e.key("v", `${MOD}+a`, "Delete");

    // The scissors: open a square, then part it, then join it again.
    await e.key("r");
    await e.drag([100, 100], [200, 200]);
    await e.key("c");
    await e.click(150, 100);
    e.check((await e.layers()) === 1, "the scissors open a square");
    await e.click(150, 200);
    e.check((await e.layers()) === 2, "a second cut parts it");
    await e.press("Join");
    e.check((await e.layers()) === 1, "Join makes the two one");
    await e.press("Join");
    await e.press("Join");
    e.check((await e.status()).includes("Join takes"), "a closed path has nothing to join");

    // Offset, outside and in, then the stroke as a shape.
    await e.key("v");
    await e.set("Offset", 20);
    await e.press("Offset path");
    e.check(await until(2), "Offset path adds one");
    e.check((await e.value("Width")) === "140", `20 out on every side (${await e.value("Width")})`);
    e.check((await e.pixel(90, 150))[0] < 255, "drawn round the first");
    await e.key(`${MOD}+z`);
    await e.click(150, 150);
    await e.press("Add stroke");
    await e.set("Stroke width", 12);
    await e.press("Outline stroke");
    e.check((await e.layers()) === 3, `Outline stroke makes a group of fill and stroke (${await e.layers()} rows)`);
    await e.shot("outlined");
  },

  async symbols(e) {
    const symbolRows = () => e.page.locator('aside[aria-label="Layers"] li .lucide-component').count();
    const blue = await (async () => {
      await e.key("r");
      await e.drag([100, 100], [160, 160]);
      return e.pixel(130, 130);
    })();
    await e.key("F8");
    e.check((await e.status()).includes("Made a symbol"), `F8 makes the selection a symbol (${await e.status()})`);
    e.check((await symbolRows()) === 1, "its row says so");
    // Copies by Alt-drag and by the clipboard.
    await e.drag([130, 130], [330, 130], { before: () => e.page.keyboard.down("Alt") });
    await e.page.keyboard.up("Alt");
    await e.key(`${MOD}+c`, `${MOD}+v`);
    await e.page.waitForTimeout(100);
    await e.set("X", 100);
    await e.set("Y", 300);
    e.check((await symbolRows()) === 3, `copies are symbols too (${await symbolRows()})`);
    e.check(like(await e.pixel(130, 330), blue) && like(await e.pixel(330, 130), blue), "drawn where they were put");
    await e.shot("copies");
    // A gap typed for two of them, then back.
    await e.click(130, 130);
    await e.page.keyboard.down("Shift");
    await e.click(330, 130);
    await e.page.keyboard.up("Shift");
    e.check((await e.value("Horizontal gap")) === "140", `the gap between two shows (${await e.value("Horizontal gap")})`);
    await e.shot("gap");
    await e.set("Horizontal gap", 40);
    e.check(like(await e.pixel(230, 130), blue), "a typed gap moves the second");
    await e.key(`${MOD}+z`);
    // Into one of them, and move its rectangle's right edge: all follow.
    await e.key("a");
    await e.click(130, 330);
    await e.key("v");
    await e.page.getByRole("textbox", { name: /^Fill/ }).first().fill("#ff0000");
    await e.page.keyboard.press("Enter");
    await e.frames();
    const seen = [await e.pixel(130, 130), await e.pixel(330, 130), await e.pixel(130, 330)];
    e.check(seen.every((c) => like(c, [255, 0, 0])), `a colour changed inside one shows in all (${seen.join(" | ")})`);
    await e.shot("followed");
    await e.key(`${MOD}+z`);
    const back = [await e.pixel(130, 130), await e.pixel(330, 130), await e.pixel(130, 330)];
    e.check(back.every((c) => like(c, blue)), "and one undo takes it back everywhere");
    // One copy keeps a colour of its own, then follows again.
    await e.button("Colours only in this copy").click();
    await e.page.getByRole("textbox", { name: /^Fill/ }).first().fill("#00ff00");
    await e.page.keyboard.press("Enter");
    await e.frames();
    e.check(
      like(await e.pixel(130, 330), [0, 255, 0]) && like(await e.pixel(130, 130), blue),
      "a colour kept to one copy stays in it",
    );
    await e.shot("own");
    await e.button("Colours only in this copy").click();
    await e.frames();
    e.check(like(await e.pixel(130, 330), blue), "and goes back to the others' when let go");
    await e.key("Escape", "v");
    await e.click(130, 130);
    e.check(await e.page.getByText("3 linked").isVisible(), "the panel counts the linked ones");
    await e.press("Select all instances");
    e.check((await e.status()).includes("3 selected"), "and selects them all");
    await e.key("Escape");
    await e.click(330, 130);
    await e.press("Break symbol link");
    e.check((await symbolRows()) === 2, "a broken link leaves two");
    const saved = await e.doc();
    e.check(saved.version === 12, "saved as version 12");
  },

  async stack(e) {
    // Three shapes, uneven, made a row.
    await e.key("r");
    await e.drag([100, 100], [140, 140]);
    await e.key("r");
    await e.drag([170, 110], [230, 130]);
    await e.key("r");
    await e.drag([300, 90], [320, 150]);
    await e.key(`${MOD}+a`, "Shift+A");
    e.check((await e.button("Row").getAttribute("aria-pressed")) === "true", "Shift+A lays them out as they lie: a row");
    e.check((await e.value("Spacing")) === "50", `about as far apart (${await e.value("Spacing")})`);
    await e.set("Spacing", 10);
    e.check((await e.value("Width")) === "140", `10 apart, 140 wide in all (${await e.value("Width")})`);
    await e.press("Middles in line");
    e.check((await e.pixel(120, 95))[0] === 255 && (await e.pixel(120, 105))[0] < 255, "the first centred on the tallest");
    await e.shot("row");
    // Wider by its handle's field: the others make room.
    await e.page.locator('aside[aria-label="Layers"] li').nth(1).click();
    await e.set("Width", 80);
    e.check((await e.pixel(195, 120))[0] < 255 && (await e.pixel(185, 120))[0] === 255, "a wider layer moves the next along");
    // Dragged past the second: it takes its place.
    const first = await e.pixel(120, 120);
    await e.drag([120, 120], [230, 125], {
      during: async () => {
        await e.frames();
        await e.shot("dragging");
      },
    });
    e.check(!like(await e.pixel(120, 120), first) && like(await e.pixel(200, 120), first), "dragged past the next, it changes places");
    await e.shot("reordered");
    await e.key(`${MOD}+z`);
    e.check(like(await e.pixel(120, 120), first), "and one undo puts it back");
    await e.page.locator('aside[aria-label="Layers"] li').first().click();
    await e.press("Column");
    e.check((await e.value("Width")) === "80" && (await e.value("Height")) === "140", "turned into a column");
    await e.press("No auto layout");
    e.check((await e.field("Spacing").count()) === 0, "let go");
  },

  async brush(e) {
    // Drawn with the brush: broad one way, thin the other.
    await e.key("b");
    e.check((await e.button("Brush").first().getAttribute("aria-pressed")) === "true", "B takes the brush");
    await e.drag([100, 100], [220, 220], { steps: 12 });
    await e.drag([400, 100], [280, 220], { steps: 12 });
    e.check((await e.layers()) === 2, "it stays in hand: two strokes, two layers");
    const falling = await e.ink(130, 155, 190, 165);
    const rising = await e.ink(310, 155, 370, 165);
    e.check(falling > rising * 3 && rising > 0, `a 45° nib is broad down to the right and thin up to it (${falling} against ${rising} px)`);
    await e.shot("calligraphic");
    // A wave, tapered from the panel.
    await e.page.mouse.move(...(await e.at(100, 350)));
    await e.page.mouse.down();
    for (let i = 1; i <= 40; i++) {
      await e.page.mouse.move(...(await e.at(100 + i * 8, 350 + Math.sin(i / 5) * 40)));
    }
    await e.page.mouse.up();
    await e.frames();
    await e.key("v");
    const menu = e.page.locator('aside button[aria-label="Brush"]');
    e.check((await menu.innerText()).trim() === "Calligraphic", "the panel names the brush");
    e.check((await e.button("Stroke ends").count()) === 0 && (await e.field("Dash").count()) === 0, "and hides what a brush has no use for");
    await menu.click();
    await e.menuItem("Tapered").click();
    await e.frames();
    await e.set("Stroke width", 24);
    const [thin, broad] = [await e.ink(100, 300, 104, 420), await e.ink(258, 260, 262, 440)];
    e.check(broad > thin * 3, `Tapered is thin at the start and full in the middle (${thin} and ${broad} px)`);
    await e.shot("tapered");
    await e.set("End width", 100);
    e.check((await menu.innerText()).trim() === "Tapered start", "an end typed back to full is the taper at one end");
    await e.set("Nib roundness", 30);
    e.check((await menu.innerText()).trim() === "Custom", "a nib of one's own is Custom");
    await e.shot("custom");
    const svg = (await e.export("SVG")).data.toString("utf8");
    e.check(!svg.includes("stroke-width"), "SVG gets the strokes as shapes");
    await menu.click();
    await e.menuItem("Plain").click();
    await e.page.getByRole("menu").waitFor({ state: "detached" });
    e.check((await e.field("Dash").count()) === 1, "Plain brings the ends, corners and dashes back");
  },

  async shortcuts(e) {
    await e.page.getByRole("button", { name: /^Preferences/ }).click();
    await e.menuItem("Edit shortcuts").click();
    await e.shot("page");
    await e.button("Change Rectangle").click();
    await e.key("y");
    await e.key("Escape");
    await e.page.waitForFunction(() => !document.querySelector("[data-shortcuts-page]"));
    await e.key("y");
    e.check((await e.button("Rectangle").getAttribute("aria-pressed")) === "true", "a rebound key picks the tool");
    await e.page.reload();
    await e.page.waitForFunction(() => document.querySelector("[data-artboard]"));
    await e.key("v", "y");
    e.check((await e.button("Rectangle").getAttribute("aria-pressed")) === "true", "and still does after a reload");
    await e.page.getByRole("button", { name: /^Preferences/ }).click();
    await e.menuItem("Illustrator").click();
    await e.frames();
    await e.key("m");
    await e.drag([100, 100], [200, 200]);
    await e.drag([150, 150], [250, 150], {
      before: () => e.page.keyboard.down("Alt"),
      during: async () => {},
    });
    await e.page.keyboard.up("Alt");
    await e.key(`${MOD}+d`);
    e.check((await e.layers()) === 3, "Illustrator's Ctrl+D copies again after an Alt-drag");
  },
};

// ---- Run them ---------------------------------------------------------------------

const browser = await playwright[ENGINE].launch();
const started = Date.now();
let failures = 0;
const queue = Object.entries(GROUPS).filter(([name]) => !ONLY || ONLY.includes(name));
async function worker() {
  for (let next = queue.shift(); next; next = queue.shift()) {
    const [name, run] = next;
    const log = [];
    const context = await browser.newContext({ viewport: { width: 1360, height: 800 }, acceptDownloads: true });
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const editor = new Editor(name, context, page, log);
    try {
      await editor.open();
      await run(editor);
    } catch (error) {
      log.push([false, `stopped: ${String(error).split("\n").slice(0, 3).join(" ")}`]);
      await editor.shot("stopped").catch(() => {});
    }
    log.push([editor.problems.length === 0, `the console is clean${editor.problems.length ? `: ${editor.problems.slice(0, 3).join(" | ")}` : ""}`]);
    await context.close();
    console.log(`\n# ${name}`);
    for (const [ok, label] of log) {
      console.log(`${ok ? "ok  " : "FAIL"} ${label}`);
      if (!ok) failures++;
    }
  }
}
await Promise.all(Array.from({ length: Number(process.env.WORKERS ?? 4) }, worker));
await browser.close();
server.close();
console.log(`\n${failures ? `${failures} check(s) failed` : `browser: ok (${ENGINE})`} in ${((Date.now() - started) / 1000).toFixed(1)} s`);
process.exit(failures ? 1 : 0);
