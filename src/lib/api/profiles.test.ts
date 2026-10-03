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
});

describe("createProfile", () => {
  it("invokes 'create_profile' with the full input", async () => {
    invokeMock.mockResolvedValueOnce({
      id: "11111111-1111-1111-1111-111111111111",
      name: "dev",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    });
    const result = await createProfile({
      name: "dev",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
    });
    expect(result.name).toBe("dev");
    expect(invokeMock).toHaveBeenCalledWith("create_profile", {
      name: "dev",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
    });
  });
});

describe("deleteProfile / duplicateProfile / updateProfile", () => {
  it("deleteProfile passes the id", async () => {
    invokeMock.mockResolvedValueOnce(null);
    await deleteProfile("11111111-1111-1111-1111-111111111111");
    expect(invokeMock).toHaveBeenCalledWith(
      "delete_profile",
      { id: "11111111-1111-1111-1111-111111111111" }
    );
  });

  it("duplicateProfile passes the id", async () => {
    invokeMock.mockResolvedValueOnce({
      id: "22222222-2222-2222-2222-222222222222",
      name: "dev (copy)",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    });
    const copy = await duplicateProfile("11111111-1111-1111-1111-111111111111");
    expect(copy.id).toBe("22222222-2222-2222-2222-222222222222");
  });

  it("updateProfile passes the full profile", async () => {
    invokeMock.mockResolvedValueOnce(null);
    await updateProfile({
      id: "11111111-1111-1111-1111-111111111111",
      name: "dev2",
      ssh_host_alias: "home",
      forwards: [],
      behavior: { enabled: true, auto_reconnect: true, auto_start: false },
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    });
    expect(invokeMock.mock.calls[0][0]).toBe("update_profile");
  });
});
