import { useState } from "react";
import { Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useProfiles } from "@/lib/query/profiles";
import {
  useCreateProfile,
  useDeleteProfile,
  useDuplicateProfile,
  useUpdateProfile,
} from "@/lib/query/profiles";
import { useStartTunnel, useStopTunnel, useTunnels } from "@/lib/query/tunnels";
import { ProfileRow } from "./ProfileRow";
import { ProfileEditor, type ProfileFormValues } from "./ProfileEditor";
import { EmptyState } from "./EmptyState";
import { ErrorBanner } from "@/components/layout/ErrorBanner";
import type { Profile } from "@/lib/schemas";

export function ProfileListView() {
  const { t } = useTranslation();
  const { data: profiles, isLoading, isError, error } = useProfiles();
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
  const [dismissed, setDismissed] = useState(false);

  // The editor is either closed, open for a new profile, or open for an
  // existing one.
  const [editorOpen, setEditorOpen] = useState(false);
  const [editing, setEditing] = useState<Profile | undefined>(undefined);

  const stateOf = (profileId: string) =>
    tunnels?.find((tunnel) => tunnel.profile_id === profileId)?.state;

  const openEditor = (profile?: Profile) => {
    setEditing(profile);
    setEditorOpen(true);
  };

  const submit = (values: ProfileFormValues) => {
    if (editing) {
      // The whole profile goes back — the command takes a `Profile`, and
      // the engine does not fill in `updated_at` for us.
      updateProfile.mutate({
        ...editing,
        name: values.name,
        ssh_host_alias: values.sshHostAlias,
        forwards: values.forwards,
        behavior: values.behavior,
        updated_at: new Date().toISOString(),
      });
    } else {
      createProfile.mutate({
        name: values.name,
        sshHostAlias: values.sshHostAlias,
        forwards: values.forwards,
        behavior: values.behavior,
      });
    }
    setEditorOpen(false);
    setEditing(undefined);
  };

  return (
    <div className="p-6">
      <div className="flex items-center justify-between mb-4">
        <h2 className="text-2xl font-semibold">{t("profiles.title")}</h2>
        <button
          onClick={() => openEditor()}
          className="flex items-center gap-2 px-3 py-2 bg-primary text-primary-foreground rounded text-sm"
        >
          <Plus size={16} /> {t("profiles.new")}
        </button>
      </div>
      {isLoading && (
        <div className="p-8 text-center text-muted-foreground">{t("common.loading")}</div>
      )}
      {isError && !dismissed && (
        <ErrorBanner error={error} onDismiss={() => setDismissed(true)} />
      )}
      {!isLoading && !isError && (
        <div className="space-y-3">
          {editorOpen && (
            <ProfileEditor
              profile={editing}
              onSubmit={submit}
              onCancel={() => {
                setEditorOpen(false);
                setEditing(undefined);
              }}
            />
          )}
          {profiles && profiles.length === 0 ? (
            <EmptyState />
          ) : (
            (profiles ?? []).map((p) => (
              <ProfileRow
                key={p.id}
                profile={p}
                state={stateOf(p.id)}
                onStart={(id) => startTunnel.mutate(id)}
                onStop={(id) => stopTunnel.mutate(id)}
                onEdit={(profile) => openEditor(profile)}
                onDuplicate={(id) => duplicateProfile.mutate(id)}
                onDelete={(id) => deleteProfile.mutate(id)}
              />
            ))
          )}
        </div>
      )}
    </div>
  );
}
