#!/usr/bin/env node
// Browser checks of the story view (ADR-0041) in mock mode (no network): at the Standard level a
// trace opens on the Story tab, which gives the short answer, the route to the chosen end step by
// step with how each step is known, the end with what to do next, and what the trace does not
// establish; the tabs move with the keyboard; the view chosen last opens the next trace; the
// Advanced level opens on the graph, where the timeline or route table can sit under it; an exchange reached leads the short answer. Run after
// `npm run build`:  node e2e/story.e2e.mjs

import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const PORT = 4186;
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
try {
  await waitForServer();
  const browser = await chromium.launch();
  const errors = [];
  const fresh = async () => {
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("console", (m) => {
      if (m.type() === "error") errors.push(m.text());
    });
    return page;
  };
  const page = await fresh();
  const tab = (name) => page.getByRole("tab", { name, exact: true });

  // ---- A first visit: the story first, in plain words ------------------------------------------
  await page.goto(`${BASE}/?mock=1${trace()}`);
  await page.locator(".story-headline").waitFor();
  check((await tab("Story").getAttribute("aria-selected")) === "true", "at the Standard level a trace opens on the Story tab");
  check(/% was not followed to its end/.test(await page.locator(".story-headline").textContent()), "the short answer says where the funds went, with its share");
  const steps = page.locator(".story-steps > li");
  check((await steps.count()) >= 3, "the route to the chosen end is told step by step, with the end last");
  check(/^63\.75 BTC moved from DarkSide/.test((await page.locator(".story-text").first().textContent()) ?? ""), "the first step names the amount and both ends in words");
  check((await page.locator(".story-step .basis").first().textContent()) === "Share counted by the pro-rata rule", "each step says how its amount is known (here a share, not a fact)");
  check((await page.locator(".story-unknown li").allTextContents()).some((t) => /same coins/.test(t)), "what the trace does not establish is listed beside it");
  check((await page.locator(".story-end .btn.primary").textContent()) === "Trace onward from here", "the end offers what to do next");

  // Choosing another end tells its route, and the results panel follows.
  check((await page.locator(".story-outcome").first().getAttribute("aria-pressed")) === "true", "the end being told is marked in the short answer");
  await page.locator(".lead").nth(1).click();
  await page.waitForTimeout(300);
  check(/^11\.25 BTC moved from DarkSide/.test((await page.locator(".story-text").first().textContent()) ?? ""), "choosing another lead in the results tells the route to it");

  // ---- The money river: bands as wide as their share; a lead's end chooses it -------------------
  await tab("River").click();
  await page.locator(".river-svg").waitFor();
  const bands = page.locator(".river-band");
  check((await bands.count()) >= 3, "the river draws the trace as bands");
  check((await page.locator(".river-band.on").count()) >= 1, "the chosen lead's way is drawn in amber");
  const ends = page.locator(".river-choose");
  check((await ends.count()) >= 2, "points where leads end can be chosen");
  check(/of the traced amount/.test((await ends.first().getAttribute("aria-label")) ?? ""), "a lead's point says its share in words");
  const label = await page.locator('.river-choose[aria-pressed="false"]').first().getAttribute("aria-label");
  const notChosen = page.locator(".river-choose", { has: page.locator("title", { hasText: label }) });
  await notChosen.focus();
  await page.keyboard.press("Enter");
  await page.waitForTimeout(200);
  check((await notChosen.getAttribute("aria-pressed")) === "true", "Enter on a point chooses its lead");
  check((await page.locator('.lead[aria-selected="true"]').count()) === 1, "the results panel follows the choice");
  const box = await page.locator(".river-svg").boundingBox();
  const pane = await page.locator(".river-layer").boundingBox();
  check(box && pane && box.width <= pane.width + 1, "the river fits the width of its pane");

  // ---- The Standard level: only the story and the river (ADR-0041 point 10) ----------------------
  check((await page.getByRole("tab").count()) === 2, "the Standard level shows two tabs, Story and River");
  await tab("Story").click();
  check((await page.locator(".story-end .btn", { hasText: "Route table" }).count()) === 0, "the story offers no Route table at the Standard level");
  await page.keyboard.press("ArrowRight");
  check((await tab("River").getAttribute("aria-selected")) === "true", "ArrowRight moves from Story to River");
  await page.keyboard.press("Home");
  check((await tab("Story").getAttribute("aria-selected")) === "true", "Home moves back to the story");
  await page.keyboard.press("End");
  check((await tab("River").getAttribute("aria-selected")) === "true", "End moves to the last tab");
  await page.goto(`${BASE}/?mock=1${trace(5)}`);
  await page.reload();
  await tab("River").waitFor();
  await page.waitForTimeout(300);
  check((await tab("River").getAttribute("aria-selected")) === "true", "the view chosen last opens the next trace");

  // ---- The Advanced level opens on the graph ----------------------------------------------------
  const adv = await fresh();
  await adv.addInitScript(() => localStorage.setItem("chaintrail-level", "advanced"));
  await adv.goto(`${BASE}/?mock=1${trace()}`);
  await adv.getByRole("tab", { name: "Graph", exact: true }).waitFor();
  await adv.waitForTimeout(500);
  check((await adv.getByRole("tab", { name: "Graph", exact: true }).getAttribute("aria-selected")) === "true", "at the Advanced level a trace opens on the graph");
  check((await adv.getByRole("tab").count()) === 5, "the Advanced level shows all five tabs");

  // ---- The timeline: when the money moved, one lane per point of the route ----------------------
  await adv.getByRole("tab", { name: "Timeline", exact: true }).click();
  await adv.locator(".timeline-svg").waitFor();
  check(/^On the way to .*: \d+ transfers? over /.test((await adv.locator(".timeline-lead").textContent()) ?? ""), "the timeline says the route's transfers and how long they took");
  check((await adv.locator(".timeline-lane").count()) >= 3, "one lane per point of the route");
  check((await adv.locator(".timeline-gap-text").count()) >= 1, "a long wait is written on the axis");
  const mark = adv.locator(".timeline-mark").first();
  await mark.focus();
  await adv.keyboard.press("Enter");
  await adv.waitForTimeout(200);
  check((await mark.getAttribute("aria-pressed")) === "true", "Enter on a transfer selects it");
  check((await adv.locator(".details h2").first().textContent()) === "Funds moved", "the details panel shows the transfer");
  await adv.getByRole("tab", { name: "Graph", exact: true }).click();

  // ---- The investigator board: the timeline or the route table under the graph (Advanced) -------
  check((await page.locator(".canvas-tools select").count()) === 0, "at the Standard level nothing is offered under the graph");
  await adv.locator(".canvas-tools select").selectOption("timeline");
  await adv.locator(".under-pane .timeline-svg").waitFor();
  check(await adv.locator(".graph-layer").isVisible(), "the graph and the timeline are seen at once");
  const bar = adv.getByRole("separator", { name: "Height of the view under the graph" });
  const before = Number(await bar.getAttribute("aria-valuenow"));
  await bar.focus();
  await adv.keyboard.press("ArrowUp");
  await adv.waitForTimeout(100);
  check(Number(await bar.getAttribute("aria-valuenow")) === before + 5, "the bar above it makes it taller from the keyboard");
  await adv.locator(".under-pane .timeline-mark").first().click();
  await adv.waitForTimeout(200);
  check((await adv.locator(".details h2").first().textContent()) === "Funds moved", "a transfer chosen under the graph is shown in the details");
  await adv.locator(".canvas-tools select").selectOption("route");
  await adv.locator(".under-pane .route-scroll").waitFor();
  check(await adv.locator(".under-pane .route-scroll").isVisible(), "the route table can be put under the graph instead");
  await adv.reload();
  await adv.locator(".canvas-tools select").waitFor();
  await adv.waitForTimeout(500);
  check((await adv.locator(".under-pane .route-scroll").count()) === 1, "the choice is kept for the next visit");

  // ---- An account trace that reaches an exchange: the short answer leads with it ---------------
  const acct = await fresh();
  await acct.goto(`${BASE}/?mock=1#/`);
  await acct.getByText("Tron: a USDT (TRC-20) payment followed onward").waitFor();
  await acct.locator("a.example", { hasText: "Tron: a USDT (TRC-20) payment followed onward" }).click();
  await acct.locator(".story-headline").waitFor();
  check(/reached addresses labelled or detected as exchanges/.test(await acct.locator(".story-headline").textContent()), "an exchange reached is the headline, named as labelled or detected");

  check(errors.length === 0, `no console errors${errors.length ? `: ${errors.slice(0, 2).join(" | ")}` : ""}`);
  await browser.close();
} finally {
  server.kill();
}
if (failures.length) {
  console.error(`\n${failures.length} problem(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("\nStory checks passed.");
