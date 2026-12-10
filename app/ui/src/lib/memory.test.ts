import { describe, expect, it } from "vitest";
import type { CaseFile, RecordRef } from "../api/types";
import { asFinding, isGone, noteSubject, recordLine, recordRoute, recordText, sameRecord, subjectRoute } from "./memory";

const A = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
const TX = "fc78327d4e46dac01dc313067b1ac7f274cdb3a07ea9f28f6f71473145f1b264";

const file: Pick<CaseFile, "traces" | "findings"> = {
  traces: [{ id: "t1", title: "Forward from fc78…b264", leads: 3 } as CaseFile["traces"][number]],
  findings: [
    {
      id: "f2",
      title: "Funds reached an exchange",
      observation: "",
      records: [],
      assessment: "",
      confidence: null,
      limitations: "",
      questions: "",
      created_at: 0,
      updated_at: 0,
    },
  ],
};

describe("records of findings and bookmarks", () => {
  it("open where they point: the chain, or the saved trace with the lead selected", () => {
    expect(recordRoute("c", { kind: "address", chain: "bitcoin", address: A })).toEqual({ page: "address", address: A });
    expect(recordRoute("c", { kind: "transaction", chain: "tron", txid: TX })).toEqual({ page: "atx", chain: "tron", hash: TX });
    expect(recordRoute("c", { kind: "lead", trace: "t1", lead: 2 })).toEqual({ page: "ctrace", id: "c", trace: "t1", lead: 2 });
    expect(recordRoute("c", { kind: "finding", finding: "f2" })).toEqual({ page: "case", id: "c" });
  });

  it("say when what they point to left the case, and never hide it", () => {
    const gone: RecordRef[] = [
      { kind: "trace", trace: "t9" },
      { kind: "lead", trace: "t1", lead: 3 },
      { kind: "lead", trace: "t9", lead: 0 },
      { kind: "finding", finding: "f1" },
    ];
    for (const r of gone) expect(isGone(file, r)).toBe(true);
    expect(isGone(file, { kind: "lead", trace: "t1", lead: 2 })).toBe(false);
    expect(isGone(file, { kind: "address", chain: "bitcoin", address: A })).toBe(false);
    expect(recordLine(file, { kind: "lead", trace: "t9", lead: 0 })).toBe("Lead 1 of t9 (no longer in the case)");
    expect(recordLine(file, { kind: "trace", trace: "t9" })).toBe("Saved trace t9 (no longer in the case)");
    expect(recordLine(file, { kind: "finding", finding: "f1" })).toBe("Finding f1 (no longer in the case)");
    expect(recordLine(file, { kind: "lead", trace: "t1", lead: 2 })).toBe("Lead 3 of “Forward from fc78…b264” (t1)");
  });

  it("are written out with the chain and the lead numbered from 1", () => {
    expect(recordText(file, { kind: "lead", trace: "t1", lead: 0 })).toBe("Lead 1 of “Forward from fc78…b264” (t1)");
    expect(recordText(file, { kind: "address", chain: "bitcoin", address: A })).toMatch(/^Address bc1qar0srr.* on Bitcoin$/);
    expect(recordText(file, { kind: "finding", finding: "f2" })).toBe("Finding f2: Funds reached an exchange");
  });

  it("compare by what they point to", () => {
    expect(sameRecord({ kind: "lead", trace: "t1", lead: 1 }, { kind: "lead", trace: "t1", lead: 1 })).toBe(true);
    expect(sameRecord({ kind: "lead", trace: "t1", lead: 1 }, { kind: "lead", trace: "t1", lead: 2 })).toBe(false);
  });
});

describe("the activity log's subjects", () => {
  it("open the note's address or transaction, or the saved trace", () => {
    const s = noteSubject("ethereum", "address", "0x00000000000000000000000000000000000000aa");
    expect(s).toBe("note:ethereum:address:0x00000000000000000000000000000000000000aa");
    expect(subjectRoute("c", s)).toEqual({ page: "aaddress", chain: "ethereum", address: "0x00000000000000000000000000000000000000aa" });
    expect(subjectRoute("c", "trace:t1")).toEqual({ page: "ctrace", id: "c", trace: "t1" });
    expect(subjectRoute("c", "notes")).toBe(null);
    expect(subjectRoute("c", "note:nochain:address:x")).toBe(null);
  });
});

describe("earlier versions of a finding", () => {
  it("are read only when they have a finding's shape, with unknown fields left empty", () => {
    expect(asFinding(null)).toBe(null);
    expect(asFinding("text")).toBe(null);
    expect(asFinding({ id: "f1" })).toBe(null);
    const f = asFinding({ id: "f1", title: "T", confidence: "certain", records: "x" });
    expect(f).toMatchObject({ id: "f1", title: "T", confidence: null, records: [], observation: "" });
  });
});
