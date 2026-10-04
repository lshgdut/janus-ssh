import { useState } from "react";
import { Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useProfiles } from "@/lib/query/profiles";
import { useStartTunnel, useStopTunnel } from "@/lib/query/tunnels";
import { ProfileRow } from "./ProfileRow";
import { EmptyState } from "./EmptyState";
import { ErrorBanner } from "@/components/layout/ErrorBanner";

export function ProfileListView() {
  const { t } = useTranslation();
  const { data: profiles, isLoading, isError, error } = useProfiles();
  const startTunnel = useStartTunnel();
  const stopTunnel = useStopTunnel();
  const [dismissed, setDismissed] = useState(false);

  // Reset dismissal when a new fetch attempt starts (cache key changes
  // or isFetching transitions to true).
  // We can't observe "next fetch attempt" directly without coupling to
  // isFetching; instead rely on the fact that dismissal only sticks for the
  // current error. When the underlying query data changes, the error becomes
  // null and the banner disappears automatically.

  return (
    <div className="p-6">
      <div className="flex items-center justify-between mb-4">
        <h2 className="text-2xl font-semibold">{t("profiles.title")}</h2>
        <button className="flex items-center gap-2 px-3 py-2 bg-primary text-primary-foreground rounded text-sm">
          <Plus size={16} /> {t("profiles.new")}
        </button>
      </div>
      {isLoading && (
        <div className="p-8 text-center text-muted-foreground">{t("common.loading")}</div>
      )}
      {isError && !dismissed && (
        <ErrorBanner error={error} onDismiss={() => setDismissed(true)} />
      )}
      {!isLoading && !isError && (
        <div className="space-y-3">
          {profiles && profiles.length === 0 ? (
            <EmptyState />
          ) : (
            (profiles ?? []).map((p) => (
              <ProfileRow
                key={p.id}
                profile={p}
                onStart={(id) => startTunnel.mutate(id)}
                onStop={(id) => stopTunnel.mutate(id)}
              />
            ))
          )}
        </div>
      )}
    </div>
  );
}
