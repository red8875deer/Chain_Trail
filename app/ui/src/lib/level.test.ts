import { beforeEach, describe, expect, it } from "vitest";
import { loadLevel, parseLevel, storeLevel } from "./level";

describe("Standard or Advanced view", () => {
  let stored: Map<string, string>;
  let events: { type: string; detail: unknown }[];

  beforeEach(() => {
    stored = new Map();
    events = [];
    globalThis.localStorage = {
      getItem: (k: string) => stored.get(k) ?? null,
      setItem: (k: string, v: string) => void stored.set(k, v),
      removeItem: (k: string) => void stored.delete(k),
    } as Storage;
    globalThis.window ??= globalThis as unknown as Window & typeof globalThis;
    (globalThis.window as { dispatchEvent: unknown }).dispatchEvent = (e: CustomEvent) => {
      events.push({ type: e.type, detail: e.detail });
      return true;
    };
  });

  it("is Standard unless Advanced was chosen", () => {
    expect(parseLevel(null)).toBe("standard");
    expect(parseLevel("advanced")).toBe("advanced");
    expect(parseLevel("ADVANCED")).toBe("standard");
    expect(parseLevel({})).toBe("standard");
    expect(loadLevel()).toBe("standard");
  });

  it("remembers the choice and tells the open pages", () => {
    storeLevel("advanced");
    expect(loadLevel()).toBe("advanced");
    expect(events.at(-1)).toMatchObject({ detail: "advanced" });
    storeLevel("standard");
    expect(loadLevel()).toBe("standard");
    expect(events.at(-1)).toMatchObject({ detail: "standard" });
    // Standard leaves nothing behind.
    expect(stored.size).toBe(0);
  });

  it("keeps only its own key: nothing of a trace or a case is written", () => {
    storeLevel("advanced");
    expect([...stored.keys()]).toEqual(["chaintrail-level"]);
  });

  it("still works when storage is blocked", () => {
    globalThis.localStorage = {
      getItem: () => {
        throw new Error("blocked");
      },
      setItem: () => {
        throw new Error("blocked");
      },
      removeItem: () => {
        throw new Error("blocked");
      },
    } as unknown as Storage;
    expect(loadLevel()).toBe("standard");
    expect(() => storeLevel("advanced")).not.toThrow();
    expect(events.at(-1)).toMatchObject({ detail: "advanced" });
  });
});
