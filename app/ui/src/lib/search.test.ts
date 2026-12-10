import { describe, expect, it } from "vitest";
import type { SearchHit } from "../api/types";
import { groupHits, hitRoute, lookupId, snippet } from "./search";

const T = "fc78327d4e46dac01dc313067b1ac7f274cdb3a07ea9f28f6f71473145f1b264";

const hit = (case_id: string, target: SearchHit["target"]): SearchHit => ({
  case_id,
  case_title: `Case ${case_id}`,
  field: "case_notes",
  place: "Case notes",
  target,
  chain: null,
  before: "",
  matched: "x",
  after: "",
});

describe("the top bar search", () => {
  it("looks up ids and explorer links on their chain, and searches cases for anything else", () => {
    expect(lookupId(T)).toBe(T);
    expect(lookupId(`https://mempool.space/tx/${T}`)).toBe(T);
    expect(lookupId(" bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq ")).toBe("bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq");
    expect(lookupId("Binance deposit")).toBe(null);
    expect(lookupId("bc1qar0s")).toBe(null);
  });

  it("opens a saved trace (on its lead) as saved, and anything else on the case page", () => {
    expect(hitRoute(hit("c1", { kind: "trace", trace: "t2" }))).toEqual({ page: "ctrace", id: "c1", trace: "t2" });
    expect(hitRoute(hit("c1", { kind: "lead", trace: "t2", lead: 4 }))).toEqual({ page: "ctrace", id: "c1", trace: "t2", lead: 4 });
    expect(hitRoute(hit("c1", { kind: "finding", finding: "f1" }))).toEqual({ page: "case", id: "c1" });
    expect(hitRoute(hit("c1", { kind: "address", chain: "bitcoin", address: "1A" }))).toEqual({ page: "case", id: "c1" });
    expect(hitRoute(hit("c1", null))).toEqual({ page: "case", id: "c1" });
  });

  it("groups hits by case in the order they came", () => {
    const g = groupHits([hit("a", null), hit("a", null), hit("b", null)]);
    expect(g.map((x) => [x.caseId, x.hits.length])).toEqual([
      ["a", 2],
      ["b", 1],
    ]);
  });

  it("cuts the context as the service does", () => {
    expect(snippet("Funds went to\nBinance deposit", "binance")).toEqual({ before: "Funds went to ", matched: "Binance", after: " deposit" });
    const long = snippet(`${"a".repeat(100)} needle ${"b".repeat(100)}`, "needle", 10)!;
    expect(long.before).toBe("…aaaaaaaaa ");
    expect(long.after).toBe(" bbbbbbbbb…");
    expect(snippet("nothing here", "needle")).toBe(null);
  });
});
