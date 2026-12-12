// Reads back what `xlsx.ts` writes (stored ZIP entries, inline strings), for the tests only.

/** The archive's files by path, checking each one's CRC. */
export function unzip(bytes: Uint8Array, crc: (d: Uint8Array) => number): Map<string, string> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const dec = new TextDecoder();
  const out = new Map<string, string>();
  let at = 0;
  while (view.getUint32(at, true) === 0x04034b50) {
    if (view.getUint16(at + 8, true) !== 0) throw new Error("not stored");
    const sum = view.getUint32(at + 14, true);
    const size = view.getUint32(at + 18, true);
    const nameLen = view.getUint16(at + 26, true);
    const extra = view.getUint16(at + 28, true);
    const name = dec.decode(bytes.subarray(at + 30, at + 30 + nameLen));
    const data = bytes.subarray(at + 30 + nameLen + extra, at + 30 + nameLen + extra + size);
    if (crc(data) !== sum) throw new Error(`CRC of ${name}`);
    out.set(name, dec.decode(data));
    at += 30 + nameLen + extra + size;
  }
  return out;
}

function unescape(s: string): string {
  return s
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#13;/g, "\r")
    .replace(/&amp;/g, "&")
    .replace(/_x005F_/g, "_");
}

/** A sheet's cells by row: text or number, as a spreadsheet shows them. */
export function sheetRows(xml: string): (string | number | null)[][] {
  const rows: (string | number | null)[][] = [];
  for (const row of xml.matchAll(/<row r="(\d+)"[^>]*>([\s\S]*?)<\/row>/g)) {
    const r: (string | number | null)[] = [];
    for (const c of (row[2] ?? "").matchAll(/<c r="([A-Z]+)\d+"([^>]*)>([\s\S]*?)<\/c>/g)) {
      const letters = c[1] ?? "A";
      let col = 0;
      for (const ch of letters) col = col * 26 + (ch.charCodeAt(0) - 64);
      while (r.length < col - 1) r.push(null);
      const body = c[3] ?? "";
      const t = /<t xml:space="preserve">([\s\S]*?)<\/t>/.exec(body);
      const v = /<v>([^<]*)<\/v>/.exec(body);
      r.push(t ? unescape(t[1] ?? "") : v ? Number(v[1]) : null);
    }
    rows[Number(row[1]) - 1] = r;
  }
  return Array.from(rows, (r) => r ?? []);
}
