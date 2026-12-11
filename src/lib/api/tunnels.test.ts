import { describe, it, expect, vi, beforeEach } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { listTunnels, startTunnel, stopTunnel, stopAllTunnels } from "./tunnels";

beforeEach(() => invokeMock.mockReset());

describe("tunnel commands", () => {
  it("listTunnels invokes 'list_tunnels'", async () => {
    invokeMock.mockResolvedValueOnce([]);
    await listTunnels();
    expect(invokeMock).toHaveBeenCalledWith("list_tunnels");
  });

  // The argument name is camelCase — Tauri's rename, not ours. The Rust
  // parameter is `profile_id`; the key on this side is `profileId`.
  it("startTunnel passes profileId", async () => {
    invokeMock.mockResolvedValueOnce(null);
    await startTunnel("11111111-1111-4111-8111-111111111111");
    expect(invokeMock).toHaveBeenCalledWith("start_tunnel", {
      profileId: "11111111-1111-4111-8111-111111111111",
    });
  });

  it("stopTunnel passes profileId", async () => {
    invokeMock.mockResolvedValueOnce(null);
    await stopTunnel("11111111-1111-4111-8111-111111111111");
    expect(invokeMock).toHaveBeenCalledWith("stop_tunnel", {
      profileId: "11111111-1111-4111-8111-111111111111",
    });
  });

  it("stopAllTunnels invokes 'stop_all_tunnels'", async () => {
    invokeMock.mockResolvedValueOnce(null);
    await stopAllTunnels();
    expect(invokeMock).toHaveBeenCalledWith("stop_all_tunnels");
  });
});
