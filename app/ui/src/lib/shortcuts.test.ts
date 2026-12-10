import { describe, expect, it } from "vitest";
import { SHORTCUTS, graphKey, isMac, keyName, opensSheet } from "./shortcuts";

const key = (key: string, mods: Partial<{ ctrlKey: boolean; metaKey: boolean; altKey: boolean; code: string }> = {}) => ({
  key,
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  ...mods,
});

describe("the shortcut sheet (ADR-0036 stage 6)", () => {
  it("lists every shortcut with its keys and what it does, in sentences", () => {
    expect(SHORTCUTS.length).toBeGreaterThan(3);
    for (const g of SHORTCUTS) {
      expect(g.where).not.toBe("");
      expect(g.items.length).toBeGreaterThan(0);
      for (const s of g.items) {
        expect(s.keys.length).toBeGreaterThan(0);
        for (const combo of s.keys) expect(combo.length).toBeGreaterThan(0);
        expect(s.does).toMatch(/^[A-Z].*\.$/);
      }
    }
    // The sheet names how it is opened.
    expect(SHORTCUTS.flatMap((g) => g.items).some((s) => s.keys.some((c) => c.join("+") === "Mod+/"))).toBe(true);
  });

  it("names Ctrl as ⌘ on a Mac only", () => {
    expect(keyName("Mod", false)).toBe("Ctrl");
    expect(keyName("Mod", true)).toBe("⌘");
    expect(keyName("Esc", true)).toBe("Esc");
    expect(isMac("MacIntel")).toBe(true);
    expect(isMac("Win32")).toBe(false);
    expect(isMac("Linux x86_64")).toBe(false);
  });

  it("opens the sheet with Ctrl+/ or ⌘/, never with a bare character", () => {
    expect(opensSheet(key("/", { ctrlKey: true }))).toBe(true);
    expect(opensSheet(key("/", { metaKey: true }))).toBe(true);
    // Layouts where "/" is on another key, or Shift is needed to reach it.
    expect(opensSheet(key("?", { ctrlKey: true }))).toBe(true);
    expect(opensSheet(key("-", { ctrlKey: true, code: "Slash" }))).toBe(true);
    expect(opensSheet(key("/"))).toBe(false);
    expect(opensSheet(key("?"))).toBe(false);
    expect(opensSheet(key("/", { ctrlKey: true, altKey: true }))).toBe(false);
    expect(opensSheet(key("k", { ctrlKey: true }))).toBe(false);
  });

  it("gives the graph F and R only without Ctrl, ⌘ or Alt (those belong to the browser and the system)", () => {
    expect(graphKey(key("f"))).toBe("frame");
    expect(graphKey(key("F"))).toBe("frame");
    expect(graphKey(key("r"))).toBe("relayout");
    expect(graphKey(key("r", { ctrlKey: true }))).toBeNull();
    expect(graphKey(key("f", { metaKey: true }))).toBeNull();
    expect(graphKey(key("f", { altKey: true }))).toBeNull();
    expect(graphKey(key("x"))).toBeNull();
  });
});
