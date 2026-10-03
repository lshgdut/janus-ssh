import { describe, it, expect } from "vitest";
import { TunnelStateSchema, TunnelSchema } from "./tunnel";

describe("TunnelStateSchema", () => {
  it.each(["Stopped","Starting","Running","Reconnecting","Stopping","Error"])(
    "accepts %s", (s) => {
      expect(TunnelStateSchema.parse(s)).toBe(s);
    }
  );

  it("rejects unknown state", () => {
    expect(() => TunnelStateSchema.parse("Bogus")).toThrow();
  });
});

describe("TunnelSchema", () => {
  it("parses a running tunnel", () => {
    const ok = TunnelSchema.parse({
      profile_id: "11111111-1111-1111-1111-111111111111",
      state: "Running",
      pid: 1234,
      started_at: "2026-01-01T00:00:00Z",
      stopped_at: null,
      last_error: null,
    });
    expect(ok.state).toBe("Running");
  });
});
