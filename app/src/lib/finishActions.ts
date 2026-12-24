import { tk } from "./i18n";
import type { PostAction, StartMode } from "./types";

/** Shared with the Scheduler. Only power actions with a cancellable countdown are
 * offered for a single download (#467). */
export const NO_ACTION = { type: "none", label: tk("Do nothing"), icon: "minus" } as const;
export const POWER_ACTIONS = [
  { type: "sleep", label: tk("Sleep"), icon: "sleep" },
  { type: "hibernate", label: tk("Hibernate"), icon: "moon" },
  { type: "shutdown", label: tk("Shut down"), icon: "power" },
  { type: "lock", label: tk("Lock screen"), icon: "lock" },
] as const;

export type PowerAction = Extract<PostAction, { type: (typeof POWER_ACTIONS)[number]["type"] }>;

/** Download later and Add to queue must never arm the Start download action. */
export function captureAction(mode: StartMode, choice: PowerAction["type"] | "none"): PowerAction | undefined {
  return mode.type === "now" && choice !== "none" ? { type: choice } : undefined;
}
