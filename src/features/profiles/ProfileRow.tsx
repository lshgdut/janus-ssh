import { Play, Square } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { Profile } from "@/lib/schemas";

interface Props {
  profile: Profile;
  onStart: (id: string) => void;
  onStop: (id: string) => void;
}

export function ProfileRow({ profile, onStart, onStop }: Props) {
  const { t } = useTranslation();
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
        <div className="flex gap-2">
          <button
            onClick={() => onStart(profile.id)}
            className="px-3 py-1 bg-green-600 text-white rounded text-sm flex items-center gap-1"
          >
            <Play size={14} /> {t("profiles.start")}
          </button>
          <button
            onClick={() => onStop(profile.id)}
            className="px-3 py-1 bg-red-600 text-white rounded text-sm flex items-center gap-1"
          >
            <Square size={14} /> {t("profiles.stop")}
          </button>
        </div>
      </div>
    </div>
  );
}
