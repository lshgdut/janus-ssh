import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";
import { qk } from "./keys";

/**
 * The event the engine emits after every mutating IPC call.
 *
 * The GUI role owns the engine, so a change made in a terminal reaches
 * the frontend through this event (spec §9.3).
 */
export const STATE_CHANGED_EVENT = "janus:state-changed";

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
