import { describe, it, expect } from "vitest";
import { groupProfilesByProject, UNGROUPED_KEY } from "./grouping";
import type { Profile, Project } from "@/lib/schemas";

const project = (id: string, name: string, order: number): Project => ({
  id,
  name,
  color: "blue",
  description: null,
  order,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
});

const profile = (id: string, name: string, project_id: string | null): Profile => ({
  id,
  name,
  ssh_host_alias: "home",
  forwards: [],
  behavior: { enabled: true, auto_reconnect: true, auto_start: false },
  project_id,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
});

describe("groupProfilesByProject", () => {
  it("orders groups by the project's order, ungrouped last", () => {
    const a = project("11111111-1111-4111-8111-111111111111", "a", 1);
    const b = project("22222222-2222-4222-8222-222222222222", "b", 0);
    const groups = groupProfilesByProject(
      [
        profile("aaaaaaaa-0000-4000-8000-000000000001", "in-b", b.id),
        profile("aaaaaaaa-0000-4000-8000-000000000002", "loose", null),
        profile("aaaaaaaa-0000-4000-8000-000000000003", "in-a", a.id),
      ],
      [a, b],
    );
    expect(groups.map((g) => g.key)).toEqual([b.id, a.id, UNGROUPED_KEY]);
  });

  it("keeps the profile order inside a group", () => {
    const a = project("11111111-1111-4111-8111-111111111111", "a", 0);
    const groups = groupProfilesByProject(
      [
        profile("aaaaaaaa-0000-4000-8000-000000000001", "first", a.id),
        profile("aaaaaaaa-0000-4000-8000-000000000002", "second", a.id),
      ],
      [a],
    );
    expect(groups[0].profiles.map((p) => p.name)).toEqual(["first", "second"]);
  });

  it("puts a profile whose project is gone into ungrouped", () => {
    const groups = groupProfilesByProject(
      [profile("aaaaaaaa-0000-4000-8000-000000000001", "orphan", "99999999-9999-4999-8999-999999999999")],
      [],
    );
    expect(groups).toHaveLength(1);
    expect(groups[0].key).toBe(UNGROUPED_KEY);
    expect(groups[0].project).toBeNull();
  });

  it("drops empty groups", () => {
    const a = project("11111111-1111-4111-8111-111111111111", "a", 0);
    expect(groupProfilesByProject([], [a])).toEqual([]);
  });
});
