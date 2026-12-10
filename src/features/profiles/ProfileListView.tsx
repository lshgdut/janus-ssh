import { useEffect, useMemo, useState } from "react";
import { Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useProfiles } from "@/lib/query/profiles";
import {
  useCreateProfile,
  useDeleteProfile,
  useDuplicateProfile,
  useUpdateProfile,
} from "@/lib/query/profiles";
import {
  useAssignProfiles,
  useCreateProject,
  useDeleteProject,
  useProjects,
  useReorderProjects,
  useStartProject,
  useStopProject,
  useUpdateProject,
} from "@/lib/query/projects";
import { useStartTunnel, useStopTunnel, useTunnels } from "@/lib/query/tunnels";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { ProfileRow } from "./ProfileRow";
import { ProfileEditor, type ProfileFormValues } from "./ProfileEditor";
import { ProjectEditor, type ProjectFormValues } from "./ProjectEditor";
import { ProjectGroup } from "./ProjectGroup";
import { groupProfilesByProject } from "./grouping";
import { EmptyState } from "./EmptyState";
import { ErrorBanner } from "@/components/layout/ErrorBanner";
import type { Profile, Project } from "@/lib/schemas";

/** How the list is laid out: grouped by project, or one flat list. */
type GroupMode = "project" | "all";

const GROUP_MODE_KEY = "janus.profiles.groupMode";
const COLLAPSED_KEY = "janus.profiles.collapsedProjects";

/** The mode the user last chose — "project" until they say otherwise. */
function readGroupMode(): GroupMode {
  try {
    return window.localStorage.getItem(GROUP_MODE_KEY) === "all" ? "all" : "project";
  } catch {
    return "project";
  }
}

/** The project ids the user folded away. */
function readCollapsed(): Set<string> {
  try {
    const parsed = JSON.parse(window.localStorage.getItem(COLLAPSED_KEY) ?? "[]");
    return new Set(
      Array.isArray(parsed) ? parsed.filter((v): v is string => typeof v === "string") : [],
    );
  } catch {
    return new Set();
  }
}

export function ProfileListView() {
  const { t } = useTranslation();
  const { data: profiles, isLoading, isError, error } = useProfiles();
  const { data: projects } = useProjects();
  // The engine owns the tunnel states; the profile list is where they are
  // shown. Without this the rows cannot say whether a tunnel is up — and
  // the Start button stays clickable on a tunnel that is already running.
  const { data: tunnels } = useTunnels();
  const startTunnel = useStartTunnel();
  const stopTunnel = useStopTunnel();
  const createProfile = useCreateProfile();
  const updateProfile = useUpdateProfile();
  const deleteProfile = useDeleteProfile();
  const duplicateProfile = useDuplicateProfile();
  const createProject = useCreateProject();
  const updateProject = useUpdateProject();
  const deleteProject = useDeleteProject();
  const reorderProjects = useReorderProjects();
  const assignProfiles = useAssignProfiles();
  const startProject = useStartProject();
  const stopProject = useStopProject();
  const [dismissed, setDismissed] = useState(false);

  // The editor is either closed, open for a new profile, or open for an
  // existing one.
  const [editorOpen, setEditorOpen] = useState(false);
  const [editing, setEditing] = useState<Profile | undefined>(undefined);
  const [projectEditorOpen, setProjectEditorOpen] = useState(false);
  const [editingProject, setEditingProject] = useState<Project | undefined>(undefined);

  // The layout the user chose, and the groups they folded away. Both live
  // in localStorage — they are a view preference, not engine state.
  const [groupMode, setGroupMode] = useState<GroupMode>(readGroupMode);
  const [collapsed, setCollapsed] = useState<Set<string>>(readCollapsed);
  // The profiles the selection bar moves at once.
  const [selected, setSelected] = useState<Set<string>>(new Set());

  useEffect(() => {
    try {
      window.localStorage.setItem(GROUP_MODE_KEY, groupMode);
    } catch {
      /* private mode — the mode just does not persist */
    }
  }, [groupMode]);

  useEffect(() => {
    try {
      window.localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...collapsed]));
    } catch {
      /* private mode — the collapsed set just does not persist */
    }
  }, [collapsed]);

  const stateOf = (profileId: string) =>
    tunnels?.find((tunnel) => tunnel.profile_id === profileId)?.state;

  const groups = useMemo(
    () => groupProfilesByProject(profiles ?? [], projects ?? []),
    [profiles, projects],
  );

  // The engine's order — every project, including the ones without
  // profiles. This is the list `reorder` rewrites.
  const ordered = useMemo(
    () => [...(projects ?? [])].sort((a, b) => a.order - b.order),
    [projects],
  );

  // The projects the user can see, in the engine's order — the order the
  // groups are drawn in.
  //
  // A project without profiles has no group: it is not on screen, so it
  // is not a neighbour of anything the user sees, and swapping with it
  // would change nothing they can see. The ungrouped group is not a
  // project at all and never takes part.
  const visibleProjects = useMemo(() => {
    const populated = new Set(
      (profiles ?? [])
        .map((p) => p.project_id)
        .filter((id): id is string => id !== null),
    );
    return ordered.filter((p) => populated.has(p.id));
  }, [ordered, profiles]);

  const openEditor = (profile?: Profile) => {
    setEditing(profile);
    setEditorOpen(true);
  };

  const closeEditor = () => {
    setEditorOpen(false);
    setEditing(undefined);
  };

  const openProjectEditor = (project?: Project) => {
    setEditingProject(project);
    setProjectEditorOpen(true);
  };

  const closeProjectEditor = () => {
    setProjectEditorOpen(false);
    setEditingProject(undefined);
  };

  const toggleCollapsed = (key: string) =>
    setCollapsed((current) => {
      const next = new Set(current);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  const toggleSelected = (id: string, on: boolean) =>
    setSelected((current) => {
      const next = new Set(current);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });

  const submit = (values: ProfileFormValues) => {
    // The drawer closes only once the engine has taken the profile: a failed
    // save keeps the form open with everything the user typed still in it.
    if (editing) {
      // The whole profile goes back — the command takes a `Profile`, and
      // the engine does not fill in `updated_at` for us.
      updateProfile.mutate(
        {
          ...editing,
          name: values.name,
          ssh_host_alias: values.sshHostAlias,
          forwards: values.forwards,
          behavior: values.behavior,
          project_id: values.projectId,
          updated_at: new Date().toISOString(),
        },
        { onSuccess: closeEditor }
      );
    } else {
      createProfile.mutate(
        {
          name: values.name,
          sshHostAlias: values.sshHostAlias,
          forwards: values.forwards,
          behavior: values.behavior,
          projectId: values.projectId,
        },
        { onSuccess: closeEditor }
      );
    }
  };

  const submitProject = (values: ProjectFormValues) => {
    if (editingProject) {
      updateProject.mutate(
        { ...editingProject, ...values, updated_at: new Date().toISOString() },
        { onSuccess: closeProjectEditor },
      );
    } else {
      createProject.mutate(values, { onSuccess: closeProjectEditor });
    }
  };

  /**
   * Swap a project with another one — the whole ordered id list goes back.
   *
   * The engine's `reorder` rewrites the order of **every** project, so the
   * payload names each of them exactly once: the two that swap change
   * places, the rest keep theirs.
   */
  const moveProject = (id: string, otherId: string) => {
    const next = [...ordered];
    const from = next.findIndex((p) => p.id === id);
    const to = next.findIndex((p) => p.id === otherId);
    if (from < 0 || to < 0 || from === to) return;
    [next[from], next[to]] = [next[to], next[from]];
    reorderProjects.mutate(next.map((p) => p.id));
  };

  const rowProps = (profile: Profile) => ({
    profile,
    state: stateOf(profile.id),
    selected: selected.has(profile.id),
    onSelect: toggleSelected,
    onStart: (id: string) => startTunnel.mutate(id),
    onStop: (id: string) => stopTunnel.mutate(id),
    onEdit: (p: Profile) => openEditor(p),
    onDuplicate: (id: string) => duplicateProfile.mutate(id),
    onDelete: (id: string) => deleteProfile.mutate(id),
  });

  // The selected profiles that still exist. A profile can be deleted
  // while it is selected — the engine would answer `ProfileNotFound`.
  const selectedIds = [...selected].filter((id) =>
    (profiles ?? []).some((p) => p.id === id),
  );

  return (
    <div className="p-6">
      <div className="mb-4 flex items-center justify-between gap-4">
        <div>
          <h2 className="text-page text-fg-1">{t("profiles.title")}</h2>
          {profiles && profiles.length > 0 && (
            <p className="mt-0.5 text-caption text-fg-3">
              {t("profiles.count", { count: profiles.length })}
            </p>
          )}
        </div>
        <div className="flex items-center gap-2">
          <SegmentedControl<GroupMode>
            ariaLabel={t("profiles.title")}
            value={groupMode}
            onChange={setGroupMode}
            options={[
              { value: "project", label: t("projects.groupByProject") },
              { value: "all", label: t("projects.groupByNone") },
            ]}
          />
          <Button variant="neutral" onClick={() => openProjectEditor()}>
            <Plus size={16} strokeWidth={1.75} />
            {t("projects.new")}
          </Button>
          {/* The one solid button of this view. */}
          <Button onClick={() => openEditor()}>
            <Plus size={16} strokeWidth={1.75} />
            {t("profiles.new")}
          </Button>
        </div>
      </div>

      {selectedIds.length > 0 && (
        <div className="mb-3 flex items-center gap-2 rounded-panel border border-border-strong bg-surface px-3 py-2">
          <span className="text-body text-fg-1">
            {t("projects.selected", { count: selectedIds.length })}
          </span>
          <span className="flex-1" />
          <Select
            onValueChange={(projectId) => {
              assignProfiles.mutate({ projectId, profileIds: selectedIds });
              setSelected(new Set());
            }}
          >
            <SelectTrigger className="w-48" aria-label={t("projects.moveTo")}>
              <SelectValue placeholder={t("projects.moveTo")} />
            </SelectTrigger>
            <SelectContent>
              {(projects ?? []).map((p) => (
                <SelectItem key={p.id} value={p.id}>
                  {p.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button
            variant="neutral"
            size="compact"
            onClick={() => {
              assignProfiles.mutate({ projectId: null, profileIds: selectedIds });
              setSelected(new Set());
            }}
          >
            {t("projects.removeFromProject")}
          </Button>
          <Button variant="quiet" size="compact" onClick={() => setSelected(new Set())}>
            {t("projects.clearSelection")}
          </Button>
        </div>
      )}

      {isLoading && (
        <div className="p-8 text-center text-body text-fg-3">
          {t("common.loading")}
        </div>
      )}
      {isError && !dismissed && (
        <ErrorBanner error={error} onDismiss={() => setDismissed(true)} />
      )}
      {!isLoading && !isError && (
        <div className="space-y-4">
          {profiles && profiles.length === 0 ? (
            <EmptyState />
          ) : groupMode === "all" ? (
            <div className="space-y-2">
              {(profiles ?? []).map((p) => (
                <ProfileRow key={p.id} {...rowProps(p)} />
              ))}
            </div>
          ) : (
            groups.map((group) => {
              // The position of this group in the list the user sees.
              // The ungrouped group is last and is not a project, so it
              // never takes part in a move.
              const index = group.project
                ? visibleProjects.findIndex((p) => p.id === group.project!.id)
                : -1;
              return (
                <ProjectGroup
                  key={group.key}
                  group={group}
                  stateOf={stateOf}
                  collapsed={collapsed.has(group.key)}
                  onToggleCollapsed={() => toggleCollapsed(group.key)}
                  selected={selected}
                  onSelect={toggleSelected}
                  onStart={(id) => startTunnel.mutate(id)}
                  onStop={(id) => stopTunnel.mutate(id)}
                  onEditProfile={(p) => openEditor(p)}
                  onDuplicateProfile={(id) => duplicateProfile.mutate(id)}
                  onDeleteProfile={(id) => deleteProfile.mutate(id)}
                  onStartAll={
                    group.project ? () => startProject.mutate(group.project!.id) : undefined
                  }
                  onStopAll={
                    group.project ? () => stopProject.mutate(group.project!.id) : undefined
                  }
                  onEditProject={
                    group.project ? () => openProjectEditor(group.project!) : undefined
                  }
                  onMoveUp={
                    group.project && index > 0
                      ? () => moveProject(group.project!.id, visibleProjects[index - 1].id)
                      : undefined
                  }
                  onMoveDown={
                    group.project && index >= 0 && index < visibleProjects.length - 1
                      ? () => moveProject(group.project!.id, visibleProjects[index + 1].id)
                      : undefined
                  }
                  onDeleteProject={
                    group.project ? () => deleteProject.mutate(group.project!.id) : undefined
                  }
                />
              );
            })
          )}
        </div>
      )}

      {/* The editor is a drawer over the list: it no longer pushes the rows
        * down, and it is never scrolled out of view. */}
      <ProfileEditor
        open={editorOpen}
        profile={editing}
        onOpenChange={(open) => {
          if (open) setEditorOpen(true);
          else closeEditor();
        }}
        onSubmit={submit}
        busy={createProfile.isPending || updateProfile.isPending}
      />

      <ProjectEditor
        open={projectEditorOpen}
        project={editingProject}
        onOpenChange={(open) => {
          if (open) setProjectEditorOpen(true);
          else closeProjectEditor();
        }}
        onSubmit={submitProject}
        busy={createProject.isPending || updateProject.isPending}
      />
    </div>
  );
}
