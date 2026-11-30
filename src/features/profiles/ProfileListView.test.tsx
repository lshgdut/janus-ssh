import { describe, it, expect, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { ProfileListView } from "./ProfileListView";

vi.mock("@/lib/query/profiles", () => ({
  useProfiles: vi.fn(),
  useCreateProfile: vi.fn(),
  useUpdateProfile: vi.fn(),
  useDeleteProfile: vi.fn(),
  useDuplicateProfile: vi.fn(),
}));
vi.mock("@/lib/query/tunnels", () => ({
  useStartTunnel: vi.fn(),
  useStopTunnel: vi.fn(),
  useTunnels: vi.fn(),
}));

import {
  useProfiles,
  useCreateProfile,
  useUpdateProfile,
  useDeleteProfile,
  useDuplicateProfile,
} from "@/lib/query/profiles";
import { useStartTunnel, useStopTunnel, useTunnels } from "@/lib/query/tunnels";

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
    vi.mocked(useTunnels).mockReturnValue({ data: [] } as unknown as ReturnType<typeof useTunnels>);
    vi.mocked(useCreateProfile).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useCreateProfile>);
    vi.mocked(useUpdateProfile).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useUpdateProfile>);
    vi.mocked(useDeleteProfile).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useDeleteProfile>);
    vi.mocked(useDuplicateProfile).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useDuplicateProfile>);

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
    vi.mocked(useTunnels).mockReturnValue({ data: [] } as unknown as ReturnType<typeof useTunnels>);
    vi.mocked(useCreateProfile).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useCreateProfile>);
    vi.mocked(useUpdateProfile).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useUpdateProfile>);
    vi.mocked(useDeleteProfile).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useDeleteProfile>);
    vi.mocked(useDuplicateProfile).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useDuplicateProfile>);

    render(wrap(<ProfileListView />));
    await waitFor(() =>
      expect(screen.getByTestId(`profile-row-${profile.id}`)).toBeInTheDocument()
    );
    await userEvent.click(screen.getByRole("button", { name: /start/i }));
    expect(mutate).toHaveBeenCalledWith(profile.id);
    await userEvent.click(screen.getByRole("button", { name: /stop/i }));
    expect(mutate).toHaveBeenCalledWith(profile.id);
  });

  it("opens the editor when New Profile is clicked", async () => {
    vi.mocked(useProfiles).mockReturnValue({
      data: [], isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useProfiles>);
    vi.mocked(useTunnels).mockReturnValue({ data: [] } as unknown as ReturnType<typeof useTunnels>);

    render(wrap(<ProfileListView />));
    expect(screen.queryByTestId("profile-editor")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /new profile/i }));
    expect(await screen.findByTestId("profile-editor")).toBeInTheDocument();
  });

  it("creates a profile from the editor", async () => {
    const mutate = vi.fn();
    vi.mocked(useProfiles).mockReturnValue({
      data: [], isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useProfiles>);
    vi.mocked(useTunnels).mockReturnValue({ data: [] } as unknown as ReturnType<typeof useTunnels>);
    vi.mocked(useCreateProfile).mockReturnValue({ mutate } as unknown as ReturnType<typeof useCreateProfile>);

    render(wrap(<ProfileListView />));
    await userEvent.click(screen.getByRole("button", { name: /new profile/i }));
    await userEvent.type(await screen.findByLabelText(/^name$/i), "prod");
    await userEvent.type(screen.getByLabelText(/ssh host/i), "bastion");
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));

    expect(mutate).toHaveBeenCalledWith({
      name: "prod",
      sshHostAlias: "bastion",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
    });
  });

  it("opens the editor with the profile when Edit is clicked", async () => {
    vi.mocked(useProfiles).mockReturnValue({
      data: [profile], isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useProfiles>);
    vi.mocked(useTunnels).mockReturnValue({ data: [] } as unknown as ReturnType<typeof useTunnels>);

    render(wrap(<ProfileListView />));
    await userEvent.click(await screen.findByRole("button", { name: /^edit$/i }));
    const nameField = await screen.findByLabelText(/^name$/i);
    expect((nameField as HTMLInputElement).value).toBe("dev");
  });

  it("deletes a profile only after the confirmation", async () => {
    const mutate = vi.fn();
    vi.mocked(useProfiles).mockReturnValue({
      data: [profile], isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useProfiles>);
    vi.mocked(useTunnels).mockReturnValue({ data: [] } as unknown as ReturnType<typeof useTunnels>);
    vi.mocked(useDeleteProfile).mockReturnValue({ mutate } as unknown as ReturnType<typeof useDeleteProfile>);

    render(wrap(<ProfileListView />));
    await userEvent.click(await screen.findByRole("button", { name: /^delete$/i }));
    expect(mutate).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: /^delete$/i, hidden: false }));
    expect(mutate).toHaveBeenCalledWith(profile.id);
  });

  it("shows the tunnel state the engine reports and disables Start", async () => {
    vi.mocked(useProfiles).mockReturnValue({
      data: [profile], isLoading: false, isError: false, error: null,
    } as unknown as ReturnType<typeof useProfiles>);
    vi.mocked(useStartTunnel).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useStartTunnel>);
    vi.mocked(useStopTunnel).mockReturnValue({ mutate: vi.fn() } as unknown as ReturnType<typeof useStopTunnel>);
    vi.mocked(useTunnels).mockReturnValue({
      data: [
        {
          profile_id: profile.id,
          state: "Running",
          pid: 4242,
          started_at: "2026-01-01T00:00:00Z",
          stopped_at: null,
          last_error: null,
        },
      ],
    } as unknown as ReturnType<typeof useTunnels>);

    render(wrap(<ProfileListView />));
    await waitFor(() =>
      expect(screen.getByTestId(`profile-state-${profile.id}`)).toHaveTextContent(
        "Running"
      )
    );
    expect(screen.getByRole("button", { name: /start/i })).toBeDisabled();
  });
});
