import { z } from "zod";

export const PortForwardSchema = z.object({
  id: z.string().uuid(),
  local_host: z.string(),
  local_port: z.number().int().min(1).max(65535),
  remote_host: z.string(),
  remote_port: z.number().int().min(1).max(65535),
  label: z.string().nullable().optional(),
});
export type PortForward = z.infer<typeof PortForwardSchema>;

export const BehaviorSchema = z.object({
  enabled: z.boolean(),
  auto_reconnect: z.boolean(),
  auto_start: z.boolean(),
});
export type Behavior = z.infer<typeof BehaviorSchema>;

export const ProfileSchema = z.object({
  id: z.string().uuid(),
  name: z.string(),
  ssh_host_alias: z.string(),
  forwards: z.array(PortForwardSchema),
  behavior: BehaviorSchema,
  // `default(null)` so a profile from an engine that predates projects
  // (no such key) still parses.
  project_id: z.string().uuid().nullable().default(null),
  created_at: z.string().datetime(),
  updated_at: z.string().datetime(),
});
export type Profile = z.infer<typeof ProfileSchema>;
