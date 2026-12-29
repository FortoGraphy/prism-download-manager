import type { IconName } from "../design/icons";
import { tk } from "./i18n";

/** What can happen once every download is done (#467). */
export const WHEN_DONE: { type: "none" | "exit" | "sleep" | "hibernate" | "shutdown"; label: string; icon: IconName }[] = [
  { type: "none", label: tk("Do nothing"), icon: "minus" },
  { type: "exit", label: tk("Exit Prism"), icon: "exit" },
  { type: "sleep", label: tk("Sleep"), icon: "sleep" },
  { type: "hibernate", label: tk("Hibernate"), icon: "moon" },
  { type: "shutdown", label: tk("Shut down"), icon: "power" },
];
