import { z } from "zod";

// IMPORTANT: these literals must match Rust serde's default serialization of
// `pub enum Theme { System, Light, Dark }` — PascalCase.
export const ThemeSchema = z.enum(["System", "Light", "Dark"]);
export type Theme = z.infer<typeof ThemeSchema>;

export const BackoffPolicySchema = z.object({
  initial_delay_ms: z.number().int().nonnegative(),
  multiplier: z.number().positive(),
  max_delay_ms: z.number().int().nonnegative(),
  max_attempts: z.number().int().nonnegative().nullable(),
});
export type BackoffPolicy = z.infer<typeof BackoffPolicySchema>;

export const TunnelDefaultsSchema = z.object({
  default_auto_reconnect: z.boolean(),
  default_port_conflict_check: z.boolean(),
  exit_on_forward_failure: z.boolean(),
  backoff_policy: BackoffPolicySchema,
});
export type TunnelDefaults = z.infer<typeof TunnelDefaultsSchema>;

export const SshConfigSchema = z.object({
  config_path: z.string(),
  resolve_includes: z.boolean(),
});
export type SshConfig = z.infer<typeof SshConfigSchema>;

export const GeneralSchema = z.object({
  launch_at_login: z.boolean(),
  show_menu_bar_icon: z.boolean(),
  quit_on_window_close: z.boolean(),
  theme: ThemeSchema,
});
export type General = z.infer<typeof GeneralSchema>;

export const AppSettingsSchema = z.object({
  version: z.number().int(),
  general: GeneralSchema,
  ssh: SshConfigSchema,
  tunnel: TunnelDefaultsSchema,
});
export type AppSettings = z.infer<typeof AppSettingsSchema>;
