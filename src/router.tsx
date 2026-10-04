import { createBrowserRouter, Navigate } from "react-router-dom";
import { AppShell } from "@/components/layout/AppShell";
import { ProfileListView } from "@/features/profiles/ProfileListView";
import { HostsView } from "@/features/hosts/HostsView";
import { SettingsView } from "@/features/settings/SettingsView";

export const router = createBrowserRouter([
  {
    path: "/",
    element: <AppShell />,
    children: [
      { index: true, element: <Navigate to="/profiles" replace /> },
      { path: "profiles", element: <ProfileListView /> },
      { path: "hosts", element: <HostsView /> },
      { path: "settings", element: <SettingsView /> },
    ],
  },
]);
