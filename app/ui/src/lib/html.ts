// Writes a report (`report.ts`) as one HTML file (ADR-0036 stage 5): the same blocks as the
// PDF (`pdf.ts`), in the same order, so the two say the same thing.
//
// The file stands alone: its styles are in it, it loads nothing and runs nothing (a
// Content-Security-Policy in the file forbids both, so it can be opened offline and filed as
// it is). Every piece of text is escaped before it is written: notes are the investigator's
// words and labels come from third parties, and neither may ever become markup.

import type { Block, ReportDoc, TextStyle } from "./report";

/** Text as HTML text: nothing in it can start a tag, an entity or an attribute. */
export function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");
}

/** Nothing is fetched and nothing runs: only the file's own styles apply. */
export const HTML_POLICY = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

// Print-like on screen and on paper; line breaks inside a text are kept (`pre-wrap`).
const STYLE = `
:root { color-scheme: light; }
* { box-sizing: border-box; }
body { margin: 0; background: #f3f3f5; color: #17171c; font: 15px/1.5 system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif; }
main { max-width: 980px; margin: 0 auto; padding: 32px 40px 24px; background: #fff; }
footer { max-width: 980px; margin: 0 auto; padding: 12px 40px 32px; background: #fff; color: #55555c; font-size: 12.5px; border-top: 1px solid #c7c7cc; }
h1 { font-size: 26px; line-height: 1.25; margin: 0 0 10px; }
h2 { font-size: 20px; margin: 30px 0 8px; padding-bottom: 4px; border-bottom: 1px solid #c7c7cc; }
h3 { font-size: 16.5px; margin: 22px 0 6px; }
h4 { font-size: 15px; margin: 16px 0 4px; }
p, li, dd, dt, td, th { white-space: pre-wrap; overflow-wrap: anywhere; }
p { margin: 0 0 8px; }
p.small { font-size: 13px; color: #55555c; }
p.bold { font-weight: 700; }
p.warn { font-weight: 700; color: #9e1c0d; border-left: 4px solid #9e1c0d; padding-left: 10px; }
.mono { font-family: ui-monospace, "SFMono-Regular", Menlo, Consolas, "Liberation Mono", monospace; font-size: 13px; }
dl { display: grid; grid-template-columns: minmax(120px, 24%) 1fr; gap: 3px 14px; margin: 0 0 10px; }
dt { color: #55555c; font-size: 13px; }
dd { margin: 0; }
ul { margin: 0 0 10px; padding-left: 22px; }
table { width: 100%; border-collapse: collapse; margin: 0 0 12px; table-layout: fixed; font-size: 13.5px; }
th, td { text-align: left; vertical-align: top; padding: 5px 7px; border-bottom: 1px solid #c7c7cc; }
th { background: #ebebef; font-size: 12.5px; }
th.right, td.right { text-align: right; }
aside { margin: 0 0 12px; padding: 9px 12px; background: #f7f2e0; border-left: 4px solid #99781f; }
aside p.note-title { font-size: 12.5px; font-weight: 700; color: #55555c; margin-bottom: 4px; }
aside p:last-child { margin-bottom: 0; }
hr.page { border: 0; border-top: 2px solid #c7c7cc; margin: 34px 0 0; }
@media (max-width: 640px) {
  main, footer { padding-left: 16px; padding-right: 16px; }
  dl { grid-template-columns: 1fr; gap: 0; }
  dd { margin-bottom: 6px; }
}
@page { size: A4; margin: 16mm 15mm 18mm; }
@media print {
  body { background: #fff; font-size: 10.5pt; }
  .mono { font-size: 8.5pt; }
  main, footer { max-width: none; padding-left: 0; padding-right: 0; }
  hr.page { break-after: page; visibility: hidden; margin: 0; }
  h2, h3, h4 { break-after: avoid; }
  tr, aside, li { break-inside: avoid; }
  thead { display: table-header-group; }
}
`;

const cls = (...names: (string | false | undefined)[]) => {
  const c = names.filter(Boolean).join(" ");
  return c ? ` class="${c}"` : "";
};

const styleClass = (s: TextStyle | undefined) => (s && s !== "normal" ? s : undefined);

function block(b: Block): string {
  switch (b.kind) {
    case "title":
      return `<h1>${escapeHtml(b.text)}</h1>`;
    case "heading": {
      // The title is the page's h1; the report's levels follow it.
      const h = `h${b.level + 1}`;
      return `<${h}>${escapeHtml(b.text)}</${h}>`;
    }
    case "text":
      return `<p${cls(styleClass(b.style))}>${escapeHtml(b.text)}</p>`;
    case "fields":
      return `<dl>\n${b.rows.map((r) => `<dt>${escapeHtml(r.label)}</dt><dd${cls(r.mono && "mono")}>${escapeHtml(r.value)}</dd>`).join("\n")}\n</dl>`;
    case "list":
      return `<ul${cls(b.mono && "mono")}>\n${b.items.map((i) => `<li>${escapeHtml(i)}</li>`).join("\n")}\n</ul>`;
    case "table": {
      const total = b.columns.reduce((s, c) => s + c.width, 0) || 1;
      const cols = b.columns.map((c) => `<col style="width:${((c.width / total) * 100).toFixed(2)}%">`).join("");
      const head = b.columns.map((c) => `<th scope="col"${cls(c.right && "right")}>${escapeHtml(c.title)}</th>`).join("");
      const rows = b.rows
        .map((r) => `<tr>${r.map((cell, i) => `<td${cls(b.columns[i]?.mono && "mono", b.columns[i]?.right && "right")}>${escapeHtml(cell)}</td>`).join("")}</tr>`)
        .join("\n");
      return `<table>\n<colgroup>${cols}</colgroup>\n<thead><tr>${head}</tr></thead>\n<tbody>\n${rows}\n</tbody>\n</table>`;
    }
    case "note":
      return `<aside>\n<p class="note-title">${escapeHtml(b.title)}</p>\n<p>${escapeHtml(b.text)}</p>\n</aside>`;
    case "pagebreak":
      return `<hr class="page">`;
  }
}

/** The report as a complete HTML document. */
export function renderHtml(doc: ReportDoc): string {
  const made = doc.generatedAt.toISOString();
  return [
    "<!doctype html>",
    `<html lang="en">`,
    "<head>",
    `<meta charset="utf-8">`,
    `<meta http-equiv="Content-Security-Policy" content="${HTML_POLICY}">`,
    `<meta name="viewport" content="width=device-width, initial-scale=1">`,
    `<meta name="generator" content="ChainTrail${doc.appVersion ? ` ${escapeHtml(doc.appVersion)}` : ""}">`,
    `<meta name="date" content="${escapeHtml(made)}">`,
    `<title>${escapeHtml(doc.title)}</title>`,
    `<style>${STYLE}</style>`,
    "</head>",
    "<body>",
    "<main>",
    ...doc.blocks.map(block),
    "</main>",
    `<footer><p>${escapeHtml(doc.footer)}</p></footer>`,
    "</body>",
    "</html>",
    "",
  ].join("\n");
}
