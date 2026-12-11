import { describe, it, expect, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { ProjectGroup } from "./ProjectGroup";
import type { Profile, Project } from "@/lib/schemas";

const project: Project = {
  id: "11111111-1111-4111-8111-111111111111",
  name: "payments",
  color: "blue",
  description: "prod, do not touch",
  order: 0,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

const profile: Profile = {
  id: "aaaaaaaa-0000-4000-8000-000000000001",
  name: "prod-db",
  ssh_host_alias: "bastion",
  forwards: [],
  behavior: { enabled: true, auto_reconnect: true, auto_start: false },
  project_id: project.id,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

function renderGroup(overrides: Partial<Parameters<typeof ProjectGroup>[0]> = {}) {
  const props = {
    group: { key: project.id, project, profiles: [profile] },
    stateOf: () => undefined,
    collapsed: false,
    onToggleCollapsed: vi.fn(),
    selected: new Set<string>(),
    onSelect: vi.fn(),
    onStart: vi.fn(),
    onStop: vi.fn(),
    onEditProfile: vi.fn(),
    onDuplicateProfile: vi.fn(),
    onDeleteProfile: vi.fn(),
    onStartAll: vi.fn(),
    onStopAll: vi.fn(),
    onEditProject: vi.fn(),
    onMoveUp: vi.fn(),
    onMoveDown: vi.fn(),
    onDeleteProject: vi.fn(),
    ...overrides,
  };
  render(
    <I18nextProvider i18n={i18n}>
      <ProjectGroup {...props} />
    </I18nextProvider>,
  );
  return props;
}

/** The project's own actions — the profile row carries the same labels. */
function header() {
  return within(screen.getByTestId("project-group-header"));
}

describe("ProjectGroup", () => {
  it("shows the name, the description and the running count", () => {
    renderGroup({ stateOf: () => "Running" });
    expect(screen.getByText("payments")).toBeInTheDocument();
    expect(screen.getByText("prod, do not touch")).toBeInTheDocument();
    expect(screen.getByText("1/1 running")).toBeInTheDocument();
  });

  it("counts only Running tunnels", () => {
    renderGroup({ stateOf: () => "Reconnecting" });
    expect(screen.getByText("0/1 running")).toBeInTheDocument();
  });

  it("hides the rows when collapsed and toggles on click", async () => {
    const props = renderGroup({ collapsed: true });
    expect(screen.queryByTestId(`profile-row-${profile.id}`)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /payments/i }));
    expect(props.onToggleCollapsed).toHaveBeenCalled();
  });

  it("wires start all and stop all", async () => {
    const props = renderGroup({ stateOf: () => "Stopped" });
    await userEvent.click(screen.getByRole("button", { name: /start all/i }));
    expect(props.onStartAll).toHaveBeenCalled();
    // 没有任何活跃隧道时，「全部停止」不可点。
    expect(screen.getByRole("button", { name: /stop all/i })).toBeDisabled();
  });

  it("stops every member of the group when one is running", async () => {
    const props = renderGroup({ stateOf: () => "Running" });
    const stopAll = screen.getByRole("button", { name: /stop all/i });
    expect(stopAll).not.toBeDisabled();
    await userEvent.click(stopAll);
    expect(props.onStopAll).toHaveBeenCalled();
  });

  it("hides start all and stop all for the ungrouped group", () => {
    // The ungrouped group is not a project — there is nothing to run.
    renderGroup({
      group: { key: "ungrouped", project: null, profiles: [profile] },
    });
    expect(screen.queryByRole("button", { name: /start all/i })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /stop all/i })).not.toBeInTheDocument();
  });

  it("wires the project actions", async () => {
    const props = renderGroup();
    await userEvent.click(header().getByRole("button", { name: /^edit$/i }));
    expect(props.onEditProject).toHaveBeenCalled();
    await userEvent.click(header().getByRole("button", { name: /move up/i }));
    expect(props.onMoveUp).toHaveBeenCalled();
    await userEvent.click(header().getByRole("button", { name: /move down/i }));
    expect(props.onMoveDown).toHaveBeenCalled();
  });

  it("asks before deleting a project", async () => {
    const props = renderGroup();
    await userEvent.click(header().getByRole("button", { name: /^delete$/i }));
    expect(screen.getByText(/go back to Ungrouped/i)).toBeInTheDocument();
    const dialog = await screen.findByRole("dialog");
    // 先问，再删 —— 打开对话框不等于删除。
    expect(props.onDeleteProject).not.toHaveBeenCalled();
    await userEvent.click(
      within(dialog).getByRole("button", { name: /^delete$/i, hidden: false })
    );
    expect(props.onDeleteProject).toHaveBeenCalled();
  });
});
