import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { SettingsView } from "./SettingsView";

vi.mock("@/lib/query/settings", () => ({
  useSettings: vi.fn(),
  useUpdateSettings: vi.fn(),
}));

import { useSettings, useUpdateSettings } from "@/lib/query/settings";

function wrap(node: React.ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <QueryClientProvider client={qc}>
      <I18nextProvider i18n={i18n}>{node}</I18nextProvider>
    </QueryClientProvider>
  );
}

const settings = {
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

describe("SettingsView", () => {
  it("renders the theme select with current value", async () => {
    vi.mocked(useSettings).mockReturnValue({
      data: settings, isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useSettings>);
    vi.mocked(useUpdateSettings).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useUpdateSettings>);

    render(wrap(<SettingsView />));
    const themeSelect = await screen.findByLabelText(/theme/i);
    expect((themeSelect as HTMLSelectElement).value).toBe("System");
  });

  it("calls useUpdateSettings.mutate with PATCH shape on theme change", async () => {
    const mutate = vi.fn();
    vi.mocked(useSettings).mockReturnValue({
      data: settings, isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useSettings>);
    vi.mocked(useUpdateSettings).mockReturnValue({ mutate } as unknown as ReturnType<typeof useUpdateSettings>);

    render(wrap(<SettingsView />));
    const themeSelect = await screen.findByLabelText(/theme/i);
    await userEvent.selectOptions(themeSelect, "Dark");
    expect(mutate).toHaveBeenCalledWith({
      general: expect.objectContaining({ theme: "Dark" }),
    });
  });
});
