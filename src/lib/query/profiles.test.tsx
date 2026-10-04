import { describe, it, expect, vi } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (k: string, vars?: Record<string, unknown>) =>
    vars ? `${k}:${JSON.stringify(vars)}` : k }),
}));

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { useProfiles, useDeleteProfile } from "./profiles";

function makeWrapper() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: React.ReactNode }) => (
    <QueryClientProvider client={qc}>{children}</QueryClientProvider>
  );
}

describe("useProfiles", () => {
  it("loads profiles via invoke", async () => {
    invokeMock.mockResolvedValueOnce([]);
    const { result } = renderHook(() => useProfiles(), { wrapper: makeWrapper() });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual([]);
    expect(invokeMock).toHaveBeenCalledWith("list_profiles");
  });
});

describe("useDeleteProfile", () => {
  it("calls delete_profile with id", async () => {
    invokeMock.mockResolvedValueOnce(null);
    const { result } = renderHook(() => useDeleteProfile(), { wrapper: makeWrapper() });
    result.current.mutate("11111111-1111-1111-1111-111111111111");
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("delete_profile",
      { id: "11111111-1111-1111-1111-111111111111" });
  });
});
