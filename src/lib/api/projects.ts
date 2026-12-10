import { invoke } from "@tauri-apps/api/core";
import {
  ProjectSchema,
  RunReportSchema,
  type Project,
  type RunReport,
} from "@/lib/schemas";

/**
 * The **command argument** names are camelCase (`projectId`, `profileIds`,
 * `orderedIds`) — Tauri renames the Rust parameters. The **payload fields**
 * (a `Project`) stay snake_case: those are serde's business.
 */
export async function listProjects(): Promise<Project[]> {
  const raw = await invoke<unknown>("list_projects");
  return ProjectSchema.array().parse(raw);
}

export type CreateProjectInput = {
  name: string;
  color: string;
  description: string | null;
};

export async function createProject(input: CreateProjectInput): Promise<Project> {
  const raw = await invoke<unknown>("create_project", input);
  return ProjectSchema.parse(raw);
}

export async function updateProject(project: Project): Promise<void> {
  await invoke<unknown>("update_project", { project });
}

export async function deleteProject(id: string): Promise<void> {
  await invoke<unknown>("delete_project", { id });
}

export async function reorderProjects(orderedIds: string[]): Promise<void> {
  await invoke<unknown>("reorder_projects", { orderedIds });
}

export type AssignProfilesInput = {
  /** `null` takes the profiles out of their project. */
  projectId: string | null;
  profileIds: string[];
};

export async function assignProfiles(input: AssignProfilesInput): Promise<void> {
  await invoke<unknown>("assign_profiles", input);
}

export async function startProject(projectId: string): Promise<RunReport> {
  const raw = await invoke<unknown>("start_project", { projectId });
  return RunReportSchema.parse(raw);
}

export async function stopProject(projectId: string): Promise<RunReport> {
  const raw = await invoke<unknown>("stop_project", { projectId });
  return RunReportSchema.parse(raw);
}
