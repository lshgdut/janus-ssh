import { invoke } from "@tauri-apps/api/core";
import { TunnelSchema, type Tunnel } from "@/lib/schemas";

/**
 * The **command argument** names are camelCase — Tauri v2 renames a Rust
 * parameter `profile_id` to `profileId` on this side of the boundary. The
 * **payload fields** (a `Profile`, an `AppSettings`) stay snake_case: those
 * are serde's business, not Tauri's.
 *
 * Getting this wrong fails at the boundary with
 * `invalid args \`profileId\` for command \`start_tunnel\`` — and nothing in
 * the frontend test suite notices, because the tests mock `invoke`.
 */
export async function listTunnels(): Promise<Tunnel[]> {
  const raw = await invoke<unknown>("list_tunnels");
  return TunnelSchema.array().parse(raw);
}

export async function startTunnel(profileId: string): Promise<void> {
  await invoke<unknown>("start_tunnel", { profileId });
}

export async function stopTunnel(profileId: string): Promise<void> {
  await invoke<unknown>("stop_tunnel", { profileId });
}

export async function stopAllTunnels(): Promise<void> {
  await invoke<unknown>("stop_all_tunnels");
}
