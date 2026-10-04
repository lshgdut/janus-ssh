import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import {
  listProfiles,
  createProfile,
  updateProfile,
  deleteProfile,
  duplicateProfile,
} from "@/lib/api/profiles";
import { qk } from "./keys";
import type { Profile } from "@/lib/schemas";

export function useProfiles() {
  return useQuery({ queryKey: qk.profiles.all, queryFn: listProfiles });
}

export function useCreateProfile() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: createProfile,
    onSuccess: (p) => {
      qc.invalidateQueries({ queryKey: qk.profiles.all });
      toast.success(t("profiles.created", { name: p.name }));
    },
    onError: (e, vars) =>
      toast.error(t("profiles.createFailed", { name: vars.name, error: String(e) })),
  });
}

export function useUpdateProfile() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (p: Profile) => updateProfile(p),
    onSuccess: (_void, p) => {
      qc.invalidateQueries({ queryKey: qk.profiles.all });
      toast.success(t("profiles.updated", { name: p.name }));
    },
    onError: (e, p) =>
      toast.error(t("profiles.updateFailed", { name: p.name, error: String(e) })),
  });
}

export function useDeleteProfile() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (id: string) => deleteProfile(id),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: qk.profiles.all });
      toast.success(t("profiles.deleted"));
    },
    onError: (e) =>
      toast.error(t("profiles.deleteFailed", { error: String(e) })),
  });
}

export function useDuplicateProfile() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (id: string) => duplicateProfile(id),
    onSuccess: (p) => {
      qc.invalidateQueries({ queryKey: qk.profiles.all });
      toast.success(t("profiles.duplicated", { name: p.name }));
    },
    onError: (e) =>
      toast.error(t("profiles.duplicateFailed", { error: String(e) })),
  });
}
