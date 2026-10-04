import { useTranslation } from "react-i18next";
import { useSettings, useUpdateSettings } from "@/lib/query/settings";
import type { Theme } from "@/lib/schemas";

export function SettingsView() {
  const { t, i18n } = useTranslation();
  const { data, isLoading, error } = useSettings();
  const updateSettings = useUpdateSettings();

  if (isLoading) {
    return <p className="p-6 text-muted-foreground">{t("common.loading")}</p>;
  }
  if (error || !data) {
    return (
      <p className="p-6 text-destructive">
        {String((error as Error)?.message ?? error ?? "Failed to load settings")}
      </p>
    );
  }

  return (
    <div className="p-6 space-y-6">
      <h2 className="text-2xl font-semibold">{t("settings.title")}</h2>

      <div>
        <label htmlFor="theme" className="block text-sm font-medium mb-1">
          {t("settings.theme")}
        </label>
        <select
          id="theme"
          value={data.general.theme}
          onChange={(e) =>
            updateSettings.mutate({
              general: { ...data.general, theme: e.target.value as Theme },
            })
          }
          className="border border-border rounded px-3 py-2 bg-background"
        >
          <option value="System">{t("settings.systemTheme")}</option>
          <option value="Light">{t("settings.light")}</option>
          <option value="Dark">{t("settings.dark")}</option>
        </select>
      </div>

      <div>
        <label htmlFor="lang" className="block text-sm font-medium mb-1">
          {t("settings.language")}
        </label>
        <select
          id="lang"
          value={i18n.language}
          onChange={(e) => i18n.changeLanguage(e.target.value)}
          defaultValue="en"
          className="border border-border rounded px-3 py-2 bg-background"
        >
          <option value="en">{t("settings.english")}</option>
          <option value="zh">{t("settings.chinese")}</option>
        </select>
      </div>
    </div>
  );
}
