import { z } from "zod";

export const SshHostSchema = z.object({
  alias: z.string(),
  user: z.string().nullable(),
  hostname: z.string().nullable(),
  port: z.number().int().nullable(),
  identity_files: z.array(z.string()),
  proxy_jump: z.string().nullable(),
  forward_agent: z.boolean().nullable(),
  server_alive_interval: z.number().int().nullable(),
});
export type SshHost = z.infer<typeof SshHostSchema>;

export const ResolvedHostConfigSchema = z.object({
  alias: z.string(),
  user: z.string().nullable(),
  hostname: z.string().nullable(),
  port: z.number().int().nullable(),
  identity_files: z.array(z.string()),
  proxy_jump: z.string().nullable(),
  proxy_command: z.string().nullable(),
});
export type ResolvedHostConfig = z.infer<typeof ResolvedHostConfigSchema>;

export const ConnectionTestResultSchema = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("Reachable"), latency_ms: z.number().int().nonnegative() }),
  z.object({ kind: z.literal("Unreachable"), reason: z.string() }),
]);
export type ConnectionTestResult = z.infer<typeof ConnectionTestResultSchema>;
