import { invoke } from "@tauri-apps/api/core";
import { AppSettingsSchema, type AppSettings } from "@/lib/schemas";

export async function getSettings(): Promise<AppSettings> {
  const raw = await invoke<unknown>("get_settings");
  return AppSettingsSchema.parse(raw);
}

export async function updateSettings(settings: AppSettings): Promise<void> {
  await invoke<unknown>("update_settings", { settings });
}
