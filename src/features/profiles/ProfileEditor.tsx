import { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useSshHosts } from "@/lib/query/ssh-config";
import { Combobox } from "@/components/Combobox";
import type { Behavior, PortForward, Profile } from "@/lib/schemas";

/** What the editor hands back. The host alias is camelCase because it is
 *  a **command argument** (Tauri renames it); everything inside a forward
 *  is a serde field and stays snake_case. */
export interface ProfileFormValues {
  name: string;
  sshHostAlias: string;
  forwards: PortForward[];
  behavior: Behavior;
}

interface Props {
  /** The profile being edited — undefined means "create a new one". */
  profile?: Profile;
  onSubmit: (values: ProfileFormValues) => void;
  onCancel: () => void;
  busy?: boolean;
}

/** A UUID for a new port forward. */
function newId(): string {
  if (typeof crypto !== "undefined" && "randomUUID" in crypto) {
    return crypto.randomUUID();
  }
  return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (c) => {
    const r = (Math.random() * 16) | 0;
    const v = c === "x" ? r : (r & 0x3) | 0x8;
    return v.toString(16);
  });
}

const newForward = (): PortForward => ({
  id: newId(),
  local_host: "127.0.0.1",
  local_port: 8080,
  remote_host: "127.0.0.1",
  remote_port: 80,
  label: null,
});

const DEFAULT_BEHAVIOR: Behavior = {
  enabled: true,
  auto_reconnect: true,
  auto_start: false,
};

export function ProfileEditor({ profile, onSubmit, onCancel, busy }: Props) {
  const { t } = useTranslation();
  // The hosts in ~/.ssh/config — suggestions for the alias field. The
  // field stays free text: an alias that is not in the config is legal.
  const { data: hosts } = useSshHosts();

  const [name, setName] = useState(profile?.name ?? "");
  const [sshHostAlias, setSshHostAlias] = useState(profile?.ssh_host_alias ?? "");
  const [forwards, setForwards] = useState<PortForward[]>(
    profile?.forwards ?? []
  );
  const [behavior, setBehavior] = useState<Behavior>(
    profile?.behavior ?? DEFAULT_BEHAVIOR
  );

  const setForward = (index: number, patch: Partial<PortForward>) =>
    setForwards((current) =>
      current.map((f, i) => (i === index ? { ...f, ...patch } : f))
    );

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    onSubmit({
      name: name.trim(),
      sshHostAlias: sshHostAlias.trim(),
      forwards,
      behavior,
    });
  };

  const canSubmit = name.trim() !== "" && sshHostAlias.trim() !== "";

  return (
    <form
      onSubmit={submit}
      data-testid="profile-editor"
      className="p-4 border border-border rounded bg-card space-y-4"
    >
      <h3 className="font-medium">
        {profile ? t("profiles.edit") : t("profiles.new")}
      </h3>

      <div className="flex gap-3">
        <div className="flex-1">
          <label htmlFor="profile-name" className="block text-sm font-medium mb-1">
            {t("profiles.name")}
          </label>
          <input
            id="profile-name"
            type="text"
            value={name}
            onChange={(e) => setName(e.target.value)}
            className="border border-border rounded px-3 py-2 bg-background w-full"
          />
        </div>
        <div className="flex-1">
          <label
            htmlFor="profile-host"
            className="block text-sm font-medium mb-1"
          >
            {t("profiles.host")}
          </label>
          <Combobox
            id="profile-host"
            value={sshHostAlias}
            onChange={setSshHostAlias}
            options={(hosts ?? []).map((h) => h.alias)}
            placeholder={t("profiles.hostPlaceholder")}
            emptyLabel={t("profiles.noHosts")}
          />
        </div>
      </div>

      <div className="space-y-2">
        <div className="flex items-center justify-between">
          <span className="text-sm font-medium">{t("profiles.forwards")}</span>
          <button
            type="button"
            onClick={() => setForwards((c) => [...c, newForward()])}
            className="flex items-center gap-1 px-2 py-1 border border-border rounded text-sm"
          >
            <Plus size={14} /> {t("profiles.addForward")}
          </button>
        </div>

        {forwards.length === 0 && (
          <p className="text-sm text-muted-foreground">
            {t("profiles.noForwards")}
          </p>
        )}

        {forwards.map((f, index) => (
          <div key={f.id} className="flex gap-2 items-end">
            <div>
              <label
                htmlFor={`fwd-local-host-${f.id}`}
                className="block text-xs text-muted-foreground mb-1"
              >
                {t("profiles.localHost")}
              </label>
              <input
                id={`fwd-local-host-${f.id}`}
                type="text"
                value={f.local_host}
                onChange={(e) =>
                  setForward(index, { local_host: e.target.value })
                }
                className="border border-border rounded px-2 py-1 bg-background w-32"
              />
            </div>
            <div>
              <label
                htmlFor={`fwd-local-port-${f.id}`}
                className="block text-xs text-muted-foreground mb-1"
              >
                {t("profiles.localPort")}
              </label>
              <input
                id={`fwd-local-port-${f.id}`}
                type="number"
                value={f.local_port}
                onChange={(e) =>
                  setForward(index, { local_port: Number(e.target.value) })
                }
                className="border border-border rounded px-2 py-1 bg-background w-24"
              />
            </div>
            <div>
              <label
                htmlFor={`fwd-remote-host-${f.id}`}
                className="block text-xs text-muted-foreground mb-1"
              >
                {t("profiles.remoteHost")}
              </label>
              <input
                id={`fwd-remote-host-${f.id}`}
                type="text"
                value={f.remote_host}
                onChange={(e) =>
                  setForward(index, { remote_host: e.target.value })
                }
                className="border border-border rounded px-2 py-1 bg-background w-32"
              />
            </div>
            <div>
              <label
                htmlFor={`fwd-remote-port-${f.id}`}
                className="block text-xs text-muted-foreground mb-1"
              >
                {t("profiles.remotePort")}
              </label>
              <input
                id={`fwd-remote-port-${f.id}`}
                type="number"
                value={f.remote_port}
                onChange={(e) =>
                  setForward(index, { remote_port: Number(e.target.value) })
                }
                className="border border-border rounded px-2 py-1 bg-background w-24"
              />
            </div>
            <div>
              <label
                htmlFor={`fwd-label-${f.id}`}
                className="block text-xs text-muted-foreground mb-1"
              >
                {t("profiles.label")}
              </label>
              <input
                id={`fwd-label-${f.id}`}
                type="text"
                value={f.label ?? ""}
                onChange={(e) =>
                  setForward(index, { label: e.target.value || null })
                }
                className="border border-border rounded px-2 py-1 bg-background w-28"
              />
            </div>
            <button
              type="button"
              aria-label={t("profiles.removeForward")}
              onClick={() =>
                setForwards((c) => c.filter((_, i) => i !== index))
              }
              className="p-2 text-destructive rounded hover:bg-destructive/10"
            >
              <Trash2 size={16} />
            </button>
          </div>
        ))}
      </div>

      <div className="flex gap-4">
        <label className="flex items-center gap-2 text-sm cursor-pointer">
          <input
            type="checkbox"
            checked={behavior.enabled}
            onChange={(e) =>
              setBehavior((b) => ({ ...b, enabled: e.target.checked }))
            }
          />
          <span>{t("profiles.enabled")}</span>
        </label>
        <label className="flex items-center gap-2 text-sm cursor-pointer">
          <input
            type="checkbox"
            checked={behavior.auto_reconnect}
            onChange={(e) =>
              setBehavior((b) => ({ ...b, auto_reconnect: e.target.checked }))
            }
          />
          <span>{t("profiles.autoReconnect")}</span>
        </label>
        <label className="flex items-center gap-2 text-sm cursor-pointer">
          <input
            type="checkbox"
            checked={behavior.auto_start}
            onChange={(e) =>
              setBehavior((b) => ({ ...b, auto_start: e.target.checked }))
            }
          />
          <span>{t("profiles.autoStart")}</span>
        </label>
      </div>

      <div className="flex gap-2 justify-end">
        <button
          type="button"
          onClick={onCancel}
          className="px-3 py-2 border border-border rounded text-sm"
        >
          {t("common.cancel")}
        </button>
        <button
          type="submit"
          disabled={!canSubmit || busy}
          className="px-3 py-2 bg-primary text-primary-foreground rounded text-sm disabled:opacity-40"
        >
          {t("profiles.save")}
        </button>
      </div>
    </form>
  );
}
