#!/usr/bin/env node
// Browser checks of the Accuracy page (ADR-0040) in mock mode (no network): reached from the
// top bar, it has one h1, the three marks, a card for every measured row with its counts as
// measured, never a percentage the measurement withheld, the facts checks and the list of what
// is not measured; a link to one row opens the page at it; a lead's "Why am I seeing this?"
// says how its rule did where it was tested and links to that test. Its numbers are checked
// against the generated files, so a stale copy fails here too. Run after `npm run build`.

import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const PORT = 4183;
const BASE = `http://127.0.0.1:${PORT}`;
// A recorded Bitcoin trace whose leads include a service stopped by its activity.
const LARGE = "f4184fc596403b9d638783cf57adfe4c75c605f6356fbc91338530e9831e9e16";
const rates = JSON.parse(readFileSync(join(root, "src/lib/errorRates.json"), "utf8"));
const checks = JSON.parse(readFileSync(join(root, "src/lib/factChecks.json"), "utf8"));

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

  await page.goto(`${BASE}/?mock=1#/`);
  await page.getByRole("link", { name: "Accuracy", exact: true }).click();
  await page.waitForSelector(".acc-row");
  check((await page.locator("h1").count()) === 1, "the page has one h1");
  check((await page.locator(".acc-kinds .basis").count()) === 3, "it shows the three marks: fact, inferred, label");
  const cards = await page.$$eval(".acc-row", (els) => els.map((e) => ({ id: e.id, text: e.textContent ?? "" })));
  check(cards.length === rates.rows.length, `a card for every measured row (${cards.length} of ${rates.rows.length})`);
  for (const row of rates.rows) {
    const card = cards.find((c) => c.id === `acc-${row.id}`);
    if (!card) {
      check(false, `${row.id}: no card`);
      continue;
    }
    check(card.text.includes(`${row.n - row.errors} of ${row.n}`), `${row.id}: its counts as measured`);
    if (row.rate === null) check(!/\d%/.test(card.text.split("The full measurement")[0]), `${row.id}: no percentage where none was printed`);
    else check(card.text.includes(`${row.rate.errors_pct}%`), `${row.id}: the printed rate`);
  }
  const total = checks.sets.reduce((a, s) => a + s.traces, 0);
  const facts = await page.locator("#acc-facts").locator("..").textContent();
  check(facts.includes(`${total} recorded traces`), `the facts checks give the set's size (${total})`);
  check(facts.includes("One wrong fact stops the release"), "and say a wrong fact stops a release");
  check((await page.$$(".acc-not dt")).length === rates.not_measured.length, "every decision not measured is listed");

  // A link to one row opens the page at it.
  const id = rates.rows[1].id;
  await page.goto(`${BASE}/?mock=1#/accuracy/${id}`);
  await page.waitForSelector(".acc-row.current");
  check((await page.$eval(".acc-row.current", (e) => e.id)) === `acc-${id}`, "a link to a row marks that row");
  check(
    await page.$eval(".acc-row.current", (e) => {
      const r = e.getBoundingClientRect();
      return r.top >= -2 && r.top < window.innerHeight;
    }),
    "and scrolls it into view",
  );
  check(await page.$eval(".acc-row.current .acc-detail", (d) => d.open), "with its full measurement open");

  // A lead stopped by a tested rule says how that rule did, and links to the test.
  await page.goto(`${BASE}/?mock=1#/trace?txid=${LARGE}&vout=0&dir=forward&run=1`);
  await page.waitForSelector(".lead");
  let found = false;
  for (let i = 0; i < (await page.$$(".lead")).length && !found; i++) {
    await (await page.$$(".lead"))[i].click();
    await page.waitForTimeout(300);
    if (!(await page.$(".details .acc-tested"))) continue;
    found = true;
    await page.$eval(".details .why summary", (s) => s.click());
    const text = await page.$eval(".details .acc-tested", (e) => e.textContent ?? "");
    check(text.includes("not the chance that this lead is right"), "the Why box says a test is not this lead's chance");
    const href = await page.$eval(".details .acc-tested a", (a) => a.getAttribute("href"));
    await page.click(".details .acc-tested a");
    await page.waitForSelector(".acc-row.current");
    check((await page.evaluate(() => location.hash)) === href, "and links to the test on the Accuracy page");
  }
  check(found, "a lead of the recorded trace shows how its rule did where it was tested");

  check(errors.length === 0, `no console errors${errors.length ? `: ${errors.slice(0, 2).join(" | ")}` : ""}`);
  await browser.close();
} finally {
  server.kill();
}
if (failures.length) {
  console.error(`\n${failures.length} problem(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("\nAccuracy checks passed.");
