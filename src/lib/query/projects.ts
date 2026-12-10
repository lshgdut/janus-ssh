import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";
import {
  listProjects,
  createProject,
  updateProject,
  deleteProject,
  reorderProjects,
  assignProfiles,
  startProject,
  stopProject,
} from "@/lib/api/projects";
import { qk } from "./keys";
import type { Project, RunReport } from "@/lib/schemas";

export function useProjects() {
  return useQuery({ queryKey: qk.projects.all, queryFn: listProjects });
}

/** The project a report is about — for the toast wording. */
function projectName(
  qc: ReturnType<typeof useQueryClient>,
  projectId: string,
): string {
  const cached = qc.getQueryData<Project[]>(qk.projects.all);
  return cached?.find((p) => p.id === projectId)?.name ?? projectId;
}

/** The translator `useTranslation` hands back — typed off the hook so the
 *  mocks in the tests satisfy it too. */
type T = ReturnType<typeof useTranslation>["t"];

/** One toast for a batch: what happened, and which profiles refused. */
function reportToast(t: T, report: RunReport, doneKey: string, name: string) {
  if (report.failed.length > 0) {
    toast.error(
      t("projects.runFailed", {
        count: report.failed.length,
        names: report.failed
          .map((f) => t("projects.failureItem", { name: f.name, error: f.error }))
          .join(t("projects.listSeparator")),
      }),
    );
  }
  if (report.changed.length > 0) {
    toast.success(t(doneKey, { count: report.changed.length, name }));
  }
}

export function useCreateProject() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: createProject,
    onSuccess: (p) => {
      qc.invalidateQueries({ queryKey: qk.projects.all });
      toast.success(t("projects.created", { name: p.name }));
    },
    onError: (e, vars) =>
      toast.error(t("projects.createFailed", { name: vars.name, error: String(e) })),
  });
}

export function useUpdateProject() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (p: Project) => updateProject(p),
    onSuccess: (_void, p) => {
      qc.invalidateQueries({ queryKey: qk.projects.all });
      toast.success(t("projects.updated", { name: p.name }));
    },
    onError: (e, p) =>
      toast.error(t("projects.updateFailed", { name: p.name, error: String(e) })),
  });
}

export function useDeleteProject() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (id: string) => deleteProject(id),
    onSuccess: () => {
      // Deleting a project rewrites the `project_id` of its profiles.
      qc.invalidateQueries({ queryKey: qk.projects.all });
      qc.invalidateQueries({ queryKey: qk.profiles.all });
      toast.success(t("projects.deleted"));
    },
    onError: (e) => toast.error(t("projects.deleteFailed", { error: String(e) })),
  });
}

export function useReorderProjects() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (orderedIds: string[]) => reorderProjects(orderedIds),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: qk.projects.all });
    },
    onError: (e) => toast.error(t("projects.reorderFailed", { error: String(e) })),
  });
}

export function useAssignProfiles() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: assignProfiles,
    onSuccess: (_void, vars) => {
      qc.invalidateQueries({ queryKey: qk.profiles.all });
      qc.invalidateQueries({ queryKey: qk.projects.all });
      if (vars.projectId === null) {
        toast.success(t("projects.unassigned", { count: vars.profileIds.length }));
      } else {
        toast.success(
          t("projects.moved", {
            count: vars.profileIds.length,
            name: projectName(qc, vars.projectId),
          }),
        );
      }
    },
    onError: (e) => toast.error(t("projects.assignFailed", { error: String(e) })),
  });
}

export function useStartProject() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (projectId: string) => startProject(projectId),
    onSuccess: (report, projectId) => {
      qc.invalidateQueries({ queryKey: qk.tunnels.all });
      reportToast(t, report, "projects.startedAll", projectName(qc, projectId));
    },
    onError: (e, projectId) =>
      toast.error(
        t("projects.startAllFailed", {
          name: projectName(qc, projectId),
          error: String(e),
        }),
      ),
  });
}

export function useStopProject() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation({
    mutationFn: (projectId: string) => stopProject(projectId),
    onSuccess: (report, projectId) => {
      qc.invalidateQueries({ queryKey: qk.tunnels.all });
      reportToast(t, report, "projects.stoppedAll", projectName(qc, projectId));
    },
    onError: (e, projectId) =>
      toast.error(
        t("projects.stopAllFailed", {
          name: projectName(qc, projectId),
          error: String(e),
        }),
      ),
  });
}
