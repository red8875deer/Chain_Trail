import { describe, expect, it } from "vitest";
import { CAMERA_MAX_ZOOM, CAMERA_MIN_ZOOM, cameraOf, panFor, parseCamera, sameCamera } from "./camera";

describe("the graph's kept zoom and pan", () => {
  it("finds the same place again, in a canvas of the same size", () => {
    const c = cameraOf(1.5, { x: 120, y: -40 }, 800, 600);
    const pan = panFor(c, 800, 600);
    expect(pan.x).toBeCloseTo(120, 0);
    expect(pan.y).toBeCloseTo(-40, 0);
  });

  it("keeps the same point at the middle of a canvas of another size", () => {
    const c = cameraOf(2, { x: 0, y: 0 }, 800, 600);
    expect(c).toEqual({ zoom: 2, x: 200, y: 150 });
    const pan = panFor(c, 1200, 900);
    // The graph's point (200, 150) is drawn at the new middle, (600, 450).
    expect(pan.x + 2 * 200).toBe(600);
    expect(pan.y + 2 * 150).toBe(450);
  });

  it("reads back what it writes, and nothing that is not a camera", () => {
    const c = cameraOf(0.8123456, { x: 33.333, y: 12.5 }, 640, 480);
    expect(parseCamera(JSON.parse(JSON.stringify(c)))).toEqual(c);
    for (const bad of [null, undefined, 3, "x", {}, { zoom: 1, x: 0 }, { zoom: "1", x: 0, y: 0 }, { zoom: 0, x: 0, y: 0 }, { zoom: -1, x: 0, y: 0 }, { zoom: Number.NaN, x: 0, y: 0 }, { zoom: 1, x: 1e9, y: 0 }]) {
      expect(parseCamera(bad)).toBeNull();
    }
  });

  it("keeps a zoom within the graph's limits", () => {
    expect(parseCamera({ zoom: 99, x: 0, y: 0 })?.zoom).toBe(CAMERA_MAX_ZOOM);
    expect(parseCamera({ zoom: 1e-9, x: 0, y: 0 })?.zoom).toBe(CAMERA_MIN_ZOOM);
  });

  it("tells a move of less than a pixel from a real one", () => {
    const a = { zoom: 1, x: 10, y: 10 };
    expect(sameCamera(a, { zoom: 1, x: 10.2, y: 10 })).toBe(true);
    expect(sameCamera(a, { zoom: 1, x: 12, y: 10 })).toBe(false);
    expect(sameCamera(a, { zoom: 1.1, x: 10, y: 10 })).toBe(false);
    expect(sameCamera(null, null)).toBe(true);
    expect(sameCamera(a, null)).toBe(false);
  });
});
