// Writes an Excel workbook (.xlsx, Office Open XML) with no dependency (ADR-0037): the
// sheets' XML, zipped without compression. Only what ChainTrail's exports need: text and
// number cells, a few styles, column widths, a frozen header row with a filter, merged cells,
// row heights for wrapped text and page breaks.
//
// Text is always written as text (an inline string): a cell never holds a formula, so label
// data and notes cannot run in a spreadsheet (the CSV has to prefix them instead), and an
// amount written as text keeps every digit (a spreadsheet number keeps 15). No character is
// dropped: those XML cannot hold are written as their code point ("U+0001"), and a text over
// Excel's limit for a cell is cut with a note that says so.

/** How a cell looks. */
export type CellStyle = "plain" | "header" | "wrap" | "bold" | "warn" | "title" | "heading" | "small" | "mono" | "note" | "label";

export interface CellObject {
  v: string | number;
  style?: CellStyle;
  /** Spans this many columns (merged), counted from its own. */
  span?: number;
}

export type Cell = string | number | null | CellObject;

export interface Sheet {
  /** At most 31 characters, none of []:*?/\ (made so by `safeSheetName`). */
  name: string;
  /** Column widths, in characters (others: 10). */
  widths?: number[];
  rows: Cell[][];
  /** The first row is a header: bold, frozen, with a filter over the table. */
  header?: boolean;
  /** Rows before which a printed page breaks (0-based row indexes). */
  breaks?: number[];
  /** Printed landscape, fitted to the page width. */
  landscape?: boolean;
  /** Row heights for wrapped text (a spreadsheet does not always size them itself). */
  fitRows?: boolean;
}

export interface WorkbookMeta {
  title: string;
  created: Date;
}

/** Excel holds at most this many characters in a cell. */
export const CELL_MAX = 32767;

const STYLE_INDEX: Record<CellStyle, number> = {
  plain: 0,
  header: 1,
  wrap: 2,
  bold: 3,
  warn: 4,
  title: 5,
  heading: 6,
  small: 7,
  mono: 8,
  note: 9,
  label: 10,
};

const WRAPPED = new Set<CellStyle>(["header", "wrap", "bold", "warn", "title", "heading", "small", "mono", "note", "label"]);

/** Text as it can stand in XML: escaped, characters XML cannot hold written as code points,
 * and Excel's own escapes ("_x0041_") kept literal. */
export function xmlText(s: string): string {
  let out = "";
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length) {
      const d = s.charCodeAt(i + 1);
      if (d >= 0xdc00 && d <= 0xdfff) {
        out += s.slice(i, i + 2);
        i++;
        continue;
      }
    }
    const invalid = (c < 0x20 && c !== 0x09 && c !== 0x0a && c !== 0x0d) || (c >= 0xd800 && c <= 0xdfff) || c === 0xfffe || c === 0xffff;
    if (invalid) out += `U+${c.toString(16).toUpperCase().padStart(4, "0")}`;
    else if (c === 0x26) out += "&amp;";
    else if (c === 0x3c) out += "&lt;";
    else if (c === 0x3e) out += "&gt;";
    else if (c === 0x22) out += "&quot;";
    else if (c === 0x0d) out += "&#13;";
    else out += s.charAt(i);
  }
  // A literal "_x0041_" would be read back as "A".
  return out.replace(/_(x[0-9A-Fa-f]{4}_)/g, "_x005F_$1");
}

/** A text that fits a cell: cut, with a note, when it is longer than Excel takes. */
export function fitCell(s: string, more = "the JSON export has it in full"): string {
  if (s.length <= CELL_MAX) return s;
  const tail = (n: number) => ` … (cut here: ${n} more characters; ${more})`;
  let keep = CELL_MAX - tail(s.length).length;
  // Never split a surrogate pair.
  if (keep > 0 && s.charCodeAt(keep - 1) >= 0xd800 && s.charCodeAt(keep - 1) <= 0xdbff) keep--;
  return s.slice(0, keep) + tail(s.length - keep);
}

/** "A", "B", …, "Z", "AA", … for a 0-based column. */
export function columnName(i: number): string {
  let s = "";
  for (let n = i + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s;
}

/** A sheet name Excel accepts, unique among `taken` (which it is added to). */
export function safeSheetName(name: string, taken: Set<string>): string {
  const base = name.replace(/[[\]:*?/\\]/g, " ").replace(/^'+|'+$/g, "").trim().slice(0, 31) || "Sheet";
  let out = base;
  for (let k = 2; taken.has(out.toLowerCase()); k++) out = `${base.slice(0, 31 - String(k).length - 1)} ${k}`;
  taken.add(out.toLowerCase());
  return out;
}

function cellOf(c: Cell): CellObject | null {
  if (c === null || c === "") return null;
  return typeof c === "object" ? c : { v: c };
}

/** Lines a text takes in a column this many characters wide (a rough measure). */
function linesIn(text: string, width: number): number {
  const per = Math.max(1, Math.floor(width * 1.1));
  return text.split("\n").reduce((n, line) => n + Math.max(1, Math.ceil(line.length / per)), 0);
}

const LINE_PT = 15;
/** Excel takes rows up to 409 points high. */
const MAX_ROW_PT = 409;

function sheetXml(sheet: Sheet): string {
  const width = (i: number) => sheet.widths?.[i] ?? 10;
  const merges: string[] = [];
  let maxCol = 0;
  const rowsXml = sheet.rows
    .map((row, r) => {
      let height = 1;
      const cells = row
        .map((raw, col) => {
          const c = cellOf(raw);
          if (!c) return "";
          const ref = `${columnName(col)}${r + 1}`;
          const span = Math.max(1, c.span ?? 1);
          maxCol = Math.max(maxCol, col + span - 1);
          if (span > 1) merges.push(`${ref}:${columnName(col + span - 1)}${r + 1}`);
          const style = sheet.header && r === 0 ? "header" : (c.style ?? "plain");
          const s = STYLE_INDEX[style] ? ` s="${STYLE_INDEX[style]}"` : "";
          if (typeof c.v === "number") {
            if (!Number.isFinite(c.v)) throw new Error(`not a finite number in ${ref}`);
            return `<c r="${ref}"${s}><v>${c.v}</v></c>`;
          }
          const text = fitCell(c.v);
          if (sheet.fitRows && WRAPPED.has(style)) {
            let w = 0;
            for (let k = 0; k < span; k++) w += width(col + k);
            height = Math.max(height, linesIn(text, w));
          }
          return `<c r="${ref}"${s} t="inlineStr"><is><t xml:space="preserve">${xmlText(text)}</t></is></c>`;
        })
        .join("");
      const ht = sheet.fitRows && height > 1 ? ` ht="${Math.min(MAX_ROW_PT, height * LINE_PT)}" customHeight="1"` : "";
      return `<row r="${r + 1}"${ht}>${cells}</row>`;
    })
    .join("");
  const cols = sheet.widths?.length
    ? `<cols>${sheet.widths.map((w, i) => `<col min="${i + 1}" max="${i + 1}" width="${w}" customWidth="1"/>`).join("")}</cols>`
    : "";
  const header = sheet.header && sheet.rows.length > 0;
  const lastCol = columnName(Math.max(0, (sheet.rows[0]?.length ?? 1) - 1));
  const pane = header ? `<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/><selection pane="bottomLeft" activeCell="A2" sqref="A2"/>` : "";
  const sheetPr = sheet.landscape ? `<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>` : "";
  const dim = `<dimension ref="A1:${columnName(maxCol)}${Math.max(1, sheet.rows.length)}"/>`;
  const filter = header ? `<autoFilter ref="A1:${lastCol}${sheet.rows.length}"/>` : "";
  const merged = merges.length ? `<mergeCells count="${merges.length}">${merges.map((m) => `<mergeCell ref="${m}"/>`).join("")}</mergeCells>` : "";
  const margins = `<pageMargins left="0.5" right="0.5" top="0.6" bottom="0.6" header="0.3" footer="0.3"/>`;
  const setup = sheet.landscape ? `<pageSetup paperSize="9" orientation="landscape" fitToWidth="1" fitToHeight="0"/>` : "";
  const breaks = (sheet.breaks ?? []).filter((b) => b > 0);
  const rowBreaks = breaks.length
    ? `<rowBreaks count="${breaks.length}" manualBreakCount="${breaks.length}">${breaks.map((b) => `<brk id="${b}" max="16383" man="1"/>`).join("")}</rowBreaks>`
    : "";
  // Amounts are text on purpose: no "number stored as text" marks on them.
  const ignored = `<ignoredErrors><ignoredError sqref="A1:${columnName(Math.max(maxCol, 0))}${Math.max(1, sheet.rows.length)}" numberStoredAsText="1"/></ignoredErrors>`;
  return (
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n` +
    `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">` +
    `${sheetPr}${dim}<sheetViews><sheetView workbookViewId="0">${pane}</sheetView></sheetViews><sheetFormatPr defaultRowHeight="15"/>${cols}` +
    `<sheetData>${rowsXml}</sheetData>${filter}${merged}${margins}${setup}${rowBreaks}${ignored}</worksheet>`
  );
}

const STYLES = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="7">
<font><sz val="11"/><name val="Calibri"/><family val="2"/></font>
<font><b/><sz val="11"/><name val="Calibri"/><family val="2"/></font>
<font><b/><sz val="11"/><color rgb="FF9E1C0D"/><name val="Calibri"/><family val="2"/></font>
<font><b/><sz val="16"/><name val="Calibri"/><family val="2"/></font>
<font><b/><sz val="13"/><name val="Calibri"/><family val="2"/></font>
<font><sz val="10"/><color rgb="FF55555C"/><name val="Calibri"/><family val="2"/></font>
<font><sz val="10"/><name val="Consolas"/><family val="3"/></font>
</fonts>
<fills count="4">
<fill><patternFill patternType="none"/></fill>
<fill><patternFill patternType="gray125"/></fill>
<fill><patternFill patternType="solid"><fgColor rgb="FFEBEBEF"/><bgColor indexed="64"/></patternFill></fill>
<fill><patternFill patternType="solid"><fgColor rgb="FFF7F2E0"/><bgColor indexed="64"/></patternFill></fill>
</fills>
<borders count="2">
<border><left/><right/><top/><bottom/><diagonal/></border>
<border><left/><right/><top/><bottom style="thin"><color rgb="FFC7C7CC"/></bottom><diagonal/></border>
</borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="11">
<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
<xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="2" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="3" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="4" fillId="0" borderId="1" xfId="0" applyFont="1" applyBorder="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="5" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="6" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="0" fillId="3" borderId="0" xfId="0" applyFill="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="0" fontId="5" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
</cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
</styleSheet>`;

function workbookXml(names: string[], sheets: Sheet[]): string {
  const defined = sheets
    .map((s, i) =>
      s.header && s.rows.length > 0
        ? `<definedName name="_xlnm._FilterDatabase" localSheetId="${i}" hidden="1">'${xmlText((names[i] ?? "").replace(/'/g, "''"))}'!$A$1:$${columnName(Math.max(0, (s.rows[0]?.length ?? 1) - 1))}$${s.rows.length}</definedName>`
        : "",
    )
    .join("");
  return (
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n` +
    `<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">` +
    `<bookViews><workbookView activeTab="0"/></bookViews><sheets>${names
      .map((n, i) => `<sheet name="${xmlText(n)}" sheetId="${i + 1}" r:id="rId${i + 1}"/>`)
      .join("")}</sheets>${defined ? `<definedNames>${defined}</definedNames>` : ""}</workbook>`
  );
}

function iso(d: Date): string {
  return d.toISOString().replace(/\.\d{3}Z$/, "Z");
}

/** The workbook's files, by path, in the order they are zipped. */
export function workbookFiles(sheets: Sheet[], meta: WorkbookMeta): [string, string][] {
  if (sheets.length === 0) throw new Error("a workbook needs a sheet");
  const taken = new Set<string>();
  const names = sheets.map((s) => safeSheetName(s.name, taken));
  const ct = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>${sheets
    .map((_, i) => `<Override PartName="/xl/worksheets/sheet${i + 1}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>`)
    .join(
      "",
    )}<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>`;
  const rels = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/></Relationships>`;
  const wbRels = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${sheets
    .map(
      (_, i) =>
        `<Relationship Id="rId${i + 1}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet${i + 1}.xml"/>`,
    )
    .join(
      "",
    )}<Relationship Id="rId${sheets.length + 1}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>`;
  const core = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>${xmlText(meta.title)}</dc:title><dc:creator>ChainTrail</dc:creator><dcterms:created xsi:type="dcterms:W3CDTF">${iso(meta.created)}</dcterms:created></cp:coreProperties>`;
  const app = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>ChainTrail</Application></Properties>`;
  return [
    ["[Content_Types].xml", ct],
    ["_rels/.rels", rels],
    ["docProps/core.xml", core],
    ["docProps/app.xml", app],
    ["xl/workbook.xml", workbookXml(names, sheets)],
    ["xl/_rels/workbook.xml.rels", wbRels],
    ["xl/styles.xml", STYLES],
    ...sheets.map((s, i): [string, string] => [`xl/worksheets/sheet${i + 1}.xml`, sheetXml(s)]),
  ];
}

// ---- ZIP (stored, no compression) ----------------------------------------------------------

const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();

export function crc32(data: Uint8Array): number {
  let c = 0xffffffff;
  for (const byte of data) c = (CRC_TABLE[(c ^ byte) & 0xff] ?? 0) ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/** A ZIP archive of the files, stored as they are (1980-01-01 as every file's time, so the
 * same content gives the same bytes). */
export function zipStored(files: [string, Uint8Array][]): Uint8Array<ArrayBuffer> {
  const enc = new TextEncoder();
  const parts: Uint8Array[] = [];
  const central: Uint8Array[] = [];
  let offset = 0;
  const DOS_DATE = (0 << 9) | (1 << 5) | 1; // 1980-01-01
  for (const [path, data] of files) {
    const name = enc.encode(path);
    const crc = crc32(data);
    const local = new DataView(new ArrayBuffer(30));
    local.setUint32(0, 0x04034b50, true);
    local.setUint16(4, 20, true);
    local.setUint16(6, 0x0800, true); // names in UTF-8
    local.setUint16(8, 0, true); // stored
    local.setUint16(10, 0, true);
    local.setUint16(12, DOS_DATE, true);
    local.setUint32(14, crc, true);
    local.setUint32(18, data.length, true);
    local.setUint32(22, data.length, true);
    local.setUint16(26, name.length, true);
    local.setUint16(28, 0, true);
    const entry = new DataView(new ArrayBuffer(46));
    entry.setUint32(0, 0x02014b50, true);
    entry.setUint16(4, 20, true);
    entry.setUint16(6, 20, true);
    entry.setUint16(8, 0x0800, true);
    entry.setUint16(10, 0, true);
    entry.setUint16(12, 0, true);
    entry.setUint16(14, DOS_DATE, true);
    entry.setUint32(16, crc, true);
    entry.setUint32(20, data.length, true);
    entry.setUint32(24, data.length, true);
    entry.setUint16(28, name.length, true);
    entry.setUint32(42, offset, true);
    parts.push(new Uint8Array(local.buffer), name, data);
    central.push(new Uint8Array(entry.buffer), name);
    offset += 30 + name.length + data.length;
  }
  if (offset > 0xffffffff || files.length > 0xffff) throw new Error("the workbook is too large for one file");
  const centralSize = central.reduce((n, p) => n + p.length, 0);
  const end = new DataView(new ArrayBuffer(22));
  end.setUint32(0, 0x06054b50, true);
  end.setUint16(8, files.length, true);
  end.setUint16(10, files.length, true);
  end.setUint32(12, centralSize, true);
  end.setUint32(16, offset, true);
  const all = [...parts, ...central, new Uint8Array(end.buffer)];
  const out = new Uint8Array(all.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of all) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

/** The workbook as the bytes of an .xlsx file. */
export function writeXlsx(sheets: Sheet[], meta: WorkbookMeta): Uint8Array<ArrayBuffer> {
  const enc = new TextEncoder();
  return zipStored(workbookFiles(sheets, meta).map(([p, s]) => [p, enc.encode(s)]));
}

export const XLSX_TYPE = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
