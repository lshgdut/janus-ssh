import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useSshHosts } from "@/lib/query/ssh-config";
import { ErrorBanner } from "@/components/layout/ErrorBanner";
import { HostRow } from "./HostRow";

/**
 * The hosts `~/.ssh/config` defines — a read-only list.
 *
 * The engine resolves the config, following its `Include` directives; the
 * view only renders what it says. There is no editing here on purpose:
 * the config is the user's file, and Janus does not write to it.
 */
export function HostsView() {
  const { t } = useTranslation();
  const { data: hosts, isLoading, isError, error } = useSshHosts();
  const [dismissed, setDismissed] = useState(false);

  return (
    <div className="p-6">
      <div className="mb-4 flex items-center justify-between gap-4">
        <div>
          <h2 className="text-page text-fg-1">{t("hosts.title")}</h2>
          {hosts && hosts.length > 0 && (
            <p className="mt-0.5 text-caption text-fg-3">
              {t("hosts.count", { count: hosts.length })}
            </p>
          )}
        </div>
      </div>

      {isLoading && (
        <div className="p-8 text-center text-body text-fg-3">
          {t("common.loading")}
        </div>
      )}

      {isError && !dismissed && (
        <ErrorBanner error={error} onDismiss={() => setDismissed(true)} />
      )}

      {!isLoading && !isError && (
        <div className="space-y-2">
          {hosts && hosts.length === 0 ? (
            <div className="rounded-panel border border-dashed border-border px-4 py-8 text-center text-body text-fg-3">
              {t("hosts.empty")}
            </div>
          ) : (
            (hosts ?? []).map((host) => <HostRow key={host.alias} host={host} />)
          )}
        </div>
      )}
    </div>
  );
}
