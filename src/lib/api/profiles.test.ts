import { describe, it, expect, vi, beforeEach } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import {
  listProfiles,
  createProfile,
  updateProfile,
  deleteProfile,
  duplicateProfile,
} from "./profiles";

beforeEach(() => invokeMock.mockReset());

describe("listProfiles", () => {
  it("invokes 'list_profiles' and parses result", async () => {
    invokeMock.mockResolvedValueOnce([]);
    const result = await listProfiles();
    expect(result).toEqual([]);
    expect(invokeMock).toHaveBeenCalledWith("list_profiles");
  });

  it("keeps project_id — zod must not strip the profile's project binding", async () => {
    invokeMock.mockResolvedValueOnce([
      {
        id: "11111111-1111-4111-8111-111111111111",
        name: "dev",
        ssh_host_alias: "home",
        forwards: [],
        behavior: { enabled: true, auto_reconnect: true, auto_start: false },
        project_id: "22222222-2222-4222-8222-222222222222",
        created_at: "2026-01-01T00:00:00Z",
        updated_at: "2026-01-01T00:00:00Z",
      },
    ]);
    const [profile] = await listProfiles();
    expect(profile.project_id).toBe("22222222-2222-4222-8222-222222222222");
  });

  it("defaults project_id to null when the engine predates projects", async () => {
    invokeMock.mockResolvedValueOnce([
      {
        id: "11111111-1111-4111-8111-111111111111",
        name: "dev",
        ssh_host_alias: "home",
        forwards: [],
        behavior: { enabled: true, auto_reconnect: true, auto_start: false },
        created_at: "2026-01-01T00:00:00Z",
        updated_at: "2026-01-01T00:00:00Z",
      },
    ]);
    const [profile] = await listProfiles();
    expect(profile.project_id).toBeNull();
  });
});

describe("createProfile", () => {
  it("invokes 'create_profile' with the full input", async () => {
    invokeMock.mockResolvedValueOnce({
      id: "11111111-1111-4111-8111-111111111111",
      name: "dev",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    });
    const result = await createProfile({
      name: "dev",
      sshHostAlias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      projectId: null,
    });
    expect(result.name).toBe("dev");
    expect(invokeMock).toHaveBeenCalledWith("create_profile", {
      name: "dev",
      sshHostAlias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      projectId: null,
    });
  });
});

describe("deleteProfile / duplicateProfile / updateProfile", () => {
  it("deleteProfile passes the id", async () => {
    invokeMock.mockResolvedValueOnce(null);
    await deleteProfile("11111111-1111-4111-8111-111111111111");
    expect(invokeMock).toHaveBeenCalledWith(
      "delete_profile",
      { id: "11111111-1111-4111-8111-111111111111" }
    );
  });

  it("duplicateProfile passes the id", async () => {
    invokeMock.mockResolvedValueOnce({
      id: "22222222-2222-4222-8222-222222222222",
      name: "dev (copy)",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    });
    const copy = await duplicateProfile("11111111-1111-4111-8111-111111111111");
    expect(copy.id).toBe("22222222-2222-4222-8222-222222222222");
  });

  it("updateProfile passes the full profile", async () => {
    invokeMock.mockResolvedValueOnce(null);
    await updateProfile({
      id: "11111111-1111-4111-8111-111111111111",
      name: "dev2",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      project_id: "22222222-2222-4222-8222-222222222222",
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    });
    expect(invokeMock.mock.calls[0][0]).toBe("update_profile");
    // The project binding travels with the update — dropping it would
    // silently ungroup the profile on the Rust side.
    expect(invokeMock.mock.calls[0][1]).toEqual({
      profile: expect.objectContaining({
        project_id: "22222222-2222-4222-8222-222222222222",
      }),
    });
  });
});
