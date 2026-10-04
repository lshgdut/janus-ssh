import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import { listTunnels, startTunnel, stopTunnel, stopAllTunnels } from "@/lib/api/tunnels";
import { qk } from "./keys";

export function useTunnels() {
  return useQuery({ queryKey: qk.tunnels.all, queryFn: listTunnels });
}

export function useStartTunnel() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (profileId: string) => startTunnel(profileId),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: qk.tunnels.all });
      toast.success(t("profiles.started"));
    },
    onError: (e, profileId) =>
      toast.error(t("profiles.startFailed",
        { id: profileId, error: String(e) })),
  });
}

export function useStopTunnel() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (profileId: string) => stopTunnel(profileId),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: qk.tunnels.all });
      toast.success(t("profiles.stopped"));
    },
    onError: (e, profileId) =>
      toast.error(t("profiles.stopFailed",
        { id: profileId, error: String(e) })),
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
