import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Routes, Route } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { AppShell } from "./AppShell";

vi.mock("@/lib/query/settings", () => ({
  useSettings: vi.fn(),
}));
import { useSettings } from "@/lib/query/settings";

beforeEach(() => {
  document.documentElement.classList.remove("dark");
});

function wrap(node: React.ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <QueryClientProvider client={qc}>
      <I18nextProvider i18n={i18n}>
        <MemoryRouter initialEntries={["/"]}>
          <Routes>
            <Route path="/" element={node} />
            <Route path="/profiles" element={<div>profiles-route</div>} />
          </Routes>
        </MemoryRouter>
      </I18nextProvider>
    </QueryClientProvider>
  );
}

describe("AppShell", () => {
  it("renders sidebar and applies theme", async () => {
    vi.mocked(useSettings).mockReturnValue({
      data: {
        version: 1,
        general: { launch_at_login: false, show_menu_bar_icon: true,
                   quit_on_window_close: false, theme: "Dark" },
        ssh: { config_path: "~/.ssh/config", resolve_includes: true },
        tunnel: {
          default_auto_reconnect: true,
          default_port_conflict_check: true,
          exit_on_forward_failure: true,
          backoff_policy: { initial_delay_ms: 1000, multiplier: 2.0,
                            max_delay_ms: 30000, max_attempts: null },
        },
      },
      isLoading: false,
    } as unknown as ReturnType<typeof useSettings>);

    render(wrap(<AppShell />));
    await waitFor(() =>
      expect(screen.getByText("Janus SSH")).toBeInTheDocument()
    );
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });
});
