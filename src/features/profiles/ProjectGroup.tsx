import { useState } from "react";
import { ChevronDown, ChevronRight, Pencil, Play, Square, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { HoverTip } from "@/components/ui/hover-tip";
import { ProfileRow } from "./ProfileRow";
import type { ProfileGroup as Group } from "./grouping";
import { ACTIVE } from "./states";
import type { Profile, TunnelState } from "@/lib/schemas";

/**
 * The dot in front of a project's name — one class per colour token.
 *
 * All eight tokens resolve to eight pairwise-distinct colours, in the light
 * theme and in the dark one:
 *
 *   slate  bg-fg-3          #65656e / #9a9aa2
 *   blue   bg-[#3b82f6]     #3b82f6
 *   green  bg-success       #16a34a / #4ade80
 *   amber  bg-[#eab308]     #eab308 / #facc15  (dark: bg-[#facc15])
 *   rose   bg-danger        #dc2626 / #f87171
 *   violet bg-[#8b5cf6]     #8b5cf6
 *   cyan   bg-[#06b6d4]     #06b6d4
 *   orange bg-[#f97316]     #f97316
 *
 * Two rules shape the table:
 *
 *   - No token borrows `--action-bg`. The theme colour is reserved for the
 *     `--action-*` and `--ring` slots (see src/index.css), and the project
 *     dot is not an action.
 *   - `blue` and `orange` used to be the same pixel (#f97316): `blue` was
 *     `bg-action` and `orange` was a literal #f97316. `amber` was
 *     `--warning` (#d97706), only a shade away from the orange in the light
 *     theme, so it takes its own hex too.
 */
export const PROJECT_COLOR_CLASS: Record<string, string> = {
  slate: "bg-fg-3",
  blue: "bg-[#3b82f6]",
  green: "bg-success",
  amber: "bg-[#eab308] dark:bg-[#facc15]",
  rose: "bg-danger",
  violet: "bg-[#8b5cf6]",
  cyan: "bg-[#06b6d4]",
  orange: "bg-[#f97316]",
};

interface Props {
  group: Group;
  stateOf: (profileId: string) => TunnelState | undefined;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  selected: Set<string>;
  onSelect: (id: string, selected: boolean) => void;
  onStart: (id: string) => void;
  onStop: (id: string) => void;
  onEditProfile: (profile: Profile) => void;
  onDuplicateProfile: (id: string) => void;
  onDeleteProfile: (id: string) => void;
  /** Absent for the ungrouped group — there is no project to run. */
  onStartAll?: () => void;
  onStopAll?: () => void;
  /** Absent for the ungrouped group — there is no project to edit. */
  onEditProject?: () => void;
  onMoveUp?: () => void;
  onMoveDown?: () => void;
  onDeleteProject?: () => void;
}

export function ProjectGroup({
  group,
  stateOf,
  collapsed,
  onToggleCollapsed,
  selected,
  onSelect,
  onStart,
  onStop,
  onEditProfile,
  onDuplicateProfile,
  onDeleteProfile,
  onStartAll,
  onStopAll,
  onEditProject,
  onMoveUp,
  onMoveDown,
  onDeleteProject,
}: Props) {
  const { t } = useTranslation();
  const [confirmingDelete, setConfirmingDelete] = useState(false);

  const name = group.project?.name ?? t("projects.ungrouped");
  const total = group.profiles.length;
  const running = group.profiles.filter((p) => stateOf(p.id) === "Running").length;
  const anyActive = group.profiles.some((p) =>
    ACTIVE.includes(stateOf(p.id) ?? "Stopped"),
  );
  const anyError = group.profiles.some((p) => stateOf(p.id) === "Error");
  const anyDown = group.profiles.some((p) => {
    const state = stateOf(p.id) ?? "Stopped";
    return state === "Stopped" || state === "Error";
  });

  return (
    <section className="space-y-2">
      <div
        data-testid="project-group-header"
        className="flex items-center gap-2 px-1"
      >
        <button
          type="button"
          onClick={onToggleCollapsed}
          aria-expanded={!collapsed}
          aria-label={name}
          className="flex min-w-0 items-center gap-2 text-start"
        >
          {collapsed ? (
            <ChevronRight size={16} strokeWidth={1.75} className="text-fg-3" />
          ) : (
            <ChevronDown size={16} strokeWidth={1.75} className="text-fg-3" />
          )}
          {group.project && (
            <span
              aria-hidden
              className={`h-2 w-2 shrink-0 rounded-full ${
                PROJECT_COLOR_CLASS[group.project.color] ?? "bg-fg-3"
              }`}
            />
          )}
          <span className="truncate text-strong text-fg-1">{name}</span>
        </button>

        {group.project?.description && (
          <span className="min-w-0 flex-1 truncate text-caption text-fg-3">
            {group.project.description}
          </span>
        )}
        {!group.project?.description && <span className="flex-1" />}

        <span
          className={`shrink-0 text-caption ${
            anyError ? "text-danger-text" : "text-fg-3"
          }`}
        >
          {t("projects.running", { running, total })}
        </span>

        {/*
          * "Start all" / "Stop all" run the **project's** tunnels. The
          * ungrouped group has no project, so there is nothing to run —
          * the buttons would do nothing at all.
          */}
        {group.project && onStartAll && (
          <HoverTip content={t("projects.startAll")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={onStartAll}
              aria-label={t("projects.startAll")}
              disabled={!anyDown}
            >
              <Play size={16} strokeWidth={1.75} />
            </Button>
          </HoverTip>
        )}
        {group.project && onStopAll && (
          <HoverTip content={t("projects.stopAll")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={onStopAll}
              aria-label={t("projects.stopAll")}
              disabled={!anyActive}
            >
              <Square size={16} strokeWidth={1.75} />
            </Button>
          </HoverTip>
        )}

        {onEditProject && (
          <HoverTip content={t("projects.editAction")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={onEditProject}
              aria-label={t("projects.editAction")}
            >
              <Pencil size={16} strokeWidth={1.75} />
            </Button>
          </HoverTip>
        )}
        {onMoveUp && (
          <HoverTip content={t("projects.moveUp")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={onMoveUp}
              aria-label={t("projects.moveUp")}
            >
              <span aria-hidden className="text-caption">↑</span>
            </Button>
          </HoverTip>
        )}
        {onMoveDown && (
          <HoverTip content={t("projects.moveDown")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={onMoveDown}
              aria-label={t("projects.moveDown")}
            >
              <span aria-hidden className="text-caption">↓</span>
            </Button>
          </HoverTip>
        )}
        {onDeleteProject && (
          <HoverTip content={t("projects.deleteAction")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={() => setConfirmingDelete(true)}
              aria-label={t("projects.deleteAction")}
              className="hover:bg-danger-soft hover:text-danger-text"
            >
              <Trash2 size={16} strokeWidth={1.75} />
            </Button>
          </HoverTip>
        )}
      </div>

      {!collapsed && (
        <div className="space-y-2">
          {group.profiles.map((profile) => (
            <ProfileRow
              key={profile.id}
              profile={profile}
              state={stateOf(profile.id)}
              selected={selected.has(profile.id)}
              onSelect={onSelect}
              onStart={onStart}
              onStop={onStop}
              onEdit={onEditProfile}
              onDuplicate={onDuplicateProfile}
              onDelete={onDeleteProfile}
            />
          ))}
        </div>
      )}

      {onDeleteProject && (
        <ConfirmDialog
          open={confirmingDelete}
          title={t("projects.deleteConfirm")}
          message={t("projects.deleteWarning", { name })}
          confirmText={t("projects.deleteYes")}
          cancelText={t("projects.deleteNo")}
          variant="destructive"
          onConfirm={() => {
            setConfirmingDelete(false);
            onDeleteProject();
          }}
          onCancel={() => setConfirmingDelete(false)}
        />
      )}
    </section>
  );
}
