import { describe, it, expect } from "vitest";
import {
  PortForwardSchema,
  BehaviorSchema,
  ProfileSchema,
} from "./profile";

describe("PortForwardSchema", () => {
  it("parses a valid port forward", () => {
    const ok = PortForwardSchema.parse({
      id: "11111111-1111-4111-8111-111111111111",
      local_host: "127.0.0.1",
      local_port: 8080,
      remote_host: "localhost",
      remote_port: 80,
      label: "web",
    });
    expect(ok.local_port).toBe(8080);
  });

  it("rejects out-of-range port", () => {
    expect(() =>
      PortForwardSchema.parse({
        id: "11111111-1111-4111-8111-111111111111",
        local_host: "127.0.0.1",
        local_port: 99999,
        remote_host: "localhost",
        remote_port: 80,
      })
    ).toThrow();
  });
});

describe("BehaviorSchema", () => {
  it("parses behavior", () => {
    const ok = BehaviorSchema.parse({
      enabled: true, auto_reconnect: true, auto_start: false,
    });
    expect(ok.auto_start).toBe(false);
  });
});

describe("ProfileSchema", () => {
  it("parses a profile with nested forwards and behavior", () => {
    const ok = ProfileSchema.parse({
      id: "11111111-1111-4111-8111-111111111111",
      name: "dev",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    });
    expect(ok.name).toBe("dev");
  });
});
