import { useTranslation } from "react-i18next";

export function EmptyState() {
  const { t } = useTranslation();
  return (
    <div className="p-8 text-center text-muted-foreground border border-dashed border-border rounded">
      {t("profiles.empty")}
    </div>
  );
}
