import { describe, it, expect, vi } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (k: string) => k }),
}));

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { useTunnels, useStartTunnel, useStopTunnel, useStopAllTunnels } from "./tunnels";

function makeWrapper() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: React.ReactNode }) => (
    <QueryClientProvider client={qc}>{children}</QueryClientProvider>
  );
}

describe("useTunnels", () => {
  it("loads tunnels via invoke", async () => {
    invokeMock.mockResolvedValueOnce([]);
    const { result } = renderHook(() => useTunnels(), { wrapper: makeWrapper() });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("list_tunnels");
  });
});

describe("useStartTunnel / useStopTunnel / useStopAllTunnels", () => {
  it("useStartTunnel calls start_tunnel", async () => {
    invokeMock.mockResolvedValueOnce(null);
    const { result } = renderHook(() => useStartTunnel(), { wrapper: makeWrapper() });
    result.current.mutate("11111111-1111-1111-1111-111111111111");
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("start_tunnel",
      { profile_id: "11111111-1111-1111-1111-111111111111" });
  });

  it("useStopTunnel calls stop_tunnel", async () => {
    invokeMock.mockResolvedValueOnce(null);
    const { result } = renderHook(() => useStopTunnel(), { wrapper: makeWrapper() });
    result.current.mutate("11111111-1111-1111-1111-111111111111");
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("stop_tunnel",
      { profile_id: "11111111-1111-1111-1111-111111111111" });
  });

  it("useStopAllTunnels calls stop_all_tunnels", async () => {
    invokeMock.mockResolvedValueOnce(null);
    const { result } = renderHook(() => useStopAllTunnels(), { wrapper: makeWrapper() });
    result.current.mutate();
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("stop_all_tunnels");
  });
});
