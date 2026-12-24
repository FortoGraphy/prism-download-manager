import { describe, expect, it } from "vitest";
import { captureAction, NO_ACTION, POWER_ACTIONS } from "./finishActions";

describe("Download File finish actions (#467)", () => {
  it("leaves a normal start unarmed", () => {
    expect(captureAction({ type: "now" }, NO_ACTION.type)).toBeUndefined();
  });

  it("offers only the scheduler actions with a countdown", () => {
    expect(POWER_ACTIONS.map((a) => a.type)).toEqual(["sleep", "hibernate", "shutdown", "lock"]);
    for (const { type } of POWER_ACTIONS) {
      expect(captureAction({ type: "now" }, type)).toEqual({ type });
    }
  });

  it("never passes a power action to a deferred or queued download", () => {
    expect(captureAction({ type: "later" }, "shutdown")).toBeUndefined();
    expect(captureAction({ type: "queue", queueId: "main" }, "sleep")).toBeUndefined();
  });
});
