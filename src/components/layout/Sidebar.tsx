import { Server, Folder, Settings as SettingsIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { NavLink } from "./NavLink";

export function Sidebar() {
  const { t } = useTranslation();
  return (
    <aside className="flex w-[200px] shrink-0 flex-col border-e border-border bg-sidebar">
      <div className="px-4 pb-3 pt-4">
        <h1 className="text-section text-fg-1">Janus SSH</h1>
      </div>
      <nav className="flex-1 space-y-0.5 px-2 pb-6">
        <NavLink to="/profiles" icon={<Server size={16} strokeWidth={1.75} />}>
          {t("nav.profiles")}
        </NavLink>
        <NavLink to="/hosts" icon={<Folder size={16} strokeWidth={1.75} />}>
          {t("nav.hosts")}
        </NavLink>
        <NavLink to="/settings" icon={<SettingsIcon size={16} strokeWidth={1.75} />}>
          {t("nav.settings")}
        </NavLink>
      </nav>
    </aside>
  );
}
