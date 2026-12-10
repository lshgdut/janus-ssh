import type { TunnelState } from "@/lib/schemas";

/**
 * The tunnel states, in one place.
 *
 * The state list lives here so the row and the group cannot drift apart:
 * `ProfileRow` uses `ACTIVE` for its Stop button and `BUSY` for its Start
 * button, `ProjectGroup` uses `ACTIVE` for its "Stop all" button. When the
 * engine grows a state, one edit here moves all three buttons.
 */

/** The states in which a tunnel process may be alive. */
export const ACTIVE: TunnelState[] = [
  "Running",
  "Starting",
  "Reconnecting",
  "Stopping",
  "Error",
];

/** The states in which a start would be refused by the engine. */
export const BUSY: TunnelState[] = ["Running", "Starting", "Reconnecting", "Stopping"];
