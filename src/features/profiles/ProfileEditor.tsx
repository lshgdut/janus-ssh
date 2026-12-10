import { useEffect, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useSshHosts } from "@/lib/query/ssh-config";
import { useProjects } from "@/lib/query/projects";
import { Combobox } from "@/components/Combobox";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import {
  Sheet,
  SheetBody,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import type { Behavior, PortForward, Profile } from "@/lib/schemas";

/** What the editor hands back. The host alias is camelCase because it is
 *  a **command argument** (Tauri renames it); everything inside a forward
 *  is a serde field and stays snake_case. */
export interface ProfileFormValues {
  name: string;
  sshHostAlias: string;
  forwards: PortForward[];
  behavior: Behavior;
  /** The project the profile belongs to — `null` means "ungrouped". */
  projectId: string | null;
}

interface Props {
  open: boolean;
  /** The profile being edited — undefined means "create a new one". */
  profile?: Profile;
  onOpenChange: (open: boolean) => void;
  onSubmit: (values: ProfileFormValues) => void;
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

/** A label above its control — every input in the editor has one. */
function Field({
  id,
  label,
  className,
  children,
}: {
  id: string;
  label: string;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <div className={`flex flex-col gap-1.5 ${className ?? ""}`}>
      <Label htmlFor={id}>{label}</Label>
      {children}
    </div>
  );
}

/** One behaviour switch: the label on the left, the switch on the right. */
function Toggle({
  id,
  label,
  checked,
  onChange,
}: {
  id: string;
  label: string;
  checked: boolean;
  onChange: (value: boolean) => void;
}) {
  return (
    <div className="flex items-center justify-between gap-4">
      <Label htmlFor={id} className="text-body font-normal text-fg-1">
        {label}
      </Label>
      <Switch id={id} checked={checked} onCheckedChange={onChange} />
    </div>
  );
}

/**
 * The profile editor, in a right-hand drawer.
 *
 * It used to render inline above the list, which pushed the list down and —
 * for a profile far down the page — put the form outside the visible area.
 * The drawer overlays the list instead: the rows stay where they are, and
 * the form is always in view.
 */
export function ProfileEditor({
  open,
  profile,
  onOpenChange,
  onSubmit,
  busy,
}: Props) {
  const { t } = useTranslation();
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent width={560} closeLabel={t("common.close")}>
        {/*
          * Radix mounts the drawer's content only while it is open, so the
          * form below is a fresh component on every open: it starts from the
          * profile, and a cancelled draft is gone. This component stays
          * mounted across opens, which is why the state cannot live here.
          */}
        <ProfileForm
          profile={profile}
          onSubmit={onSubmit}
          onCancel={() => onOpenChange(false)}
          busy={busy}
        />
      </SheetContent>
    </Sheet>
  );
}

interface FormProps {
  profile?: Profile;
  onSubmit: (values: ProfileFormValues) => void;
  onCancel: () => void;
  busy?: boolean;
}

function ProfileForm({ profile, onSubmit, onCancel, busy }: FormProps) {
  const { t } = useTranslation();
  // The hosts in ~/.ssh/config — suggestions for the alias field. The
  // field stays free text: an alias that is not in the config is legal.
  const { data: hosts } = useSshHosts();
  // The projects the profile can go into.
  const { data: projects } = useProjects();

  const [name, setName] = useState(profile?.name ?? "");
  const [sshHostAlias, setSshHostAlias] = useState(profile?.ssh_host_alias ?? "");
  const [forwards, setForwards] = useState<PortForward[]>(
    profile?.forwards ?? []
  );
  const [behavior, setBehavior] = useState<Behavior>(
    profile?.behavior ?? DEFAULT_BEHAVIOR
  );

  // The Combobox works on project **names**: names are unique, so the name
  // is enough to find the id back on submit.
  const projectNames = (projects ?? []).map((p) => p.name);
  const [projectName, setProjectName] = useState(
    projects?.find((p) => p.id === profile?.project_id)?.name ?? ""
  );
  // Whether the user has edited the field. The project list may arrive
  // after the form mounts, and the fill-in must not overwrite what the
  // user typed.
  const [projectEdited, setProjectEdited] = useState(false);

  // The project the field names, and the id the engine stores.
  const trimmedProjectName = projectName.trim();
  // The Combobox filters its options case-insensitively, so the name in the
  // field is matched the same way: "Payments" names the project
  // "payments". An exact comparison would refuse a save for a name the
  // dropdown had just offered.
  //
  // An empty field is not a name — it means "no project", so it never
  // matches anything.
  const matched =
    trimmedProjectName === ""
      ? undefined
      : (projects ?? []).find(
          (p) => p.name.toLowerCase() === trimmedProjectName.toLowerCase(),
        );
  // The project list has not arrived yet: the name in the field cannot be
  // resolved at all.
  const projectsPending = projects === undefined;
  // A name that matches no project is a typo — and a typo must never
  // silently unbind the profile, so it blocks the save instead.
  const unknownProject = trimmedProjectName !== "" && !matched;
  // The id the engine stores:
  //
  // - a name that matches a project → that project;
  // - an empty field → no project — that is how a profile leaves one;
  // - the list is still loading → the name cannot be resolved, so the
  //   profile keeps the project it had. A slow query must not take a
  //   profile out of its project.
  const projectId =
    matched?.id ?? (projectsPending ? (profile?.project_id ?? null) : null);

  // `useProjects()` resolves after the first render, so the project's name
  // is not known yet when the form mounts — fill it in once it arrives.
  //
  // Only while the field is untouched: an empty field is also what the
  // user types to take the profile **out** of its project, and that must
  // stick.
  useEffect(() => {
    if (projectEdited || !projects) return;
    const found = projects.find((p) => p.id === profile?.project_id);
    // A project that is gone leaves the field empty: the profile has no
    // project any more, and the engine unbinds it on save.
    setProjectName(found?.name ?? "");
  }, [projects, profile?.project_id, projectEdited]);

  const setForward = (index: number, patch: Partial<PortForward>) =>
    setForwards((current) =>
      current.map((f, i) => (i === index ? { ...f, ...patch } : f))
    );

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    // A name that matches no project would unbind the profile — it is
    // refused by `canSubmit` already; this is the belt to that braces.
    if (unknownProject) return;
    onSubmit({
      name: name.trim(),
      sshHostAlias: sshHostAlias.trim(),
      forwards,
      behavior,
      projectId,
    });
  };

  const canSubmit =
    name.trim() !== "" &&
    sshHostAlias.trim() !== "" &&
    !unknownProject;

  return (
    <form
      onSubmit={submit}
      data-testid="profile-editor"
      className="flex min-h-0 flex-1 flex-col"
    >
      <SheetHeader>
        <SheetTitle>
          {profile ? t("profiles.edit") : t("profiles.new")}
        </SheetTitle>
        <SheetDescription>
          {profile ? `@${profile.ssh_host_alias}` : t("profiles.newDescription")}
        </SheetDescription>
      </SheetHeader>

      <SheetBody className="space-y-5">
        <Field id="profile-name" label={t("profiles.name")}>
          <Input
            id="profile-name"
            type="text"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </Field>

        <Field id="profile-host" label={t("profiles.host")}>
          <Combobox
            id="profile-host"
            value={sshHostAlias}
            onChange={setSshHostAlias}
            options={(hosts ?? []).map((h) => h.alias)}
            placeholder={t("profiles.hostPlaceholder")}
            emptyLabel={t("profiles.noHosts")}
          />
        </Field>

        <Field id="profile-project" label={t("projects.project")}>
          <Combobox
            id="profile-project"
            value={projectName}
            onChange={(value) => {
              setProjectEdited(true);
              setProjectName(value);
            }}
            options={projectNames}
            placeholder={t("projects.projectPlaceholder")}
            emptyLabel={t("projects.none")}
          />
          {unknownProject && (
            <p role="alert" className="text-caption text-danger-text">
              {t("projects.unknownProject", { name: trimmedProjectName })}
            </p>
          )}
        </Field>

        <div className="space-y-2">
          <div className="flex items-center justify-between">
            <span className="text-caption font-medium text-fg-1">
              {t("profiles.forwards")}
            </span>
            <Button
              type="button"
              variant="neutral"
              size="compact"
              onClick={() => setForwards((c) => [...c, newForward()])}
            >
              <Plus size={14} strokeWidth={1.75} />
              {t("profiles.addForward")}
            </Button>
          </div>

          {forwards.length === 0 && (
            <p className="rounded-panel border border-dashed border-border px-3 py-4 text-center text-caption text-fg-3">
              {t("profiles.noForwards")}
            </p>
          )}

          {forwards.map((f, index) => (
            <div
              key={f.id}
              className="space-y-2.5 rounded-panel border border-border bg-app p-3"
            >
              <div className="grid grid-cols-2 gap-2.5">
                <Field
                  id={`fwd-local-host-${f.id}`}
                  label={t("profiles.localHost")}
                >
                  <Input
                    id={`fwd-local-host-${f.id}`}
                    type="text"
                    value={f.local_host}
                    onChange={(e) =>
                      setForward(index, { local_host: e.target.value })
                    }
                  />
                </Field>
                <Field
                  id={`fwd-local-port-${f.id}`}
                  label={t("profiles.localPort")}
                >
                  <Input
                    id={`fwd-local-port-${f.id}`}
                    type="number"
                    value={f.local_port}
                    onChange={(e) =>
                      setForward(index, { local_port: Number(e.target.value) })
                    }
                  />
                </Field>
                <Field
                  id={`fwd-remote-host-${f.id}`}
                  label={t("profiles.remoteHost")}
                >
                  <Input
                    id={`fwd-remote-host-${f.id}`}
                    type="text"
                    value={f.remote_host}
                    onChange={(e) =>
                      setForward(index, { remote_host: e.target.value })
                    }
                  />
                </Field>
                <Field
                  id={`fwd-remote-port-${f.id}`}
                  label={t("profiles.remotePort")}
                >
                  <Input
                    id={`fwd-remote-port-${f.id}`}
                    type="number"
                    value={f.remote_port}
                    onChange={(e) =>
                      setForward(index, { remote_port: Number(e.target.value) })
                    }
                  />
                </Field>
              </div>
              <div className="flex items-end gap-2">
                <Field
                  id={`fwd-label-${f.id}`}
                  label={t("profiles.label")}
                  className="flex-1"
                >
                  <Input
                    id={`fwd-label-${f.id}`}
                    type="text"
                    value={f.label ?? ""}
                    onChange={(e) =>
                      setForward(index, { label: e.target.value || null })
                    }
                  />
                </Field>
                <Button
                  type="button"
                  variant="quiet"
                  size="icon-compact"
                  aria-label={t("profiles.removeForward")}
                  title={t("profiles.removeForward")}
                  onClick={() =>
                    setForwards((c) => c.filter((_, i) => i !== index))
                  }
                  className="text-danger hover:bg-danger-soft hover:text-danger-text"
                >
                  <Trash2 size={16} strokeWidth={1.75} />
                </Button>
              </div>
            </div>
          ))}
        </div>

        <div className="space-y-3 border-t border-border pt-4">
          <Toggle
            id="behavior-enabled"
            label={t("profiles.enabled")}
            checked={behavior.enabled}
            onChange={(enabled) => setBehavior((b) => ({ ...b, enabled }))}
          />
          <Toggle
            id="behavior-auto-reconnect"
            label={t("profiles.autoReconnect")}
            checked={behavior.auto_reconnect}
            onChange={(auto_reconnect) =>
              setBehavior((b) => ({ ...b, auto_reconnect }))
            }
          />
          <Toggle
            id="behavior-auto-start"
            label={t("profiles.autoStart")}
            checked={behavior.auto_start}
            onChange={(auto_start) =>
              setBehavior((b) => ({ ...b, auto_start }))
            }
          />
        </div>
      </SheetBody>

      <SheetFooter>
        <Button type="button" variant="neutral" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
        <Button type="submit" disabled={!canSubmit || busy}>
          {t("profiles.save")}
        </Button>
      </SheetFooter>
    </form>
  );
}
