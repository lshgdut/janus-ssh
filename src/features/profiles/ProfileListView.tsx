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
import { Button } from "@/components/ui/button";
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

  const closeEditor = () => {
    setEditorOpen(false);
    setEditing(undefined);
  };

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
        },
        { onSuccess: closeEditor }
      );
    }
  };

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
        {/* The one solid button of this view. */}
        <Button onClick={() => openEditor()}>
          <Plus size={16} strokeWidth={1.75} />
          {t("profiles.new")}
        </Button>
      </div>

      {isLoading && (
        <div className="p-8 text-center text-body text-fg-3">
          {t("common.loading")}
        </div>
      )}
      {isError && !dismissed && (
        <ErrorBanner error={error} onDismiss={() => setDismissed(true)} />
      )}
      {!isLoading && !isError && (
        <div className="space-y-2">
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
    </div>
  );
}
