import { describe, it, expect, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { ProfileListView } from "./ProfileListView";

vi.mock("@/lib/query/profiles", () => ({
  useProfiles: vi.fn(),
}));
vi.mock("@/lib/query/tunnels", () => ({
  useStartTunnel: vi.fn(),
  useStopTunnel: vi.fn(),
}));

import { useProfiles } from "@/lib/query/profiles";
import { useStartTunnel, useStopTunnel } from "@/lib/query/tunnels";

function wrap(node: React.ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <QueryClientProvider client={qc}>
      <I18nextProvider i18n={i18n}>{node}</I18nextProvider>
    </QueryClientProvider>
  );
}

const profile = {
  id: "11111111-1111-1111-1111-111111111111",
  name: "dev",
  ssh_host_alias: "home",
  forwards: [],
  behavior: { enabled: true, auto_reconnect: true, auto_start: false },
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

describe("ProfileListView", () => {
  it("shows empty state when no profiles", async () => {
    vi.mocked(useProfiles).mockReturnValue({
      data: [], isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useProfiles>);
    vi.mocked(useStartTunnel).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useStartTunnel>);
    vi.mocked(useStopTunnel).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useStopTunnel>);

    render(wrap(<ProfileListView />));
    await waitFor(() =>
      expect(screen.getByText(/No profiles yet/i)).toBeInTheDocument()
    );
  });

  it("renders a ProfileRow per profile and wires start/stop", async () => {
    const mutate = vi.fn();
    vi.mocked(useProfiles).mockReturnValue({
      data: [profile], isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useProfiles>);
    vi.mocked(useStartTunnel).mockReturnValue({ mutate } as unknown as ReturnType<typeof useStartTunnel>);
    vi.mocked(useStopTunnel).mockReturnValue({ mutate } as unknown as ReturnType<typeof useStopTunnel>);

    render(wrap(<ProfileListView />));
    await waitFor(() =>
      expect(screen.getByTestId(`profile-row-${profile.id}`)).toBeInTheDocument()
    );
    await userEvent.click(screen.getByRole("button", { name: /start/i }));
    expect(mutate).toHaveBeenCalledWith(profile.id);
    await userEvent.click(screen.getByRole("button", { name: /stop/i }));
    expect(mutate).toHaveBeenCalledWith(profile.id);
  });
});
