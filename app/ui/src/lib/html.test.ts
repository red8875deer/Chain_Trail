import { describe, expect, it } from "vitest";
import type { AccountTraceView, TraceView } from "../api/types";
import forward from "../../fixtures/btc_trace_forward.json";
import bridge from "../../fixtures/eth_trace_bridge.json";
import { HTML_POLICY, escapeHtml, renderHtml } from "./html";
import { type Block, type ReportDoc, traceReport } from "./report";

const when = new Date(1_764_100_000_000);
const doc = (blocks: Block[], title = "Case report: Test"): ReportDoc => ({ title, footer: "ChainTrail · footer", generatedAt: when, appVersion: null, blocks });

/** Every piece of text a block prints, in order. */
function texts(blocks: Block[]): string[] {
  return blocks.flatMap((b) => {
    switch (b.kind) {
      case "title":
      case "heading":
      case "text":
        return [b.text];
      case "fields":
        return b.rows.flatMap((r) => [r.label, r.value]);
      case "list":
        return b.items;
      case "table":
        return [...b.columns.map((c) => c.title), ...b.rows.flat()];
      case "note":
        return [b.title, b.text];
      case "pagebreak":
        return [];
    }
  });
}

/** The text between tags, with entities read back (what a browser shows). */
function shown(html: string): string {
  return html
    .replace(/<style>[\s\S]*?<\/style>/, "")
    .replace(/<[^>]+>/g, "\u0000")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

/** Every tag of the document (text is escaped, so each "<…>" is one). */
function tags(html: string): string[] {
  return html.replace(/<style>[\s\S]*?<\/style>/, "<style></style>").match(/<[^>]*>/g) ?? [];
}

/** The only tags the report is written with, attributes included. */
const TAG =
  /^<(!doctype html|html lang="en"|meta (charset|http-equiv|name)="[^"<>]*"( content="[^"<>]*")?|col style="width:[0-9.]+%"|hr class="page"|\/?(html|head|title|style|body|main|footer|h[1-4]|dl|dt|ul|li|table|colgroup|thead|tbody|tr|aside)|p( class="(small|bold|warn|note-title)")?|dd( class="mono")?|ul class="mono"|th scope="col"( class="right")?|td( class="(mono|right|mono right)")?|\/(p|dd|th|td))>$/;

describe("the HTML report", () => {
  const reports: [string, ReportDoc][] = [
    ["a Bitcoin trace", traceReport(forward as unknown as TraceView, { traceNote: "Checked with the victim.", caseTitle: "A case" }, when)],
    ["an Ethereum trace with bridge records", traceReport(bridge as unknown as AccountTraceView, {}, when)],
  ];

  it.each(reports)("says everything the report says, in the same order: %s", (_, report) => {
    const html = renderHtml(report);
    const text = shown(html);
    let at = 0;
    for (const want of texts(report.blocks)) {
      const found = text.indexOf(want, at);
      expect(found, want.slice(0, 60)).toBeGreaterThanOrEqual(at);
      at = found + want.length;
    }
    // And the line the PDF prints under every page.
    expect(text.indexOf(report.footer)).toBeGreaterThan(at - 1);
  });

  it.each(reports)("is one well-formed document with a heading for every heading: %s", (_, report) => {
    const html = renderHtml(report);
    expect(html.startsWith("<!doctype html>\n<html lang=\"en\">")).toBe(true);
    expect(html.trimEnd().endsWith("</html>")).toBe(true);
    const count = (re: RegExp) => html.match(re)?.length ?? 0;
    const of = (kind: Block["kind"]) => report.blocks.filter((b) => b.kind === kind).length;
    expect(count(/<h1>/g)).toBe(of("title"));
    expect(count(/<h[234]>/g)).toBe(of("heading"));
    expect(count(/<table>/g)).toBe(of("table"));
    expect(count(/<aside>/g)).toBe(of("note"));
    expect(count(/<dl>/g)).toBe(of("fields"));
    expect(count(/<hr class="page">/g)).toBe(of("pagebreak"));
    // Every tag that opens closes.
    for (const tag of ["html", "head", "body", "main", "footer", "table", "thead", "tbody", "tr", "td", "th", "dl", "dt", "dd", "ul", "li", "aside", "p", "h1", "h2", "h3", "h4", "title", "style"])
      expect(count(new RegExp(`<${tag}[ >]`, "g")), tag).toBe(count(new RegExp(`</${tag}>`, "g")));
    expect(html).toContain(`<title>${escapeHtml(report.title)}</title>`);
  });

  it("writes headings one level under the title, and keeps the table's columns", () => {
    const html = renderHtml(
      doc([
        { kind: "title", text: "T" },
        { kind: "heading", level: 1, text: "One" },
        { kind: "heading", level: 2, text: "Two" },
        { kind: "heading", level: 3, text: "Three" },
        { kind: "text", text: "plain" },
        { kind: "text", text: "careful", style: "warn" },
        { kind: "text", text: "fine print", style: "small" },
        {
          kind: "table",
          columns: [
            { title: "Id", width: 0.25, mono: true },
            { title: "Amount", width: 0.75, right: true },
          ],
          rows: [["abc", "1.5 BTC"]],
        },
        { kind: "list", items: ["a", "b"], mono: true },
        { kind: "fields", rows: [{ label: "Address", value: "bc1q", mono: true }] },
        { kind: "pagebreak" },
      ]),
    );
    expect(html).toContain("<h1>T</h1>\n<h2>One</h2>\n<h3>Two</h3>\n<h4>Three</h4>\n<p>plain</p>\n<p class=\"warn\">careful</p>\n<p class=\"small\">fine print</p>");
    expect(html).toContain('<colgroup><col style="width:25.00%"><col style="width:75.00%"></colgroup>');
    expect(html).toContain('<thead><tr><th scope="col">Id</th><th scope="col" class="right">Amount</th></tr></thead>');
    expect(html).toContain('<tr><td class="mono">abc</td><td class="right">1.5 BTC</td></tr>');
    expect(html).toContain('<ul class="mono">\n<li>a</li>\n<li>b</li>\n</ul>');
    expect(html).toContain('<dt>Address</dt><dd class="mono">bc1q</dd>');
  });

  it("never lets a note, a label or a title become markup", () => {
    const hostile = `</p><script>alert(1)</script><img src=x onerror="alert(2)"> & 'quoted' <a href="javascript:alert(3)">x</a>`;
    const html = renderHtml(
      doc(
        [
          { kind: "title", text: hostile },
          { kind: "heading", level: 2, text: hostile },
          { kind: "text", text: hostile },
          { kind: "note", title: hostile, text: hostile },
          { kind: "list", items: [hostile] },
          { kind: "fields", rows: [{ label: hostile, value: hostile }] },
          { kind: "table", columns: [{ title: hostile, width: 1 }], rows: [[hostile]] },
        ],
        hostile,
      ),
    );
    // Shown as written, everywhere it was put...
    expect(shown(html).split(hostile).length - 1).toBe(11);
    // ...and nowhere as a tag or an attribute: the document has only its own tags.
    for (const t of tags(html)) expect(t).toMatch(TAG);
    expect(html).not.toMatch(/<script|<img|<a[\s>]/i);
    expect(html.match(/&lt;script&gt;alert\(1\)&lt;\/script&gt;/g)).toHaveLength(11);
    expect(escapeHtml(`<&>"'`)).toBe("&lt;&amp;&gt;&quot;&#39;");
  });

  it("loads nothing and runs nothing", () => {
    const html = renderHtml(reports[0]![1]);
    expect(html).toContain(`<meta http-equiv="Content-Security-Policy" content="${HTML_POLICY}">`);
    expect(HTML_POLICY).toContain("default-src 'none'");
    expect(HTML_POLICY).not.toMatch(/script-src|https?:|\*/);
    // No script, no link out, no image, no font or other file: only the tags above, and
    // styles that fetch nothing.
    for (const report of reports) for (const t of tags(renderHtml(report[1]))) expect(t).toMatch(TAG);
    const style = /<style>([\s\S]*?)<\/style>/.exec(html)![1]!;
    expect(style).not.toMatch(/url\(|@import|expression\(|https?:/i);
  });

  it("keeps line breaks, and marks page breaks for print", () => {
    const html = renderHtml(doc([{ kind: "note", title: "Investigator's note", text: "first line\nsecond line" }, { kind: "pagebreak" }]));
    expect(html).toContain("<p>first line\nsecond line</p>");
    expect(html).toMatch(/white-space: pre-wrap/);
    expect(html).toMatch(/hr\.page \{ break-after: page;/);
    expect(html).toMatch(/@page \{ size: A4;/);
  });
});
