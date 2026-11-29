import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import { listTunnels, startTunnel, stopTunnel, stopAllTunnels } from "@/lib/api/tunnels";
import type { Profile } from "@/lib/schemas";
import { qk } from "./keys";

export function useTunnels() {
  return useQuery({
    queryKey: qk.tunnels.all,
    queryFn: listTunnels,
    // Tunnel state changes asynchronously (ssh exits on its own, the
    // engine reconnects) — the `janus:state-changed` event only covers
    // the one moment a mutating IPC call comes in, so poll as well.
    refetchInterval: 2000,
  });
}

function findProfileName(qc: ReturnType<typeof useQueryClient>, profileId: string): string {
  const cached = qc.getQueryData<Profile[]>(qk.profiles.all);
  return cached?.find((p) => p.id === profileId)?.name ?? profileId;
}

export function useStartTunnel() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (profileId: string) => startTunnel(profileId),
    onSuccess: (_void, profileId) => {
      qc.invalidateQueries({ queryKey: qk.tunnels.all });
      const name = findProfileName(qc, profileId);
      toast.success(t("profiles.started", { name }));
    },
    onError: (e, profileId) => {
      const name = findProfileName(qc, profileId);
      toast.error(t("profiles.startFailed", { name, error: String(e) }));
    },
  });
}

export function useStopTunnel() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (profileId: string) => stopTunnel(profileId),
    onSuccess: (_void, profileId) => {
      qc.invalidateQueries({ queryKey: qk.tunnels.all });
      const name = findProfileName(qc, profileId);
      toast.success(t("profiles.stopped", { name }));
    },
    onError: (e, profileId) => {
      const name = findProfileName(qc, profileId);
      toast.error(t("profiles.stopFailed", { name, error: String(e) }));
    },
  });
}

export function useStopAllTunnels() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: () => stopAllTunnels(),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: qk.tunnels.all });
      toast.success(t("profiles.stoppedAll"));
    },
    onError: (e) =>
      toast.error(t("profiles.stopAllFailed", { error: String(e) })),
  });
}
