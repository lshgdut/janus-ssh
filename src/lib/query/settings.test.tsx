import { describe, it, expect, vi } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (k: string) => k }),
}));

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { useSettings, useUpdateSettings } from "./settings";

const validSettings = {
  version: 1,
  general: { launch_at_login: false, show_menu_bar_icon: true,
             quit_on_window_close: false, theme: "System" as const },
  ssh: { config_path: "~/.ssh/config", resolve_includes: true },
  tunnel: {
    default_auto_reconnect: true,
    default_port_conflict_check: true,
    exit_on_forward_failure: true,
    backoff_policy: { initial_delay_ms: 1000, multiplier: 2.0,
                      max_delay_ms: 30000, max_attempts: null },
  },
};

function makeWrapper() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: React.ReactNode }) => (
    <QueryClientProvider client={qc}>{children}</QueryClientProvider>
  );
}

describe("useSettings", () => {
  it("loads settings via invoke", async () => {
    invokeMock.mockResolvedValueOnce(validSettings);
    const { result } = renderHook(() => useSettings(), { wrapper: makeWrapper() });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.general.theme).toBe("System");
  });
});

describe("useUpdateSettings", () => {
  it("merges partial patch into current settings before sending", async () => {
    invokeMock.mockResolvedValueOnce(validSettings); // initial get_settings
    const { result } = renderHook(() => {
      const s = useSettings();
      const u = useUpdateSettings();
      return { s, u };
    }, { wrapper: makeWrapper() });

    await waitFor(() => expect(result.current.s.isSuccess).toBe(true));

    invokeMock.mockResolvedValueOnce(null); // update_settings
    result.current.u.mutate({ general: { ...validSettings.general, theme: "Dark" } });
    await waitFor(() => expect(result.current.u.isSuccess).toBe(true));

    expect(invokeMock).toHaveBeenLastCalledWith("update_settings", {
      settings: expect.objectContaining({
        general: expect.objectContaining({ theme: "Dark" }),
      }),
    });
  });
});
