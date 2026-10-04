import { invoke } from "@tauri-apps/api/core";
import {
  SshHostSchema,
  ResolvedHostConfigSchema,
  ConnectionTestResultSchema,
  type SshHost,
  type ResolvedHostConfig,
  type ConnectionTestResult,
} from "@/lib/schemas";

export async function listSshHosts(): Promise<SshHost[]> {
  const raw = await invoke<unknown>("list_ssh_hosts");
  return SshHostSchema.array().parse(raw);
}

export async function resolveSshHost(alias: string): Promise<ResolvedHostConfig> {
  const raw = await invoke<unknown>("resolve_ssh_host", { alias });
  return ResolvedHostConfigSchema.parse(raw);
}

export async function testSshConnection(alias: string): Promise<ConnectionTestResult> {
  const raw = await invoke<unknown>("test_ssh_connection", { alias });
  return ConnectionTestResultSchema.parse(raw);
}
