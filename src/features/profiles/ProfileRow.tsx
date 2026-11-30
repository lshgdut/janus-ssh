import { useState } from "react";
import { Copy, Pencil, Play, Square, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { Profile, TunnelState } from "@/lib/schemas";

interface Props {
  profile: Profile;
  /** The tunnel's state, as the engine reports it. A profile that was
   *  never started has no entry in the engine's map — that is "Stopped". */
  state?: TunnelState;
  onStart: (id: string) => void;
  onStop: (id: string) => void;
  onEdit?: (profile: Profile) => void;
  onDuplicate?: (id: string) => void;
  onDelete?: (id: string) => void;
}

/** The states in which a tunnel process may be alive. */
const ACTIVE: TunnelState[] = [
  "Running",
  "Starting",
  "Reconnecting",
  "Stopping",
  "Error",
];

/** The states in which a start would be refused by the engine. */
const BUSY: TunnelState[] = ["Running", "Starting", "Reconnecting", "Stopping"];

const BADGE: Record<TunnelState, string> = {
  Stopped: "bg-muted text-muted-foreground",
  Starting: "bg-amber-500/20 text-amber-600",
  Running: "bg-green-500/20 text-green-600",
  Reconnecting: "bg-amber-500/20 text-amber-600",
  Stopping: "bg-amber-500/20 text-amber-600",
  Error: "bg-destructive/20 text-destructive",
};

export function ProfileRow({
  profile,
  state,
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
      className="p-4 border border-border rounded bg-card"
    >
      <div className="flex items-center justify-between">
        <div>
          <h3 className="font-medium">{profile.name}</h3>
          <p className="text-sm text-muted-foreground">@{profile.ssh_host_alias}</p>
        </div>
        <div className="flex items-center gap-2">
          <span
            data-testid={`profile-state-${profile.id}`}
            className={`px-2 py-1 rounded text-xs ${BADGE[current]}`}
          >
            {t(`tunnel.state.${current}`)}
          </span>
          <button
            onClick={() => onStart(profile.id)}
            // Starting a tunnel that is already up is refused by the
            // engine — the button says so instead of failing afterwards.
            disabled={busy}
            className="px-3 py-1 bg-green-600 text-white rounded text-sm flex items-center gap-1 disabled:opacity-40 disabled:cursor-not-allowed"
          >
            <Play size={14} /> {t("profiles.start")}
          </button>
          <button
            onClick={() => onStop(profile.id)}
            // "Error" counts as active: the ssh process may still be
            // alive after a failed start, and stopping is how it is
            // cleaned up.
            disabled={!active}
            className="px-3 py-1 bg-red-600 text-white rounded text-sm flex items-center gap-1 disabled:opacity-40 disabled:cursor-not-allowed"
          >
            <Square size={14} /> {t("profiles.stop")}
          </button>
          {onEdit && (
            <button
              onClick={() => onEdit(profile)}
              aria-label={t("profiles.editAction")}
              title={t("profiles.editAction")}
              className="p-2 rounded hover:bg-accent"
            >
              <Pencil size={16} />
            </button>
          )}
          {onDuplicate && (
            <button
              onClick={() => onDuplicate(profile.id)}
              aria-label={t("profiles.duplicateAction")}
              title={t("profiles.duplicateAction")}
              className="p-2 rounded hover:bg-accent"
            >
              <Copy size={16} />
            </button>
          )}
          {onDelete && !confirmingDelete && (
            <button
              onClick={() => setConfirmingDelete(true)}
              aria-label={t("profiles.deleteAction")}
              title={t("profiles.deleteAction")}
              className="p-2 rounded hover:bg-destructive/10 text-destructive"
            >
              <Trash2 size={16} />
            </button>
          )}
        </div>
      </div>

      {confirmingDelete && onDelete && (
        <div className="flex items-center gap-2 mt-3 text-sm">
          <span>{t("profiles.deleteConfirm")}</span>
          <button
            onClick={() => {
              setConfirmingDelete(false);
              onDelete(profile.id);
            }}
            className="px-2 py-1 bg-destructive text-destructive-foreground rounded text-xs"
          >
            {t("profiles.deleteYes")}
          </button>
          <button
            onClick={() => setConfirmingDelete(false)}
            className="px-2 py-1 border border-border rounded text-xs"
          >
            {t("profiles.deleteNo")}
          </button>
        </div>
      )}
    </div>
  );
}
