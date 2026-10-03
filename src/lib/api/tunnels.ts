import { invoke } from "@tauri-apps/api/core";
import { TunnelSchema, type Tunnel } from "@/lib/schemas";

export async function listTunnels(): Promise<Tunnel[]> {
  const raw = await invoke<unknown>("list_tunnels");
  return TunnelSchema.array().parse(raw);
}

export async function startTunnel(profile_id: string): Promise<void> {
  await invoke<unknown>("start_tunnel", { profile_id });
}

export async function stopTunnel(profile_id: string): Promise<void> {
  await invoke<unknown>("stop_tunnel", { profile_id });
}

export async function stopAllTunnels(): Promise<void> {
  await invoke<unknown>("stop_all_tunnels");
}
