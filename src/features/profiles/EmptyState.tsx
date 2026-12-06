import { useTranslation } from "react-i18next";

export function EmptyState() {
  const { t } = useTranslation();
  return (
    <div className="rounded-panel border border-dashed border-border px-4 py-8 text-center text-body text-fg-3">
      {t("profiles.empty")}
    </div>
  );
}
