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
    // A Radix select: the trigger is a button that shows the current value.
    const themeSelect = await screen.findByLabelText(/theme/i);
    expect(themeSelect).toHaveTextContent("System");
  });

  it("renders the settings the Swift app had — the toggles and the fields", async () => {
    vi.mocked(useSettings).mockReturnValue({
      data: settings, isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useSettings>);
    vi.mocked(useUpdateSettings).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useUpdateSettings>);

    render(wrap(<SettingsView />));
    expect(await screen.findByLabelText(/launch at login/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/menu bar icon/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/quit on window close/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/ssh config path/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/include directives/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/auto-reconnect by default/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/port conflicts/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/forward fails/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/initial retry delay/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/retry delay multiplier/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/maximum retry delay/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/maximum retry attempts/i)).toBeInTheDocument();
  });

  it("writes the whole general section when a toggle changes", async () => {
    const mutate = vi.fn();
    vi.mocked(useSettings).mockReturnValue({
      data: settings, isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useSettings>);
    vi.mocked(useUpdateSettings).mockReturnValue({ mutate } as unknown as ReturnType<typeof useUpdateSettings>);

    render(wrap(<SettingsView />));
    const toggle = await screen.findByLabelText(/launch at login/i);
    await userEvent.click(toggle);
    expect(mutate).toHaveBeenCalledWith({
      general: expect.objectContaining({ launch_at_login: true }),
    });
  });

  it("writes the whole backoff policy when a number changes", async () => {
    const mutate = vi.fn();
    vi.mocked(useSettings).mockReturnValue({
      data: settings, isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useSettings>);
    vi.mocked(useUpdateSettings).mockReturnValue({ mutate } as unknown as ReturnType<typeof useUpdateSettings>);

    render(wrap(<SettingsView />));
    const field = await screen.findByLabelText(/initial retry delay/i);
    await userEvent.clear(field);
    await userEvent.type(field, "500");
    // The field commits on blur — one write, not one per keystroke.
    await userEvent.tab();
    expect(mutate).toHaveBeenCalledTimes(1);
    expect(mutate).toHaveBeenCalledWith({
      tunnel: expect.objectContaining({
        backoff_policy: expect.objectContaining({ initial_delay_ms: 500 }),
      }),
    });
  });

  it("calls useUpdateSettings.mutate with PATCH shape on theme change", async () => {
    const mutate = vi.fn();
    vi.mocked(useSettings).mockReturnValue({
      data: settings, isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useSettings>);
    vi.mocked(useUpdateSettings).mockReturnValue({ mutate } as unknown as ReturnType<typeof useUpdateSettings>);

    render(wrap(<SettingsView />));
    await userEvent.click(await screen.findByLabelText(/theme/i));
    await userEvent.click(await screen.findByRole("option", { name: "Dark" }));
    expect(mutate).toHaveBeenCalledWith({
      general: expect.objectContaining({ theme: "Dark" }),
    });
  });
});
