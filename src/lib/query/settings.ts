import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import { getSettings, updateSettings } from "@/lib/api/settings";
import { qk } from "./keys";
import type { AppSettings } from "@/lib/schemas";

export function useSettings() {
  return useQuery({ queryKey: qk.settings, queryFn: getSettings });
}

type SettingsPatch = Partial<Pick<AppSettings, "general" | "ssh" | "tunnel">>;

/**
 * PATCH-shape update — reads current settings, deep-merges with the patch,
 * sends the full object.
 */
export function useUpdateSettings() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: async (patch: SettingsPatch) => {
      const current = qc.getQueryData<AppSettings>(qk.settings);
      if (!current) {
        throw new Error("useUpdateSettings: settings not in cache yet");
      }
      const merged: AppSettings = {
        ...current,
        ...patch,
        general: patch.general ? { ...current.general, ...patch.general } : current.general,
        ssh: patch.ssh ? { ...current.ssh, ...patch.ssh } : current.ssh,
        tunnel: patch.tunnel ? { ...current.tunnel, ...patch.tunnel } : current.tunnel,
      };
      await updateSettings(merged);
      return merged;
    },
    onSuccess: (next) => {
      qc.setQueryData(qk.settings, next);
      toast.success(t("settings.saved"));
    },
    onError: (e) => toast.error(t("settings.saveFailed", { error: String(e) })),
  });
}
