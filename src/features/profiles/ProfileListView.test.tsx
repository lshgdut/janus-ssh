import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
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
  project_id: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

type Profiles = ReturnType<typeof useProfiles>["data"];

/** Every mutation the view reads, with a `mutate` spy each. */
const mutations = {
  start: vi.fn(),
  stop: vi.fn(),
  create: vi.fn(),
  update: vi.fn(),
  remove: vi.fn(),
  duplicate: vi.fn(),
};

/** Put the list and the engine's tunnel states in a known shape. */
function mockState(profiles: Profiles, tunnels: unknown[] = []) {
  vi.mocked(useProfiles).mockReturnValue({
    data: profiles, isLoading: false, isError: false, error: null,
  } as unknown as ReturnType<typeof useProfiles>);
  vi.mocked(useTunnels).mockReturnValue({ data: tunnels } as unknown as ReturnType<typeof useTunnels>);
  vi.mocked(useStartTunnel).mockReturnValue({ mutate: mutations.start } as unknown as ReturnType<typeof useStartTunnel>);
  vi.mocked(useStopTunnel).mockReturnValue({ mutate: mutations.stop } as unknown as ReturnType<typeof useStopTunnel>);
  vi.mocked(useCreateProfile).mockReturnValue({ mutate: mutations.create, isPending: false } as unknown as ReturnType<typeof useCreateProfile>);
  vi.mocked(useUpdateProfile).mockReturnValue({ mutate: mutations.update, isPending: false } as unknown as ReturnType<typeof useUpdateProfile>);
  vi.mocked(useDeleteProfile).mockReturnValue({ mutate: mutations.remove } as unknown as ReturnType<typeof useDeleteProfile>);
  vi.mocked(useDuplicateProfile).mockReturnValue({ mutate: mutations.duplicate } as unknown as ReturnType<typeof useDuplicateProfile>);
}

beforeEach(() => {
  for (const spy of Object.values(mutations)) spy.mockReset();
});

describe("ProfileListView", () => {
  it("shows empty state when no profiles", async () => {
    mockState([]);
    render(wrap(<ProfileListView />));
    await waitFor(() =>
      expect(screen.getByText(/No profiles yet/i)).toBeInTheDocument()
    );
  });

  it("renders a ProfileRow per profile and wires start", async () => {
    mockState([profile]);
    render(wrap(<ProfileListView />));
    await waitFor(() =>
      expect(screen.getByTestId(`profile-row-${profile.id}`)).toBeInTheDocument()
    );
    await userEvent.click(screen.getByRole("button", { name: /start/i }));
    expect(mutations.start).toHaveBeenCalledWith(profile.id);
    // Nothing to stop: the engine has never started this tunnel.
    expect(screen.getByRole("button", { name: /stop/i })).toBeDisabled();
  });

  it("wires stop for a tunnel the engine reports as running", async () => {
    mockState([profile], [
      {
        profile_id: profile.id,
        state: "Running",
        pid: 4242,
        started_at: "2026-01-01T00:00:00Z",
        stopped_at: null,
        last_error: null,
      },
    ]);
    render(wrap(<ProfileListView />));
    await userEvent.click(
      await screen.findByRole("button", { name: /stop/i })
    );
    expect(mutations.stop).toHaveBeenCalledWith(profile.id);
  });

  it("opens the editor in a drawer when New Profile is clicked", async () => {
    mockState([]);
    render(wrap(<ProfileListView />));
    // The drawer is not mounted while it is closed.
    expect(screen.queryByTestId("profile-editor")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /new profile/i }));
    expect(await screen.findByTestId("profile-editor")).toBeInTheDocument();
    // It overlays the list rather than pushing it: the page behind it is
    // still there, and the editor is a dialog.
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("creates a profile from the editor", async () => {
    mockState([]);
    render(wrap(<ProfileListView />));
    await userEvent.click(screen.getByRole("button", { name: /new profile/i }));
    await userEvent.type(await screen.findByLabelText(/^name$/i), "prod");
    await userEvent.type(screen.getByLabelText(/ssh host/i), "bastion");
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));

    expect(mutations.create).toHaveBeenCalledWith(
      {
        name: "prod",
        sshHostAlias: "bastion",
        forwards: [],
        behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      },
      // The drawer closes on success only, so a failed save keeps the form.
      expect.objectContaining({ onSuccess: expect.any(Function) })
    );
  });

  it("keeps the drawer open with the input when the save fails", async () => {
    mockState([]);
    render(wrap(<ProfileListView />));
    await userEvent.click(screen.getByRole("button", { name: /new profile/i }));
    await userEvent.type(await screen.findByLabelText(/^name$/i), "prod");
    await userEvent.type(screen.getByLabelText(/ssh host/i), "bastion");
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));

    // The mocked mutate never calls onSuccess — which is what a rejected
    // save looks like from here.
    expect(screen.getByTestId("profile-editor")).toBeInTheDocument();
    expect(screen.getByLabelText(/^name$/i)).toHaveValue("prod");
  });

  it("opens the editor with the profile when Edit is clicked", async () => {
    mockState([profile]);
    render(wrap(<ProfileListView />));
    await userEvent.click(await screen.findByRole("button", { name: /^edit$/i }));
    const nameField = await screen.findByLabelText(/^name$/i);
    expect((nameField as HTMLInputElement).value).toBe("dev");
  });

  it("deletes a profile only after the confirmation", async () => {
    mockState([profile]);
    render(wrap(<ProfileListView />));
    await userEvent.click(await screen.findByRole("button", { name: /^delete$/i }));
    expect(mutations.remove).not.toHaveBeenCalled();

    const dialog = await screen.findByRole("dialog");
    await userEvent.click(
      within(dialog).getByRole("button", { name: /^delete$/i })
    );
    expect(mutations.remove).toHaveBeenCalledWith(profile.id);
  });

  it("shows the tunnel state the engine reports and disables Start", async () => {
    mockState([profile], [
      {
        profile_id: profile.id,
        state: "Running",
        pid: 4242,
        started_at: "2026-01-01T00:00:00Z",
        stopped_at: null,
        last_error: null,
      },
    ]);
    render(wrap(<ProfileListView />));
    await waitFor(() =>
      expect(screen.getByTestId(`profile-state-${profile.id}`)).toHaveTextContent(
        "Running"
      )
    );
    expect(screen.getByRole("button", { name: /start/i })).toBeDisabled();
  });
});
