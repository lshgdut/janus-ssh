import { describe, it, expect, vi } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { useSshHosts, useTestSshConnection } from "./ssh-config";

function makeWrapper() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: React.ReactNode }) => (
    <QueryClientProvider client={qc}>{children}</QueryClientProvider>
  );
}

describe("useSshHosts", () => {
  it("calls list_ssh_hosts", async () => {
    invokeMock.mockResolvedValueOnce([]);
    const { result } = renderHook(() => useSshHosts(), { wrapper: makeWrapper() });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("list_ssh_hosts");
  });
});

describe("useTestSshConnection", () => {
  it("disabled when alias is empty", () => {
    const { result } = renderHook(() => useTestSshConnection(""), { wrapper: makeWrapper() });
    expect(result.current.fetchStatus).toBe("idle");
  });

  it("enabled when alias is non-empty", async () => {
    invokeMock.mockResolvedValueOnce({ kind: "Reachable", latency_ms: 5 });
    const { result } = renderHook(() => useTestSshConnection("home"), { wrapper: makeWrapper() });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("test_ssh_connection", { alias: "home" });
  });
});
