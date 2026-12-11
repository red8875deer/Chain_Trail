#!/usr/bin/env node
// Browser checks of the first run without a setup wall (ADR-0040) in mock mode with
// `&nokey=1` (Ethereum answers as before an Alchemy key is saved): the start page says what
// can be traced now and offers the key in place; a trace that needs the key shows its setup
// where the trace stopped (one card, no trip to Settings), takes a pasted endpoint address,
// and runs by itself once the key is saved; Bitcoin and Tron never ask. Run after
// `npm run build`:  npm run e2e

import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const PORT = 4182;
const BASE = `http://127.0.0.1:${PORT}`;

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
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });

  // The start page: what works now, and the one key the rest needs.
  await page.goto(`${BASE}/?mock=1&nokey=1#/`);
  await page.waitForSelector(".readiness-list");
  const states = await page.$$eval(".readiness-list .readiness-state", (els) => els.map((e) => e.textContent));
  check(
    JSON.stringify(states) === JSON.stringify(["Ready", "Ready", "Needs one free key"]),
    `Bitcoin and Tron are ready, Ethereum needs a key (${states.join(", ")})`,
  );
  check((await page.locator(".example-note").count()) === 1, "the Ethereum example says it needs the key");
  const example = await page.locator("a.example", { hasText: "Exchange 10" }).getAttribute("href");
  await page.getByRole("button", { name: "Set it up now" }).click();
  check((await page.locator("#ready-setup .key-setup").count()) === 1, "the key's setup opens on the start page");

  // A trace that needs the key: its setup where the trace stopped, then the trace by itself.
  await page.goto(`${BASE}/?mock=1&nokey=1${example}`);
  await page.waitForSelector(".key-setup");
  check((await page.locator(".key-setup").count()) === 1, "one key setup where the trace stopped");
  check(!(await page.$(".key-setup + .error, .error[role=alert]")), "no error box beside it");
  await page.fill(".key-setup input", "https://eth-mainnet.g.alchemy.com/v2/abcdefghijklmnopqrstuvwxyz123456");
  await page.getByRole("button", { name: "Save and continue" }).click();
  await page.waitForFunction(() => !document.querySelector(".key-setup input"), null, { timeout: 15000 }).catch(() => null);
  const stillAsks = await page.locator(".key-setup input").count();
  check(stillAsks === 0, "a pasted endpoint address is taken and the setup closes");
  await page.waitForFunction(() => /endpoint|lead/i.test(document.querySelector(".side-scroll")?.textContent ?? ""), null, {
    timeout: 15000,
  }).catch(() => null);
  const side = (await page.textContent(".side-scroll")) ?? "";
  check(/lead/i.test(side), "the trace ran by itself once the key was saved");

  // The start page now says Ethereum is ready (the key is kept for this page in demo mode).
  await page.evaluate(() => (location.hash = "#/"));
  await page.waitForSelector(".readiness-list");
  const after = await page.$$eval(".readiness-list .readiness-state", (els) => els.map((e) => e.textContent));
  check(after[2] === "Ready", `Ethereum is ready after the key (${after.join(", ")})`);

  check(errors.length === 0, `no console errors${errors.length ? `: ${errors.slice(0, 2).join(" | ")}` : ""}`);
  await browser.close();
} finally {
  server.kill();
}
if (failures.length) {
  console.error(`\n${failures.length} problem(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("\nKey setup checks passed.");
