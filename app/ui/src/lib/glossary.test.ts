import { describe, expect, it } from "vitest";
import { GLOSSARY, GROUP_NAMES, GROUP_ORDER, entry, entryForRule, entryRules, glossText, rulesWithoutEntry, searchGlossary } from "./glossary";
import { leadKindExplanation, roleText } from "./meaning";
import { RULES } from "./rules";

const texts = (e: (typeof GLOSSARY)[number]) => [e.short, ...(e.long ?? [])];

describe("the glossary", () => {
  it("has one entry per id, each in a group that is shown", () => {
    const ids = GLOSSARY.map((e) => e.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const e of GLOSSARY) {
      expect(e.id, e.id).toMatch(/^[a-z][a-z-]*$/);
      expect(GROUP_ORDER, e.id).toContain(e.group);
      expect(e.term.trim(), e.id).not.toBe("");
    }
    for (const g of GROUP_ORDER) {
      expect(GROUP_NAMES[g]).toBeTruthy();
      expect(GLOSSARY.some((e) => e.group === g), g).toBe(true);
    }
  });

  it("gives every entry a short text that fits a tooltip", () => {
    for (const e of GLOSSARY) {
      expect(e.short.length, e.id).toBeGreaterThan(20);
      expect(e.short.length, e.id).toBeLessThanOrEqual(260);
      expect(e.short, e.id).toMatch(/[.”]$/);
    }
  });

  it("points only at rules and entries that exist, and never at itself", () => {
    for (const e of GLOSSARY) {
      for (const r of e.rules ?? []) expect(RULES.some((x) => x.id === r), `${e.id} → rule ${r}`).toBe(true);
      expect(entryRules(e)).toHaveLength(e.rules?.length ?? 0);
      for (const s of e.see ?? []) {
        expect(entry(s), `${e.id} → ${s}`).toBeDefined();
        expect(s, e.id).not.toBe(e.id);
      }
    }
  });

  it("explains every rule of the engine under some word", () => {
    expect(rulesWithoutEntry().map((r) => r.id)).toEqual([]);
    expect(entryForRule("change")!.id).toBe("change");
    expect(entryForRule("allocation")).toBeDefined();
    expect(entryForRule("no.such.rule")).toBeUndefined();
  });

  // Thresholds are the rules' (printed from the code's constants under the entry): a number
  // written into an entry could drift from the code without any test noticing.
  it("states no number of its own", () => {
    for (const e of GLOSSARY) for (const t of texts(e)) expect(t, e.id).not.toMatch(/\d/);
  });

  it("never calls an inference or a label a fact", () => {
    expect(entry("inference")!.short).toMatch(/not proof/i);
    expect(entry("label")!.short).toMatch(/not proof/i);
    expect(entry("allocation")!.short).toMatch(/not an on-chain fact/);
    expect(entry("lead")!.short).toMatch(/not a finding of fact/);
    expect(entry("verification")!.short).toMatch(/nothing about inferences or labels/);
    expect(entry("level")!.short).toMatch(/never a trace or what is saved/);
  });

  it("writes its words for running text in lower case", () => {
    for (const e of GLOSSARY) for (const w of e.words ?? []) expect(w, e.id).toBe(w.toLowerCase());
  });
});

describe("finding a word", () => {
  it("lists everything for an empty search and matches every word typed", () => {
    expect(searchGlossary("")).toHaveLength(GLOSSARY.length);
    expect(searchGlossary("  ")).toHaveLength(GLOSSARY.length);
    expect(searchGlossary("utxo").map((e) => e.id)).toContain("utxo");
    expect(searchGlossary("PEEL chain").map((e) => e.id)).toContain("peel-chain");
    expect(searchGlossary("zzzz")).toEqual([]);
  });

  it("finds a word by the name or id of a rule behind it", () => {
    expect(searchGlossary("whirlpool").map((e) => e.id)).toContain("coinjoin");
    expect(searchGlossary("service.busy_wallet").map((e) => e.id)).toContain("busy");
  });
});

describe("terms in running text", () => {
  const ids = (text: string, terms: string[]) => glossText(text, terms).filter((p) => p.id).map((p) => [p.id, p.text]);

  it("marks the first mention as written, and leaves the text as it was", () => {
    const text = "Leads are leads, not proof. Anything inferred or taken from a label is marked as such.";
    const parts = glossText(text, ["lead", "inference", "label"]);
    expect(parts.map((p) => p.text).join("")).toBe(text);
    expect(parts.filter((p) => p.id).map((p) => [p.id, p.text])).toEqual([
      ["lead", "Leads"],
      ["inference", "inferred"],
      ["label", "label"],
    ]);
  });

  it("matches whole words only", () => {
    expect(ids("An exchange sent the change back.", ["change"])).toEqual([["change", "change"]]);
    expect(ids("An exchange was reached.", ["change"])).toEqual([]);
    expect(ids("A labelled address.", ["label"])).toEqual([]);
  });

  it("prefers the longer wording and never overlaps two terms", () => {
    expect(ids(roleText({ role: "change", confidence: "medium" }), ["change"])).toEqual([["change", "Likely change"]]);
    const both = ids("Sent to a contract wallet, not a contract.", ["contract-wallet", "contract"]);
    expect(both).toEqual([
      ["contract-wallet", "contract wallet"],
      ["contract", "contract"],
    ]);
  });

  it("ignores ids it does not know and text without the word", () => {
    expect(glossText("Nothing here.", ["no-such-term", "coinjoin"])).toEqual([{ text: "Nothing here." }]);
    expect(glossText("", ["coinjoin"])).toEqual([]);
  });

  it("finds the words the lead explanations use", () => {
    const terms = ["coinjoin", "deposit-address", "contract", "token-issuer", "sanctioned", "unexplained-credit", "mining", "utxo", "allocation"];
    const found = (text: string) => ids(text, terms).map(([id]) => id);
    expect(found(leadKindExplanation({ kind: "endpoint" }, "mixer"))).toEqual(["coinjoin"]);
    expect(found(leadKindExplanation({ kind: "endpoint" }, "sanctioned"))).toEqual(["sanctioned"]);
    expect(found(leadKindExplanation({ kind: "at_rest" }))).toEqual(["utxo"]);
    expect(found(leadKindExplanation({ kind: "mined" }))).toEqual(["mining"]);
    expect(found(leadKindExplanation({ kind: "at_rest" }, null, "forward", "ethereum"))).toEqual(["allocation"]);
    expect(found(leadKindExplanation({ kind: "endpoint" }, null, "forward", "ethereum", "Sent to a contract"))).toContain("contract");
    expect(found(leadKindExplanation({ kind: "endpoint" }, null, "forward", "tron", "Likely service: deposit address"))).toContain("deposit-address");
    expect(found(leadKindExplanation({ kind: "endpoint" }, "token_issuer", "forward", "tron"))).toContain("token-issuer");
    expect(found(leadKindExplanation({ kind: "mined" }, null, "backward", "ethereum", "Credited without a transfer"))).toContain("unexplained-credit");
  });
});
