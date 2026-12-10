import { beforeEach, expect, it } from "vitest";
import { CASE_WRITES, resetSaveStatus, saveStatus, trackSave } from "./saveStatus";

beforeEach(resetSaveStatus);

it("reports saving, then saved once every write finished", async () => {
  let finish!: () => void;
  const slow = trackSave(() => new Promise<void>((r) => (finish = r)));
  const fast = trackSave(async () => 1);
  expect(saveStatus().state).toBe("saving");
  await fast;
  expect(saveStatus().state).toBe("saving");
  finish();
  await slow;
  expect(saveStatus().state).toBe("saved");
});

it("reports a failed write with its message and passes the error on", async () => {
  await expect(trackSave(() => Promise.reject({ kind: "conflict", message: "changed in another window" }))).rejects.toMatchObject({
    kind: "conflict",
  });
  expect(saveStatus()).toMatchObject({ state: "failed", message: "changed in another window" });
});

it("covers the case writes and no reads", () => {
  expect(CASE_WRITES.has("case_annotate")).toBe(true);
  expect(CASE_WRITES.has("case_set_workspace")).toBe(true);
  expect(CASE_WRITES.has("case_get")).toBe(false);
  expect(CASE_WRITES.has("case_workspace")).toBe(false);
});
