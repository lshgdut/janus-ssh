import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { ProfileEditor } from "./ProfileEditor";
import type { Profile } from "@/lib/schemas";

vi.mock("@/lib/query/ssh-config", () => ({
  useSshHosts: vi.fn(),
}));
vi.mock("@/lib/query/projects", () => ({
  useProjects: vi.fn(),
}));

import { useSshHosts } from "@/lib/query/ssh-config";
import { useProjects } from "@/lib/query/projects";

const project = {
  id: "22222222-2222-2222-2222-222222222222",
  name: "payments",
  color: "blue",
  description: null,
  order: 0,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

const profile = {
  id: "11111111-1111-1111-1111-111111111111",
  name: "dev",
  ssh_host_alias: "home",
  forwards: [],
  behavior: { enabled: true, auto_reconnect: true, auto_start: false },
  project_id: project.id,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

function mockProjects(projects: unknown[]) {
  vi.mocked(useProjects).mockReturnValue({
    data: projects,
  } as unknown as ReturnType<typeof useProjects>);
  vi.mocked(useSshHosts).mockReturnValue({
    data: [],
  } as unknown as ReturnType<typeof useSshHosts>);
}

function renderEditor(profileToEdit?: Profile) {
  const onSubmit = vi.fn();
  render(
    <I18nextProvider i18n={i18n}>
      <ProfileEditor
        open
        profile={profileToEdit}
        onOpenChange={() => {}}
        onSubmit={onSubmit}
      />
    </I18nextProvider>
  );
  return onSubmit;
}

/** The project field — the Combobox works on the project's *name*. */
function projectField(): HTMLInputElement {
  return screen.getByLabelText(/^project$/i) as HTMLInputElement;
}

describe("ProfileEditor", () => {
  it("shows the project's name for a profile that is in one", () => {
    mockProjects([project]);
    renderEditor(profile);
    expect(projectField().value).toBe("payments");
  });

  it("sends the project's id when the profile is saved", async () => {
    mockProjects([project]);
    const onSubmit = renderEditor(profile);
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({ projectId: project.id })
    );
  });

  it("takes the profile out of its project when the field is emptied", async () => {
    mockProjects([project]);
    const onSubmit = renderEditor(profile);
    // An empty field is how the profile leaves its project — the name must
    // not spring back.
    await userEvent.clear(projectField());
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({ projectId: null })
    );
  });

  it("sends no project for a profile that is not in one", async () => {
    mockProjects([project]);
    const onSubmit = renderEditor({ ...profile, project_id: null });
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({ projectId: null })
    );
  });

  it("refuses to save a name that matches no project", async () => {
    mockProjects([project]);
    const onSubmit = renderEditor(profile);
    // A typo — "Paymets" names no project.
    await userEvent.clear(projectField());
    await userEvent.type(projectField(), "Paymets");

    // The save is refused: submitting `null` would silently take the
    // profile out of its project.
    expect(screen.getByRole("button", { name: /^save$/i })).toBeDisabled();
    expect(screen.getByText(/no project named/i)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("saves again once the name names a project", async () => {
    mockProjects([project]);
    const onSubmit = renderEditor(profile);
    await userEvent.clear(projectField());
    await userEvent.type(projectField(), "Paymets");
    expect(screen.getByRole("button", { name: /^save$/i })).toBeDisabled();

    // The name is corrected: the save works again.
    await userEvent.clear(projectField());
    await userEvent.type(projectField(), project.name);
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({ projectId: project.id })
    );
  });

  it("accepts a project name that differs only in case", async () => {
    mockProjects([project]);
    const onSubmit = renderEditor(profile);
    // The Combobox filters case-insensitively — "Payments" shows the
    // project "payments" in the dropdown, so the save must accept it too.
    await userEvent.clear(projectField());
    await userEvent.type(projectField(), "Payments");

    expect(screen.getByRole("button", { name: /^save$/i })).toBeEnabled();
    await userEvent.click(screen.getByRole("button", { name: /^save$/i }));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({ projectId: project.id })
    );
  });
});
