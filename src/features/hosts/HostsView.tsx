import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useSshHosts } from "@/lib/query/ssh-config";
import { ErrorBanner } from "@/components/layout/ErrorBanner";

export function HostsView() {
  const { t } = useTranslation();
  const { data, isLoading, error } = useSshHosts();
  const [dismissed, setDismissed] = useState(false);
  return (
    <div className="p-6">
      <h2 className="text-2xl font-semibold">{t("hosts.title")}</h2>
      <p className="text-muted-foreground mt-2">{t("hosts.placeholder")}</p>
      <div className="mt-4 text-sm text-muted-foreground">
        {isLoading && t("common.loading")}
      </div>
      {error && !dismissed && (
        <ErrorBanner error={error} onDismiss={() => setDismissed(true)} />
      )}
      {data && (
        <ul className="mt-2 list-disc list-inside">
          {data.map((h) => (
            <li key={h.alias}>
              <code>{h.alias}</code>
              {h.hostname ? ` — ${h.hostname}` : ""}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
