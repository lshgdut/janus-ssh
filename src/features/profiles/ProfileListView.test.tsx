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
vi.mock("@/lib/query/projects", () => ({
  useProjects: vi.fn(),
  useCreateProject: vi.fn(),
  useUpdateProject: vi.fn(),
  useDeleteProject: vi.fn(),
  useReorderProjects: vi.fn(),
  useAssignProfiles: vi.fn(),
  useStartProject: vi.fn(),
  useStopProject: vi.fn(),
}));

import {
  useProfiles,
  useCreateProfile,
  useUpdateProfile,
  useDeleteProfile,
  useDuplicateProfile,
} from "@/lib/query/profiles";
import { useStartTunnel, useStopTunnel, useTunnels } from "@/lib/query/tunnels";
import {
  useProjects,
  useCreateProject,
  useUpdateProject,
  useDeleteProject,
  useReorderProjects,
  useAssignProfiles,
  useStartProject,
  useStopProject,
} from "@/lib/query/projects";

function wrap(node: React.ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <QueryClientProvider client={qc}>
      <I18nextProvider i18n={i18n}>{node}</I18nextProvider>
    </QueryClientProvider>
  );
}

const profile = {
  id: "11111111-1111-4111-8111-111111111111",
  name: "dev",
  ssh_host_alias: "home",
  forwards: [],
  behavior: { enabled: true, auto_reconnect: true, auto_start: false },
  project_id: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

const project = {
  id: "22222222-2222-4222-8222-222222222222",
  name: "payments",
  color: "blue",
  description: null,
  order: 0,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

/** A second project, to move a profile into. */
const otherProject = {
  ...project,
  id: "33333333-3333-4333-8333-333333333333",
  name: "infra",
  order: 1,
};

/** Three projects: two with profiles, one empty in between. */
const alpha = { ...project, id: "44444444-4444-4444-8444-444444444444", name: "alpha", order: 0 };
const beta = { ...project, id: "55555555-5555-4555-8555-555555555555", name: "beta", order: 1 };
const gamma = { ...project, id: "66666666-6666-4666-8666-666666666666", name: "gamma", order: 2 };

const profileA = "77777777-7777-4777-8777-777777777777";
const profileB = "88888888-8888-8888-8888-888888888888";

type Profiles = ReturnType<typeof useProfiles>["data"];

/** Every mutation the view reads, with a `mutate` spy each. */
const mutations = {
  start: vi.fn(),
  stop: vi.fn(),
  create: vi.fn(),
  update: vi.fn(),
  remove: vi.fn(),
  duplicate: vi.fn(),
  startProject: vi.fn(),
  stopProject: vi.fn(),
  assign: vi.fn(),
  removeProject: vi.fn(),
  reorder: vi.fn(),
};

/** Put the list, the engine's tunnel states and the projects in a known
 *  shape. */
function mockState(
  profiles: Profiles,
  tunnels: unknown[] = [],
  projects: unknown[] = []
) {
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
  vi.mocked(useProjects).mockReturnValue({ data: projects } as unknown as ReturnType<typeof useProjects>);
  vi.mocked(useCreateProject).mockReturnValue({ mutate: vi.fn(), isPending: false } as unknown as ReturnType<typeof useCreateProject>);
  vi.mocked(useUpdateProject).mockReturnValue({ mutate: vi.fn(), isPending: false } as unknown as ReturnType<typeof useUpdateProject>);
  vi.mocked(useDeleteProject).mockReturnValue({ mutate: mutations.removeProject } as unknown as ReturnType<typeof useDeleteProject>);
  vi.mocked(useReorderProjects).mockReturnValue({ mutate: mutations.reorder } as unknown as ReturnType<typeof useReorderProjects>);
  vi.mocked(useAssignProfiles).mockReturnValue({ mutate: mutations.assign } as unknown as ReturnType<typeof useAssignProfiles>);
  vi.mocked(useStartProject).mockReturnValue({ mutate: mutations.startProject } as unknown as ReturnType<typeof useStartProject>);
  vi.mocked(useStopProject).mockReturnValue({ mutate: mutations.stopProject } as unknown as ReturnType<typeof useStopProject>);
}

beforeEach(() => {
  for (const spy of Object.values(mutations)) spy.mockReset();
  // The group mode and the collapsed groups live in localStorage — they
  // would leak from one test into the next.
  window.localStorage.clear();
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
    // The group's "Start all" lives next to the row's "Start" — the
    // query names the row's button exactly.
    await userEvent.click(screen.getByRole("button", { name: /^start$/i }));
    expect(mutations.start).toHaveBeenCalledWith(profile.id);
    // Nothing to stop: the engine has never started this tunnel.
    expect(screen.getByRole("button", { name: /^stop$/i })).toBeDisabled();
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
      await screen.findByRole("button", { name: /^stop$/i })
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
        projectId: null,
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
    expect(screen.getByRole("button", { name: /^start$/i })).toBeDisabled();
  });

  it("groups the profiles by project by default", async () => {
    mockState(
      [{ ...profile, project_id: project.id }],
      [
        {
          profile_id: profile.id,
          state: "Running",
          pid: 4242,
          started_at: "2026-01-01T00:00:00Z",
          stopped_at: null,
          last_error: null,
        },
      ],
      [project]
    );
    render(wrap(<ProfileListView />));
    expect(await screen.findByText("payments")).toBeInTheDocument();
    expect(screen.getByText("1/1 running")).toBeInTheDocument();
  });

  it("shows a flat list in the All mode", async () => {
    mockState([{ ...profile, project_id: project.id }], [], [project]);
    render(wrap(<ProfileListView />));
    await screen.findByText("payments");
    await userEvent.click(screen.getByRole("button", { name: /^all$/i }));
    expect(screen.queryByText("payments")).not.toBeInTheDocument();
    expect(screen.getByTestId(`profile-row-${profile.id}`)).toBeInTheDocument();
  });

  it("wires start all for a project", async () => {
    mockState([{ ...profile, project_id: project.id }], [], [project]);
    render(wrap(<ProfileListView />));
    await userEvent.click(await screen.findByRole("button", { name: /start all/i }));
    expect(mutations.startProject).toHaveBeenCalledWith(project.id);
  });

  it("moves the selected profiles out of their project", async () => {
    mockState([{ ...profile, project_id: project.id }], [], [project]);
    render(wrap(<ProfileListView />));
    await screen.findByText("payments");
    await userEvent.click(screen.getByRole("checkbox", { name: profile.name }));
    await userEvent.click(screen.getByRole("button", { name: /remove from project/i }));
    expect(mutations.assign).toHaveBeenCalledWith({
      projectId: null,
      profileIds: [profile.id],
    });
  });

  it("puts a profile without a project into the ungrouped group", async () => {
    mockState([profile], [], [project]);
    render(wrap(<ProfileListView />));
    expect(await screen.findByText("Ungrouped")).toBeInTheDocument();
  });

  it("keeps the project on the profile when it is edited", async () => {
    mockState([{ ...profile, project_id: project.id }], [], [project]);
    render(wrap(<ProfileListView />));
    const row = await screen.findByTestId(`profile-row-${profile.id}`);
    // The group header carries an "Edit" of its own — the row's is the one.
    await userEvent.click(
      within(row).getByRole("button", { name: /^edit$/i })
    );
    await userEvent.click(await screen.findByRole("button", { name: /^save$/i }));

    // The whole profile goes back, project included: dropping `project_id`
    // here would silently unbind the profile from its project.
    expect(mutations.update).toHaveBeenCalledWith(
      expect.objectContaining({
        id: profile.id,
        project_id: project.id,
      }),
      expect.objectContaining({ onSuccess: expect.any(Function) })
    );
  });

  it("sends the new project when the profile is moved to another one", async () => {
    mockState(
      [{ ...profile, project_id: project.id }],
      [],
      [project, otherProject],
    );
    render(wrap(<ProfileListView />));
    const row = await screen.findByTestId(`profile-row-${profile.id}`);
    await userEvent.click(
      within(row).getByRole("button", { name: /^edit$/i })
    );

    // The project field is a free-text combobox: the new project's **name**
    // goes in, and the editor resolves it back to the id.
    const projectField = await screen.findByLabelText(/^project$/i);
    await userEvent.clear(projectField);
    await userEvent.type(projectField, otherProject.name);
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));

    // The *new* id, not the one the profile came in with.
    expect(mutations.update).toHaveBeenCalledWith(
      expect.objectContaining({
        id: profile.id,
        project_id: otherProject.id,
      }),
      expect.objectContaining({ onSuccess: expect.any(Function) })
    );
  });

  it("moves a project against the order the user sees", async () => {
    // An empty project sits between the two visible ones. It has no group
    // and cannot be a neighbour of anything on screen, so it must not
    // shift the index a move is computed from.
    mockState(
      [
        { ...profile, id: profileA, name: "alpha", project_id: alpha.id },
        { ...profile, id: profileB, name: "beta", project_id: gamma.id },
      ],
      [],
      [alpha, beta, gamma],
    );
    render(wrap(<ProfileListView />));
    const headers = await screen.findAllByTestId("project-group-header");
    // The empty project has no group: only the two populated ones show.
    expect(headers).toHaveLength(2);

    // The first visible project has nothing above it.
    expect(
      within(headers[0]).queryByRole("button", { name: /move up/i }),
    ).not.toBeInTheDocument();

    await userEvent.click(
      within(headers[1]).getByRole("button", { name: /move up/i }),
    );

    const payload = mutations.reorder.mock.calls[0][0] as string[];
    // The engine's `reorder` names **every** project exactly once.
    expect(payload).toHaveLength(3);
    expect([...payload].sort()).toEqual(
      [alpha.id, beta.id, gamma.id].sort(),
    );
    // And the moved project ends up above the one it was swapped with —
    // the visible neighbour, not the empty project in between.
    expect(payload.indexOf(gamma.id)).toBeLessThan(payload.indexOf(alpha.id));
  });

  it("does not move a profile that no longer exists", async () => {
    mockState(
      [
        { ...profile, id: profileA, name: "alpha", project_id: project.id },
        { ...profile, id: profileB, name: "beta", project_id: project.id },
      ],
      [],
      [project],
    );
    const { rerender } = render(wrap(<ProfileListView />));
    await userEvent.click(
      await screen.findByRole("checkbox", { name: "alpha" }),
    );
    await userEvent.click(
      await screen.findByRole("checkbox", { name: "beta" }),
    );

    // "alpha" is deleted while it is selected.
    vi.mocked(useProfiles).mockReturnValue({
      data: [{ ...profile, id: profileB, name: "beta", project_id: project.id }],
      isLoading: false,
      isError: false,
      error: null,
    } as unknown as ReturnType<typeof useProfiles>);
    rerender(wrap(<ProfileListView />));

    await userEvent.click(
      await screen.findByRole("button", { name: /remove from project/i }),
    );
    // The engine would answer `ProfileNotFound` for the deleted one.
    expect(mutations.assign).toHaveBeenCalledWith({
      projectId: null,
      profileIds: [profileB],
    });
  });
});
