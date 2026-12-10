import { invoke } from "@tauri-apps/api/core";
import {
  ProfileSchema,
  type Behavior,
  type PortForward,
  type Profile,
} from "@/lib/schemas";

export async function listProfiles(): Promise<Profile[]> {
  const raw = await invoke<unknown>("list_profiles");
  return ProfileSchema.array().parse(raw);
}

/**
 * The arguments of `create_profile`.
 *
 * The **command argument** names are camelCase — Tauri v2 renames a Rust
 * parameter `ssh_host_alias` to `sshHostAlias` on this side of the
 * boundary. The **payload fields** (`forwards`, `behavior`) stay
 * snake_case: those are serde's business, not Tauri's.
 */
// A `type`, not an `interface`: an interface has no implicit index
// signature, so it is not assignable to Tauri's `InvokeArgs`
// (`Record<string, unknown>`) — and `invoke` takes the payload as-is.
export type CreateProfileInput = {
  name: string;
  sshHostAlias: string;
  forwards: PortForward[];
  behavior: Behavior;
  /** The project the new profile goes into — omitted or null means "ungrouped". */
  projectId?: string | null;
};

export async function createProfile(input: CreateProfileInput): Promise<Profile> {
  const raw = await invoke<unknown>("create_profile", input);
  return ProfileSchema.parse(raw);
}

export async function updateProfile(profile: Profile): Promise<void> {
  await invoke<unknown>("update_profile", { profile });
}

export async function deleteProfile(id: string): Promise<void> {
  await invoke<unknown>("delete_profile", { id });
}

export async function duplicateProfile(id: string): Promise<Profile> {
  const raw = await invoke<unknown>("duplicate_profile", { id });
  return ProfileSchema.parse(raw);
}
