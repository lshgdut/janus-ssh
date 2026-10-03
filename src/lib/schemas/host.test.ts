import { describe, it, expect } from "vitest";
import {
  SshHostSchema,
  ResolvedHostConfigSchema,
  ConnectionTestResultSchema,
} from "./host";

describe("SshHostSchema", () => {
  it("parses a host", () => {
    const ok = SshHostSchema.parse({
      alias: "home",
      user: "me",
      hostname: "home.example.com",
      port: 22,
      identity_files: ["~/.ssh/id_ed25519"],
      proxy_jump: null,
      forward_agent: null,
      server_alive_interval: null,
    });
    expect(ok.alias).toBe("home");
  });
});

describe("ResolvedHostConfigSchema", () => {
  it("parses resolved host", () => {
    const ok = ResolvedHostConfigSchema.parse({
      alias: "home",
      user: "me",
      hostname: "home.example.com",
      port: 22,
      identity_files: [],
      proxy_jump: null,
      proxy_command: null,
    });
    expect(ok.port).toBe(22);
  });
});

describe("ConnectionTestResultSchema", () => {
  it("parses Reachable variant", () => {
    const ok = ConnectionTestResultSchema.parse({ kind: "Reachable", latency_ms: 42 });
    expect(ok.kind).toBe("Reachable");
  });
  it("parses Unreachable variant", () => {
    const ok = ConnectionTestResultSchema.parse({ kind: "Unreachable", reason: "timeout" });
    expect(ok.kind).toBe("Unreachable");
  });
  it("rejects unknown kind", () => {
    expect(() => ConnectionTestResultSchema.parse({ kind: "Maybe" })).toThrow();
  });
});
