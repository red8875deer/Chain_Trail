import { describe, expect, it } from "vitest";
import {
  CANVAS_MIN,
  DEFAULT_LAYOUT,
  DETAILS_MAX,
  DETAILS_MIN,
  DETAILS_STEP,
  RAIL,
  SIDE_DEFAULT,
  SIDE_MAX,
  SIDE_MIN,
  UNDER_MAX,
  SIDE_STEP,
  clampDetails,
  clampSide,
  defaultSide,
  parseLayout,
  splitterKey,
} from "./layout";

describe("the board's layout (ADR-0036 stage 6)", () => {
  it("keeps the results panel within its limits, and the graph beside it wide enough", () => {
    expect(clampSide(100)).toBe(SIDE_MIN);
    expect(clampSide(5000)).toBe(SIDE_MAX);
    expect(clampSide(412.6)).toBe(413);
    // In a board 900 pixels wide the panel leaves the graph its minimum.
    expect(clampSide(700, 900)).toBe(900 - CANVAS_MIN - RAIL);
    // A board too narrow for both still gives the panel its own minimum (the styles stack them below that).
    expect(clampSide(700, 500)).toBe(SIDE_MIN);
    expect(clampDetails(0)).toBe(DETAILS_MIN);
    expect(clampDetails(99)).toBe(DETAILS_MAX);
  });

  it("reads a stored layout, and falls back to the default for anything else", () => {
    expect(parseLayout(null)).toEqual(DEFAULT_LAYOUT);
    expect(parseLayout("not json")).toEqual(DEFAULT_LAYOUT);
    expect(parseLayout("[1]")).toEqual(DEFAULT_LAYOUT);
    expect(parseLayout('"wide"')).toEqual(DEFAULT_LAYOUT);
    expect(parseLayout(JSON.stringify({ side: 520, sideHidden: true, details: 40 }))).toEqual({ ...DEFAULT_LAYOUT, side: 520, sideHidden: true, details: 40 });
    expect(parseLayout(JSON.stringify({ under: "timeline", underSize: 55 }))).toEqual({ ...DEFAULT_LAYOUT, under: "timeline", underSize: 55 });
    expect(parseLayout(JSON.stringify({ under: "story", underSize: 99 }))).toEqual({ ...DEFAULT_LAYOUT, under: null, underSize: UNDER_MAX });
    // Out of range or of the wrong kind: clamped, or the default.
    expect(parseLayout(JSON.stringify({ side: 99999, sideHidden: "yes", details: "half" }))).toEqual({ ...DEFAULT_LAYOUT, side: SIDE_MAX });
    expect(parseLayout(JSON.stringify({ side: null }))).toEqual(DEFAULT_LAYOUT);
  });

  it("knows the width the styles give the panel before any choice", () => {
    expect(defaultSide(1440)).toBe(SIDE_DEFAULT);
    expect(defaultSide(1181)).toBe(SIDE_DEFAULT);
    expect(defaultSide(1180)).toBe(340);
    expect(defaultSide(950)).toBe(340);
  });

  it("moves a splitter by the keyboard: a step per arrow, Home and End to the limits", () => {
    const side = { min: SIDE_MIN, max: SIDE_MAX, step: SIDE_STEP };
    expect(splitterKey("ArrowLeft", 400, side, "ArrowLeft", "ArrowRight")).toBe(400 + SIDE_STEP);
    expect(splitterKey("ArrowRight", 400, side, "ArrowLeft", "ArrowRight")).toBe(400 - SIDE_STEP);
    expect(splitterKey("ArrowLeft", SIDE_MAX - 3, side, "ArrowLeft", "ArrowRight")).toBe(SIDE_MAX);
    expect(splitterKey("Home", 400, side, "ArrowLeft", "ArrowRight")).toBe(SIDE_MIN);
    expect(splitterKey("End", 400, side, "ArrowLeft", "ArrowRight")).toBe(SIDE_MAX);
    expect(splitterKey("a", 400, side, "ArrowLeft", "ArrowRight")).toBeNull();
    const details = { min: DETAILS_MIN, max: DETAILS_MAX, step: DETAILS_STEP };
    expect(splitterKey("ArrowDown", 58, details, "ArrowDown", "ArrowUp")).toBe(63);
    expect(splitterKey("ArrowUp", DETAILS_MIN, details, "ArrowDown", "ArrowUp")).toBe(DETAILS_MIN);
  });
});
