#!/usr/bin/env node
// Browser checks of the layout work (ADR-0036 stage 6) in mock mode (no network): the results
// panel is resized by dragging its bar or from the keyboard, hidden and shown, and both are
// remembered; the graph opens again where it was zoomed and moved to; a trace or a check of its facts goes on when its page is left, listed at the
// bottom of every page with a Stop, and opened from there without running again; at most
// three run at once; the shortcut sheet opens from the top bar and by Ctrl+/, keeps the focus
// and gives it back; F and R act in the graph only; and with the system's "reduce motion" on
// nothing sweeps, fades or glides. `&delay=<ms>` in the address makes the recorded answers take
// that long. Run after `npm run build`:  npm run e2e

import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const PORT = 4182;
const BASE = `http://127.0.0.1:${PORT}`;
const TXID = "fc78327d4e46dac01dc313067b1ac7f274cdb3a07ea9f28f6f71473145f1b264";
const trace = (hops = 6) => `#/trace?txid=${TXID}&vout=1&dir=forward&hops=${hops}&run=1`;

async function waitForServer() {
  for (let i = 0; i < 100; i++) {
    try {
      if ((await fetch(BASE)).ok) return;
    } catch {
      // not up yet
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error("vite preview did not start");
}

const server = spawn("npx", ["vite", "preview", "--port", String(PORT), "--strictPort", "--host", "127.0.0.1"], {
  cwd: root,
  stdio: "ignore",
});
const failures = [];
const check = (ok, what) => {
  if (!ok) failures.push(what);
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
};
const near = (a, b, by = 2) => Math.abs(a - b) <= by;
try {
  await waitForServer();
  const browser = await chromium.launch();
  const errors = [];
  const watch = (page) => {
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("console", (m) => {
      if (m.type() === "error") errors.push(m.text());
    });
    return page;
  };
  const page = watch(await browser.newPage({ viewport: { width: 1440, height: 900 } }));
  const width = async (selector) => Math.round((await page.locator(selector).boundingBox())?.width ?? -1);
  const stored = () => page.evaluate(() => JSON.parse(localStorage.getItem("chaintrail-layout") ?? "null"));
  const nav = (name) => page.getByRole("navigation", { name: "Main" }).getByRole("link", { name, exact: true });
  const hash = (h) => page.evaluate((to) => void (window.location.hash = to), h);
  const graph = () =>
    page.evaluate(() => {
      const cy = window.__chaintrailCy;
      return { zoom: cy.zoom(), x: cy.pan().x, y: cy.pan().y, moving: cy.animated() || cy.nodes().some((n) => n.animated()), width: cy.width() };
    });
  const moved = (a, b) => !near(a.zoom * 1000, b.zoom * 1000, 1) || !near(a.x, b.x, 1) || !near(a.y, b.y, 1);
  const settled = async () => {
    for (let i = 0; i < 40 && (await graph()).moving; i++) await page.waitForTimeout(50);
  };

  // ---- The results panel: its width, hidden or shown, the share of its details ----------------
  await page.goto(`${BASE}/?mock=1&debug=1${trace()}`);
  await page.waitForSelector(".summary-amount", { timeout: 15000 });
  await settled();

  // ---- The graph's zoom and pan are kept with the trace (Back, Forward, the page opened again) ----
  const opening = await graph();
  await page.evaluate(() => {
    const cy = window.__chaintrailCy;
    cy.viewport({ zoom: cy.zoom() * 1.6, pan: { x: cy.pan().x - 140, y: cy.pan().y + 60 } });
  });
  const looked = await graph();
  await page.waitForTimeout(800);
  await page.reload();
  await page.waitForSelector(".summary-amount", { timeout: 15000 });
  await page.waitForFunction(() => window.__chaintrailCy?.nodes().length > 0);
  await settled();
  const back = await graph();
  check(moved(opening, looked) && !moved(looked, back), "the graph opens again where it was zoomed and moved to, not at its opening view");
  await page.locator(".canvas").focus();
  await page.keyboard.press("f");
  await settled();
  await page.waitForTimeout(800);
  const whole = await graph();
  await page.reload();
  await page.waitForSelector(".summary-amount", { timeout: 15000 });
  await page.waitForFunction(() => window.__chaintrailCy?.nodes().length > 0);
  await settled();
  check(!moved(whole, await graph()), "and a view the app made (F: the whole graph) is kept too");

  const bar = page.getByRole("separator", { name: "Width of the results panel" });
  check((await width("aside.side")) === 400, "the results panel opens at its default width");
  check((await bar.getAttribute("aria-valuenow")) === "400" && (await bar.getAttribute("aria-controls")) === (await page.getAttribute("aside.side", "id")), "its bar says the width and what it sizes");
  check((await stored()) === null, "nothing is stored before a choice is made");

  const b = await bar.boundingBox();
  await page.mouse.move(b.x + b.width / 2, b.y + 200);
  await page.mouse.down();
  await page.mouse.move(b.x + b.width / 2 - 150, b.y + 210, { steps: 5 });
  check(near(await width("aside.side"), 550), "dragging the bar resizes the panel as it moves");
  await page.mouse.up();
  check(near(await width("aside.side"), 550) && near((await stored())?.side, 550), "and the width is kept when it is let go");
  const canvasNow = await width(".canvas");
  check(near((await graph()).width, canvasNow), "the graph is redrawn for its new width");

  await bar.focus();
  const before = await width("aside.side");
  await page.keyboard.press("ArrowLeft");
  check((await width("aside.side")) === before + 24, "from the keyboard, the left arrow widens the panel a step");
  await page.keyboard.press("ArrowRight");
  check((await width("aside.side")) === before, "and the right arrow narrows it");
  await page.keyboard.press("End");
  check((await width("aside.side")) === 760, "End gives the widest");
  await page.keyboard.press("Home");
  check((await width("aside.side")) === 300, "Home the narrowest");
  await page.reload();
  await page.waitForSelector(".summary-amount", { timeout: 15000 });
  check((await width("aside.side")) === 300, "the width is remembered after the page is opened again");
  await bar.focus();
  await page.keyboard.press("Enter");
  check((await width("aside.side")) === 400 && (await stored())?.side === null, "Enter on the bar goes back to the default width");

  // A window too narrow for a wide panel keeps the graph its room, without forgetting the width.
  await bar.focus();
  await page.keyboard.press("End");
  await page.setViewportSize({ width: 1000, height: 900 });
  check((await width(".canvas-wrap")) >= 320 && (await width("aside.side")) < 760, "in a narrower window the panel gives way before the graph gets too small");
  check(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), "and the page is never wider than its window");
  await page.setViewportSize({ width: 1440, height: 900 });
  check((await width("aside.side")) === 760, "the chosen width is back when there is room again");
  await page.keyboard.press("Enter");

  // The bar under the details of what is selected (a trace opens with its largest lead selected).
  const under = page.getByRole("separator", { name: "How much of the results panel the details take" });
  await page.waitForSelector(".side-details .details");
  check(await under.isVisible(), "the details of what is selected have a bar under them");
  await page.locator(".side-details").getByRole("button", { name: "Close", exact: true }).click();
  check(!(await under.isVisible()), "with nothing selected there is no bar");
  await page.locator("li[data-lead]").first().click();
  await page.waitForSelector(".side-details .details");
  const detailsBefore = (await page.locator(".side-details").boundingBox()).height;
  await under.focus();
  await page.keyboard.press("Home");
  const detailsAfter = (await page.locator(".side-details").boundingBox()).height;
  check(detailsAfter < detailsBefore && (await stored())?.details === 20, `its keys give the details less of the panel (${Math.round(detailsBefore)} to ${Math.round(detailsAfter)} pixels)`);
  await page.keyboard.press("Enter");
  check((await stored())?.details === 58, "and Enter gives the default share back");

  // Hidden and shown.
  const canvasShown = await width(".canvas-wrap");
  await page.getByRole("button", { name: "Hide the results panel" }).click();
  const toggle = page.locator(".rail-toggle");
  check(!(await page.locator("aside.side").isVisible()) && (await width(".canvas-wrap")) > canvasShown + 300, "the panel can be hidden: the graph takes the width");
  check((await toggle.getAttribute("aria-expanded")) === "false", "its button says it is hidden");
  check(/Show results \(details of what is selected; 4 leads\)/.test(await toggle.textContent()), "and names what is waiting in it");
  await settled();
  check(near((await graph()).width, await width(".canvas")), "the graph is redrawn across the whole board");
  await page.reload();
  await page.waitForSelector(".board .canvas", { timeout: 15000 });
  await page.waitForFunction(() => window.__chaintrailCy?.nodes().length > 0);
  check(!(await page.locator("aside.side").isVisible()), "hidden is remembered after the page is opened again");
  check((await page.locator(".partial-banner, .summary-amount").count()) >= 0 && (await toggle.textContent()).includes("4 leads"), "the bar still says how many leads there are");
  await page.setViewportSize({ width: 800, height: 900 });
  check((await page.locator("aside.side").isVisible()) && !(await page.locator(".board-rail").isVisible()), "in a narrow window, where graph and results are stacked, the results are always shown");
  await page.setViewportSize({ width: 1440, height: 900 });
  await toggle.click();
  check((await page.locator("aside.side").isVisible()) && (await toggle.getAttribute("aria-expanded")) === "true", "and the panel comes back from its button");

  // ---- The shortcut sheet, and the graph's own keys --------------------------------------------
  const sheet = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  const opener = page.getByRole("button", { name: "Shortcuts", exact: true });
  await opener.click();
  await sheet.waitFor();
  check((await sheet.locator("section h3").allTextContents()).join("|").startsWith("Anywhere|Search box|Trace graph|Trace board|Bars between panels|Case notes"), "the top bar opens the list of shortcuts, by where they act");
  check(await sheet.evaluate((e) => e.contains(document.activeElement)), "the focus goes into it");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Shift+Tab");
  check(await sheet.evaluate((e) => e.contains(document.activeElement)), "and Tab stays inside it");
  await page.keyboard.press("Escape");
  check((await sheet.count()) === 0 && (await opener.evaluate((e) => e === document.activeElement)), "Escape closes it and gives the focus back");
  await page.getByRole("combobox").first().focus();
  await page.keyboard.press("Control+/");
  await sheet.waitFor();
  check(true, "Ctrl+/ opens it from anywhere");
  check((await sheet.locator("kbd").first().textContent()) === "Ctrl", "its keys are named as on this computer");
  await page.mouse.click(4, 4);
  check((await sheet.count()) === 0 && (await page.getByRole("combobox").first().evaluate((e) => e === document.activeElement)), "a click beside it closes it, the focus back in the search box");

  const said = () => page.locator(".canvas + .sr-only").textContent();
  await page.locator(".side-details").getByRole("button", { name: "Close", exact: true }).click();
  await page.locator(".canvas").focus();
  await settled();
  let at = await graph();
  await page.keyboard.press("f");
  await settled();
  check((await said()) === "The whole graph is in view" && moved(at, await graph()), "F in the graph shows the whole graph when nothing is selected");
  at = await graph();
  await page.locator("li[data-lead]").first().click();
  await settled();
  await page.locator(".canvas").focus();
  await page.keyboard.press("f");
  await settled();
  check((await said()) === "The selection is in view", "brings the place the selected lead ends at into view");
  await page.keyboard.press("ArrowRight");
  await settled();
  await page.keyboard.press("f");
  await settled();
  check((await said()) === "The selection is in view", "and an address selected in the graph");
  await page.keyboard.press("r");
  await settled();
  check((await said()) === "The graph is laid out again", "R lays the graph out again");
  at = await graph();
  const find = page.getByLabel("Find an address or transaction in this graph");
  await find.fill("");
  await find.pressSequentially("fr");
  await page.waitForTimeout(200);
  check((await find.inputValue()) === "fr" && !moved(at, await graph()), "the same letters typed into a box only type");
  await find.fill("");

  // ---- Work that goes on when its page is left --------------------------------------------------
  const strip = page.locator(".task-strip");
  const count = page.locator(".task-count");
  await page.goto(`${BASE}/?mock=1&delay=3000${trace()}`);
  await page.waitForSelector('.task[data-task="trace"][data-state="running"]', { timeout: 10000 });
  check((await strip.getByRole("button", { name: /^Stop/ }).count()) === 1, "a running trace is listed at the bottom of the window with a Stop");
  check((await count.textContent()) === "1 running", "and counted in the top bar");
  await nav("Cases").click();
  await page.waitForSelector(".page-inner");
  check((await page.locator('.task[data-state="running"]').count()) === 1, "leaving its page does not stop it: it is listed on the next page too");
  check(/running · (starting|\d+ read, \d+ leads? so far) · /.test(await page.locator(".task-state").textContent()), "with its progress and how long it has run");
  await page.waitForSelector('.task[data-state="finished"]', { timeout: 15000 });
  check((await page.locator(".task-state").textContent()) === "finished: 4 leads", "when it ends unseen, the strip says how it ended");
  check((await count.textContent()) === "1 ended", "the top bar counts it as ended");
  check(/^Trace finished: .+ It is listed at the bottom of the window\.$/.test(await page.locator('.sr-only[role="status"]').last().textContent()), "and it is announced once");
  const opened = Date.now();
  await strip.getByRole("link", { name: /^Open/ }).click();
  await page.waitForSelector(".summary-amount", { timeout: 2500 }).catch(() => {});
  check((await page.locator(".summary-amount").count()) === 1 && Date.now() - opened < 2500, "Open shows its result, without tracing again");
  check((await strip.count()) === 0 && (await count.count()) === 0, "and what was opened leaves the strip");

  // A check of the facts goes on the same way, and is joined on coming back.
  await page.getByRole("button", { name: "Verify facts" }).click();
  await page.waitForSelector('.task[data-task="verify"][data-state="running"]', { timeout: 10000 });
  await nav("Labels").click();
  await page.waitForSelector(".page-inner");
  check(/^Check of the facts Facts of forward from /.test(await page.locator(".task-what").textContent()), "a check of a trace's facts is listed too, by what it checks");
  await strip.locator(".task-what a").click();
  await page.waitForSelector(".summary-amount", { timeout: 10000 });
  await page.waitForSelector(".verify-panel", { timeout: 15000 });
  check((await page.textContent(".verify-panel")).includes("not everything could be checked"), "coming back to its trace finds the check, and then its result");
  check((await strip.count()) === 0, "a check that ended on its own page is not left in the strip");

  // Stopped from another page; at most three at once; an ended one can be dismissed.
  await page.goto(`${BASE}/?mock=1&delay=30000${trace(5)}`);
  await page.waitForSelector('.task[data-state="running"]', { timeout: 10000 });
  const begun = Date.now();
  await nav("Settings").click();
  await page.waitForSelector(".page-inner");
  await strip.getByRole("button", { name: /^Stop/ }).click();
  await page.waitForSelector('.task:not([data-state="running"]):not([data-state="stopping"])', { timeout: 10000 });
  check(Date.now() - begun < 20000, "Stop in the strip ends a trace from another page");
  await strip.getByRole("button", { name: /^Dismiss/ }).click();
  check((await strip.count()) === 0 && (await count.count()) === 0, "an ended trace can be dismissed, and the strip goes when it is empty");
  for (const hops of [3, 4, 5]) {
    await hash(trace(hops));
    await page.waitForFunction((n) => document.querySelectorAll('.task[data-state="running"]').length === n, hops - 2, { timeout: 10000 });
  }
  check((await count.textContent()) === "3 running", "three traces can run at once");
  check(new Set(await page.locator(".task-what").allTextContents()).size === 3, "each named by what sets it apart (here its limits)");
  await hash(trace(6));
  await page.waitForSelector(".error", { timeout: 10000 });
  check(/3 traces or checks are already running/.test(await page.textContent(".error")), "a fourth is refused, with what to do about it");
  check((await page.locator('.task[data-state="running"]').count()) === 3, "and the three go on");
  for (let i = 0; i < 3; i++) await strip.getByRole("button", { name: /^Stop/ }).first().click();
  await page.waitForFunction(() => document.querySelectorAll('.task[data-state="running"], .task[data-state="stopping"]').length === 0, null, { timeout: 10000 });
  check((await page.locator(".task").count()) === 3, "each is stopped on its own");

  // ---- Reduced motion ----------------------------------------------------------------------------
  // First with motion allowed, so that the checks below are known to see it.
  await page.goto(`${BASE}/?mock=1&debug=1&delay=2500${trace()}`);
  await page.waitForSelector(".progress .track", { timeout: 10000 });
  check(await page.evaluate(() => document.getAnimations().length > 0), "without the setting, the running trace's bar sweeps");
  await page.waitForSelector(".summary-amount", { timeout: 15000 });
  check(await page.evaluate(() => window.__chaintrailCy.nodes()[0].pstyle("transition-duration").pfValue > 0), "and the graph fades its highlights");
  await page.close();

  const still = watch(await (await browser.newContext({ viewport: { width: 1440, height: 900 }, reducedMotion: "reduce" })).newPage());
  await still.goto(`${BASE}/?mock=1&debug=1&delay=2500${trace()}`);
  await still.waitForSelector(".progress", { timeout: 10000 });
  check(!(await still.locator(".progress .track").isVisible()), "with reduced motion, the running trace shows no sweeping bar");
  check(await still.evaluate(() => document.getAnimations().length === 0), "and nothing on the page is animated");
  check(/Following the funds/.test(await still.textContent(".progress")), "the words still say it is running");
  await still.waitForSelector(".summary-amount", { timeout: 15000 });
  await still.waitForFunction(() => window.__chaintrailCy?.nodes().length > 0);
  check(await still.evaluate(() => window.__chaintrailCy.nodes()[0].pstyle("transition-duration").pfValue === 0), "the graph does not fade its highlights");
  const stillGraph = () =>
    still.evaluate(() => {
      const cy = window.__chaintrailCy;
      return { zoom: cy.zoom(), x: cy.pan().x, y: cy.pan().y, moving: cy.animated() || cy.nodes().some((n) => n.animated()) };
    });
  const start = await stillGraph();
  await still.locator(".canvas").focus();
  await still.keyboard.press("f");
  const jumped = await stillGraph();
  check(!jumped.moving && moved(start, jumped), "a new view of the graph is there at once, not glided to");
  await still.keyboard.press("r");
  check(!(await stillGraph()).moving, "and laying it out again moves nothing gradually");
  await still.getByRole("switch", { name: "Advanced" }).click();
  await still.locator("li[data-lead]").first().click();
  await still.getByRole("button", { name: "Shortcuts", exact: true }).click();
  await still.getByRole("dialog", { name: "Keyboard shortcuts" }).waitFor();
  check(
    await still.evaluate(() => document.getAnimations().length === 0 && [...document.querySelectorAll("*")].every((e) => getComputedStyle(e).transitionDuration.split(",").every((d) => parseFloat(d) === 0))),
    "no control on the page has a transition left (the switch, the panels, the sheet)",
  );
  check(/reduce motion/.test(await still.getByRole("dialog", { name: "Keyboard shortcuts" }).textContent()), "the sheet says the app follows the system's setting");

  // ---- Landmarks and headings (the design pass) ------------------------------------------------
  // Every page has one banner, one main region and one first-level heading, headings go down one
  // level at a time, and the first Tab stop skips to the page without changing the address.
  const a11y = watch(await browser.newPage({ viewport: { width: 1440, height: 900 } }));
  for (const to of ["#/", "#/cases", "#/labels", "#/glossary", "#/settings", trace()]) {
    await a11y.goto(`${BASE}/?mock=1${to}`);
    await a11y.locator("h1").first().waitFor({ state: "attached" });
    if (to === trace()) await a11y.locator(".details h2").first().waitFor();
    const shape = await a11y.evaluate(() => ({
      banners: document.querySelectorAll("body > #root header.app-header").length,
      mains: document.querySelectorAll("main").length,
      h1: document.querySelectorAll("h1").length,
      skips: [...document.querySelectorAll("h1, h2, h3, h4, h5, h6")]
        .map((h) => Number(h.tagName[1]))
        .filter((n, i, all) => i > 0 && n > all[i - 1] + 1).length,
    }));
    check(shape.banners === 1 && shape.mains === 1 && shape.h1 === 1 && shape.skips === 0, `${to}: one banner, one main, one h1, no skipped heading level`);
  }
  await a11y.goto(`${BASE}/?mock=1#/labels`);
  await a11y.keyboard.press("Tab");
  const skip = a11y.getByRole("link", { name: "Skip to content" });
  check(await skip.evaluate((el) => el === document.activeElement), "the first Tab stop is the skip link");
  await a11y.keyboard.press("Enter");
  check(
    (await a11y.evaluate(() => document.activeElement?.id)) === "main" && (await a11y.evaluate(() => location.hash)) === "#/labels",
    "the skip link moves the focus to the page and keeps the address",
  );

  check(errors.length === 0, `no console errors${errors.length ? `: ${errors.slice(0, 2).join(" | ")}` : ""}`);
  await browser.close();
} finally {
  server.kill();
}
if (failures.length) {
  console.error(`\n${failures.length} problem(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("\nLayout checks passed.");
