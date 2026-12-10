import type { Profile, Project } from "@/lib/schemas";

/** The key of the group that holds every profile without a project. */
export const UNGROUPED_KEY = "ungrouped";

export interface ProfileGroup {
  key: string;
  /** `null` for the ungrouped group. */
  project: Project | null;
  profiles: Profile[];
}

/**
 * Group the profiles by their project.
 *
 * - projects come in `order` ascending;
 * - the ungrouped group is **always last**;
 * - inside a group the profiles keep the order they came in;
 * - a `project_id` that names a project nobody has is treated as ungrouped
 *   (a stale id must never make a profile disappear);
 * - a group with no profiles is dropped — an empty project has nothing to
 *   show, and profiles are moved into it from the editor or the selection bar.
 */
export function groupProfilesByProject(
  profiles: Profile[],
  projects: Project[],
): ProfileGroup[] {
  const byId = new Map(projects.map((p) => [p.id, p]));
  const groups = new Map<string, ProfileGroup>();
  for (const project of [...projects].sort((a, b) => a.order - b.order)) {
    groups.set(project.id, { key: project.id, project, profiles: [] });
  }
  const ungrouped: ProfileGroup = {
    key: UNGROUPED_KEY,
    project: null,
    profiles: [],
  };

  for (const profile of profiles) {
    const project = profile.project_id ? byId.get(profile.project_id) : undefined;
    const group = project ? groups.get(project.id) : undefined;
    (group ?? ungrouped).profiles.push(profile);
  }

  const result = [...groups.values()].filter((g) => g.profiles.length > 0);
  if (ungrouped.profiles.length > 0) result.push(ungrouped);
  return result;
}
