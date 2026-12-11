#!/usr/bin/env node
// Browser checks of the glossary and of Standard/Advanced view (ADR-0036 stage 4) in mock mode
// (no network): the glossary lists its words by section, filters them, opens at the word a
// link names with that word's rule printed under it, and follows "See also"; the switch in the
// top bar is remembered, shows rule ids and a page's data source only in Advanced view, and
// leaves a page's own content as it was. Run after `npm run build`:  npm run e2e

import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const PORT = 4181;
const BASE = `http://127.0.0.1:${PORT}`;
const TXID = "fc78327d4e46dac01dc313067b1ac7f274cdb3a07ea9f28f6f71473145f1b264";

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
  // These checks are about the graph: open traces on it, as a returning user who chose it would (ADR-0041).
  await page.addInitScript(() => localStorage.setItem("chaintrail-board-view", "graph"));
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  const inView = (selector) =>
    page.$eval(selector, (e) => {
      const r = e.getBoundingClientRect();
      return r.bottom > 0 && r.top < window.innerHeight;
    });
  const level = () => page.getByRole("switch", { name: "Advanced" });

  // The whole glossary, by section, reached from the top bar.
  await page.goto(`${BASE}/?mock=1#/`);
  await page.getByRole("link", { name: "Glossary", exact: true }).click();
  await page.waitForSelector(".glossary-entry");
  const all = await page.$$eval(".glossary-entry", (els) => els.length);
  check(all >= 50, `the glossary lists its words (${all})`);
  check((await page.$$eval(".glossary-group h2", (els) => els.length)) === 6, "in six sections");
  check(
    (await page.getByRole("link", { name: "Glossary", exact: true }).getAttribute("aria-current")) === "page",
    "the top bar marks the glossary as the page shown",
  );
  check(!(await page.$(".glossary-entry.current")), "no word is picked out when none was asked for");

  // Finding a word.
  await page.getByLabel("Find a word").fill("peel");
  const peel = await page.$$eval(".glossary-entry h3", (els) => els.map((e) => e.textContent));
  check(peel.includes("Peel chain") && peel.length < all, `typing filters the words (${peel.length} for "peel")`);
  await page.getByLabel("Find a word").fill("zzzz");
  check(
    (await page.$$(".glossary-entry")).length === 0 && (await page.getByText("No word matches.").count()) === 1,
    "and says when none matches",
  );
  await page.getByLabel("Find a word").fill("whirlpool");
  check(
    (await page.$$eval(".glossary-entry h3", (els) => els.map((e) => e.textContent))).includes("CoinJoin"),
    "a word is found by a rule behind it",
  );

  // A link to one word opens the page at it, with its rule as the engine lists it.
  await page.goto(`${BASE}/?mock=1#/glossary/change`);
  await page.waitForSelector("#term-change.current");
  check(await inView("#term-change"), "a link to a word opens the glossary at that word");
  const change = await page.$eval("#term-change", (e) => e.textContent);
  check(
    (await page.$eval("#term-change details", (d) => d.open)) &&
      change.includes("Address reuse (weight 0.95)") &&
      change.includes("What it does not establish") &&
      change.includes("TRACING.md §3.2"),
    "with the rule that decides it: thresholds, limits and where the method is written",
  );
  check(!(await page.$(".rule-id")), "Standard view shows no rule ids");

  // "See also" goes to the other word.
  await page.locator("#term-change").getByRole("link", { name: "Peel chain" }).click();
  await page.waitForSelector("#term-peel-chain.current");
  check(
    (await page.evaluate(() => location.hash)) === "#/glossary/peel-chain" &&
      (await inView("#term-peel-chain")) &&
      !(await page.$("#term-change.current")),
    "“See also” opens the other word",
  );
  await page.goBack();
  await page.waitForSelector("#term-change.current");
  check(await inView("#term-change"), "and Back returns to the first");

  // A word that does not exist says so and shows everything.
  await page.goto(`${BASE}/?mock=1#/glossary/no-such-word`);
  await page.waitForSelector(".glossary-entry");
  check((await page.getByText("There is no entry “no-such-word”.").count()) === 1, "an unknown word says so");

  // Advanced view: a switch, remembered, that adds rule ids here.
  await page.goto(`${BASE}/?mock=1#/glossary/change`);
  await page.waitForSelector("#term-change.current");
  check((await level().getAttribute("aria-checked")) === "false", "the Advanced switch starts off");
  await level().focus();
  await page.keyboard.press("Space");
  check((await level().getAttribute("aria-checked")) === "true", "and turns on from the keyboard");
  check(
    (await page.$$eval("#term-change .rule-id", (els) => els.map((e) => e.textContent))).includes("change"),
    "Advanced view shows each rule's id",
  );
  check(
    (await page.$eval("#term-change", (e) => e.textContent.replace(/\s*· rule id change/, ""))) === change,
    "and nothing else about the word changes",
  );
  await page.reload();
  await page.waitForSelector("#term-change.current");
  check((await level().getAttribute("aria-checked")) === "true", "the choice is remembered");

  // A looked-up page says where its data came from only in Advanced view; its content is the same.
  // ("Why am I seeing this?" gains its rule ids in Advanced view, so it is left out here.)
  const content = () =>
    page.$$eval(".page-inner .panel", (els) =>
      els
        .map((e) => {
          const copy = e.cloneNode(true);
          for (const why of copy.querySelectorAll(".why")) why.remove();
          return copy.textContent;
        })
        .join("\n"),
    );
  await page.goto(`${BASE}/?mock=1#/tx/${TXID}`);
  await page.waitForSelector(".source-line");
  check(
    /^Data source: .+\. Received \d{4}-\d\d-\d\d \d\d:\d\d UTC/.test(await page.$eval(".source-line", (e) => e.textContent)),
    "Advanced view names a page's data source and when it was received",
  );
  const advancedContent = await content();
  await level().click();
  check((await level().getAttribute("aria-checked")) === "false", "the switch turns off again");
  check(!(await page.$(".source-line")), "Standard view leaves the data source out");
  check((await content()) === advancedContent, "the page's own content is the same in both views");
  check((await page.evaluate(() => localStorage.getItem("chaintrail-level"))) === null, "Standard view leaves nothing stored");

  // A word on a page opens its meaning there, and its link goes to the glossary.
  await page.locator(".page-inner .term").first().click();
  await page.waitForSelector(".term-pop");
  const target = await page.$eval(".term-pop a", (a) => a.getAttribute("href"));
  await page.click(".term-pop a");
  await page.waitForSelector(".glossary-entry.current");
  check((await page.evaluate(() => location.hash)) === target, "a word's meaning links to its glossary entry");
  check(!(await page.$(".term-pop")), "and closes when the link is followed");

  check(errors.length === 0, `no console errors${errors.length ? `: ${errors.slice(0, 2).join(" | ")}` : ""}`);
  await browser.close();
} finally {
  server.kill();
}
if (failures.length) {
  console.error(`\n${failures.length} problem(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("\nGlossary checks passed.");
