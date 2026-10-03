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

export async function createProfile(input: {
  name: string;
  ssh_host_alias: string;
  forwards: PortForward[];
  behavior: Behavior;
}): Promise<Profile> {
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
