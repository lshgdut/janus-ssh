import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { qk } from "./keys";

/**
 * The event the engine emits after every mutating IPC call.
 *
 * The GUI role owns the engine, so a change made in a terminal reaches
 * the frontend through this event (spec §9.3).
 */
export const STATE_CHANGED_EVENT = "janus:state-changed";

/** The menu bar's "Settings…" — navigate to the settings page. */
export const OPEN_SETTINGS_EVENT = "janus:open-settings";

/** The menu bar's "Refresh SSH Config" — re-read the hosts. */
export const REFRESH_HOSTS_EVENT = "janus:refresh-hosts";

/**
 * Refresh the frontend when the engine changes state outside the frontend.
 *
 * The CLI drives the engine over local IPC, so a profile edited in a
 * terminal never goes through a TanStack mutation — without this hook the
 * open window would keep showing stale data until the user focused away
 * and back.
 *
 * The GUI role emits `janus:state-changed` after every mutating IPC call.
 */
export function useEngineEvents(): void {
  const qc = useQueryClient();

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;

    listen(STATE_CHANGED_EVENT, () => {
      void qc.invalidateQueries({ queryKey: qk.profiles.all });
      void qc.invalidateQueries({ queryKey: qk.tunnels.all });
      // The project list is changed by the project commands and by the
      // profile commands (a profile that joins a project changes the
      // grouping), so it goes with the profiles.
      void qc.invalidateQueries({ queryKey: qk.projects.all });
      void qc.invalidateQueries({ queryKey: qk.settings });
    })
      .then((fn) => {
        // The component may already be gone by the time the listener is
        // registered — take it down again instead of leaking it.
        if (cancelled) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch(() => {
        // Not running inside Tauri (e.g. in tests) — nothing to listen to.
      });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [qc]);
}

/**
 * React to the menu bar's commands.
 *
 * The tray menu lives in Rust — it belongs to the shell, not to the
 * window — so the two things it cannot do itself (navigate the window,
 * refetch a query) are handed to the frontend as events.
 */
export function useTrayCommands(): void {
  const qc = useQueryClient();
  const navigate = useNavigate();

  useEffect(() => {
    let unlistenSettings: (() => void) | undefined;
    let unlistenHosts: (() => void) | undefined;
    let cancelled = false;

    listen(OPEN_SETTINGS_EVENT, () => {
      void navigate("/settings");
    })
      .then((fn) => {
        if (cancelled) {
          fn();
          return;
        }
        unlistenSettings = fn;
      })
      .catch(() => {
        // Not running inside Tauri (e.g. in tests) — nothing to listen to.
      });

    listen(REFRESH_HOSTS_EVENT, () => {
      void qc.invalidateQueries({ queryKey: qk.hosts.all });
    })
      .then((fn) => {
        if (cancelled) {
          fn();
          return;
        }
        unlistenHosts = fn;
      })
      .catch(() => {
        // Same as above.
      });

    return () => {
      cancelled = true;
      unlistenSettings?.();
      unlistenHosts?.();
    };
  }, [qc, navigate]);
}
