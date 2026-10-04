import { useTranslation } from "react-i18next";

export function HostsView() {
  const { t } = useTranslation();
  return (
    <div className="p-6">
      <h2 className="text-2xl font-semibold">{t("hosts.title")}</h2>
      <p className="text-muted-foreground mt-2">{t("hosts.placeholder")}</p>
    </div>
  );
}
