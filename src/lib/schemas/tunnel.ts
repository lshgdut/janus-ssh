import { z } from "zod";

export const TunnelStateSchema = z.enum([
  "Stopped",
  "Starting",
  "Running",
  "Reconnecting",
  "Stopping",
  "Error",
]);
export type TunnelState = z.infer<typeof TunnelStateSchema>;

export const TunnelSchema = z.object({
  profile_id: z.string().uuid(),
  state: TunnelStateSchema,
  pid: z.number().int().nullable(),
  started_at: z.string().datetime().nullable(),
  stopped_at: z.string().datetime().nullable(),
  last_error: z.string().nullable(),
});
export type Tunnel = z.infer<typeof TunnelSchema>;
