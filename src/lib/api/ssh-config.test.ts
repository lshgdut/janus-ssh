import { describe, it, expect, vi, beforeEach } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { listSshHosts, resolveSshHost, testSshConnection } from "./ssh-config";

beforeEach(() => invokeMock.mockReset());

describe("ssh-config commands", () => {
  it("listSshHosts invokes 'list_ssh_hosts' and parses", async () => {
    invokeMock.mockResolvedValueOnce([]);
    const hosts = await listSshHosts();
    expect(hosts).toEqual([]);
    expect(invokeMock).toHaveBeenCalledWith("list_ssh_hosts");
  });

  it("resolveSshHost passes alias and parses ResolvedHostConfig", async () => {
    invokeMock.mockResolvedValueOnce({
      alias: "home", user: null, hostname: null, port: 22,
      identity_files: [], proxy_jump: null, proxy_command: null,
    });
    const out = await resolveSshHost("home");
    expect(out.alias).toBe("home");
    expect(invokeMock).toHaveBeenCalledWith("resolve_ssh_host", { alias: "home" });
  });

  it("testSshConnection parses Reachable variant", async () => {
    invokeMock.mockResolvedValueOnce({ kind: "Reachable", latency_ms: 7 });
    const out = await testSshConnection("home");
    expect(out.kind).toBe("Reachable");
    expect(invokeMock).toHaveBeenCalledWith("test_ssh_connection", { alias: "home" });
  });
});
