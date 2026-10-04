import { Server, Folder, Settings as SettingsIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { NavLink } from "./NavLink";

export function Sidebar() {
  const { t } = useTranslation();
  return (
    <aside className="w-48 border-r border-border bg-card flex flex-col">
      <div className="p-4 border-b border-border">
        <h1 className="text-lg font-semibold">Janus SSH</h1>
      </div>
      <nav className="flex-1 p-2 space-y-1">
        <NavLink to="/profiles" icon={<Server size={16} />}>
          {t("nav.profiles")}
        </NavLink>
        <NavLink to="/hosts" icon={<Folder size={16} />}>
          {t("nav.hosts")}
        </NavLink>
        <NavLink to="/settings" icon={<SettingsIcon size={16} />}>
          {t("nav.settings")}
        </NavLink>
      </nav>
    </aside>
  );
}
