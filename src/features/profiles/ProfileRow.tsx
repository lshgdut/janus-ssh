import { useState } from "react";
import { Copy, Pencil, Play, Square, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Chip, type ChipProps } from "@/components/ui/chip";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { HoverTip } from "@/components/ui/hover-tip";
import type { Profile, TunnelState } from "@/lib/schemas";
import { ACTIVE, BUSY } from "./states";

interface Props {
  profile: Profile;
  /** The tunnel's state, as the engine reports it. A profile that was
   *  never started has no entry in the engine's map — that is "Stopped". */
  state?: TunnelState;
  /** Multi-select — the selection bar moves the selected profiles at once.
   *  Without `onSelect` the row carries no checkbox at all. */
  selected?: boolean;
  onSelect?: (id: string, selected: boolean) => void;
  onStart: (id: string) => void;
  onStop: (id: string) => void;
  onEdit?: (profile: Profile) => void;
  onDuplicate?: (id: string) => void;
  onDelete?: (id: string) => void;
}

/** The state as a chip: soft background, matching text colour. */
const CHIP: Record<TunnelState, ChipProps["tone"]> = {
  Stopped: "neutral",
  Starting: "warning",
  Running: "success",
  Reconnecting: "warning",
  Stopping: "warning",
  Error: "danger",
};

/**
 * The frame of the whole card.
 *
 * A chip in the corner is easy to miss — the card is mostly empty space and
 * the eye goes to the name. **The state marks the whole card**: the running
 * one takes the success tint and outline, the way the design system marks
 * the card that is currently in effect; a transitional or failed tunnel
 * only takes the outline, so a card is never tinted for a state the user is
 * about to leave.
 */
const FRAME: Record<TunnelState, string> = {
  Stopped: "border-border bg-surface",
  Starting: "border-warning bg-surface",
  Running: "border-success bg-success-soft",
  Reconnecting: "border-warning bg-surface",
  Stopping: "border-warning bg-surface",
  Error: "border-danger bg-surface",
};

export function ProfileRow({
  profile,
  state,
  selected,
  onSelect,
  onStart,
  onStop,
  onEdit,
  onDuplicate,
  onDelete,
}: Props) {
  const { t } = useTranslation();
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const current: TunnelState = state ?? "Stopped";
  const active = ACTIVE.includes(current);
  const busy = BUSY.includes(current);

  return (
    <div
      data-testid={`profile-row-${profile.id}`}
      className={`group flex min-h-card items-center gap-3 rounded-panel border px-3 py-card-y transition-[border-color,box-shadow] hover:shadow-v7-sm ${FRAME[current]}`}
    >
      {onSelect && (
        <Checkbox
          checked={selected ?? false}
          onCheckedChange={(checked) => onSelect(profile.id, checked)}
          aria-label={profile.name}
          className={
            selected
              ? ""
              : // Hidden until the row is hovered — but a keyboard focus
                // must show it too, or it is an invisible control.
                "opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
          }
        />
      )}

      <div className="min-w-0 flex-1">
        <h3 className="truncate text-strong text-fg-1">{profile.name}</h3>
        <p className="mt-0.5 truncate text-caption text-fg-2">
          @{profile.ssh_host_alias}
        </p>
      </div>

      <Chip
        tone={CHIP[current]}
        dot={current !== "Stopped"}
        data-testid={`profile-state-${profile.id}`}
      >
        {t(`tunnel.state.${current}`)}
      </Chip>

      <div className="flex shrink-0 items-center gap-0.5">
        <HoverTip content={t("profiles.start")}>
          <Button
            variant="quiet"
            size="icon-compact"
            onClick={() => onStart(profile.id)}
            aria-label={t("profiles.start")}
            // Starting a tunnel that is already up is refused by the
            // engine — the button says so instead of failing afterwards.
            disabled={busy}
          >
            <Play size={16} strokeWidth={1.75} />
          </Button>
        </HoverTip>
        <HoverTip content={t("profiles.stop")}>
          <Button
            variant="quiet"
            size="icon-compact"
            onClick={() => onStop(profile.id)}
            aria-label={t("profiles.stop")}
            // "Error" counts as active: the ssh process may still be
            // alive after a failed start, and stopping is how it is
            // cleaned up.
            disabled={!active}
          >
            <Square size={16} strokeWidth={1.75} />
          </Button>
        </HoverTip>
        {onEdit && (
          <HoverTip content={t("profiles.editAction")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={() => onEdit(profile)}
              aria-label={t("profiles.editAction")}
            >
              <Pencil size={16} strokeWidth={1.75} />
            </Button>
          </HoverTip>
        )}
        {onDuplicate && (
          <HoverTip content={t("profiles.duplicateAction")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={() => onDuplicate(profile.id)}
              aria-label={t("profiles.duplicateAction")}
            >
              <Copy size={16} strokeWidth={1.75} />
            </Button>
          </HoverTip>
        )}
        {onDelete && (
          <HoverTip content={t("profiles.deleteAction")}>
            <Button
              variant="quiet"
              size="icon-compact"
              onClick={() => setConfirmingDelete(true)}
              aria-label={t("profiles.deleteAction")}
              className="hover:bg-danger-soft hover:text-danger-text"
            >
              <Trash2 size={16} strokeWidth={1.75} />
            </Button>
          </HoverTip>
        )}
      </div>

      {onDelete && (
        <ConfirmDialog
          open={confirmingDelete}
          title={t("profiles.deleteConfirm")}
          message={t("profiles.deleteWarning", { name: profile.name })}
          confirmText={t("profiles.deleteYes")}
          cancelText={t("profiles.deleteNo")}
          onConfirm={() => {
            setConfirmingDelete(false);
            onDelete(profile.id);
          }}
          onCancel={() => setConfirmingDelete(false)}
        />
      )}
    </div>
  );
}
