import { webMode } from "./api";
import { tk } from "./i18n";

/** "Download complete" sounds to choose from (Settings › Sounds). "classic" is complete.wav;
 *  every other id plays sounds/complete-<id>.wav. Names are marked for translation: show
 *  them with `t(name)`. */
export const COMPLETE_SOUNDS: { id: string; name: string }[] = [
  { id: "classic", name: tk("Classic") },
  { id: "prism", name: "Prism" },
  { id: "pop", name: tk("Pop") },
  { id: "kalimba", name: tk("Kalimba") },
  { id: "snap", name: tk("Snap") },
  { id: "cascade", name: tk("Cascade") },
  { id: "glide", name: tk("Glide") },
  { id: "harp", name: tk("Harp") },
  { id: "droplet", name: tk("Droplet") },
  { id: "music-box", name: tk("Music box") },
  { id: "sparkle", name: tk("Sparkle") },
];

<<<<<<< HEAD
/** Linux desktop plays sounds through the system's player, from the app (#41): WebKitGTK's audio could
 *  stop the windows from updating. prism-web is a browser, so even Linux uses the shipped wav files. */
export const NATIVE_SOUNDS = !webMode && typeof navigator !== "undefined" && /Linux/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent);
=======
/** Audio files a sound of one's own can be (as SOUND_FILE_EXTENSIONS in settings.rs). */
export const SOUND_FILE_EXTENSIONS = ["wav", "mp3", "ogg", "oga", "flac", "m4a", "aac", "opus"];

/** The user's own file for `kind`, if one is set (#67); for "complete" only when the complete
 *  sound is "custom" (the setting, or the one being previewed). */
export function customSoundFile(
  s: { customComplete?: string; customFailed?: string; customQueue?: string },
  kind: string,
  completeSound?: string,
): string | null {
  const f = kind === "failed" ? s.customFailed : kind === "queue" ? s.customQueue : completeSound === "custom" ? s.customComplete : "";
  return f?.trim() ? f : null;
}

/** Linux plays sounds through the system's player, from the app (#41): WebKitGTK's audio could
 *  stop the windows from updating. Elsewhere the window plays them. */
export const NATIVE_SOUNDS = typeof navigator !== "undefined" && /Linux/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent);
>>>>>>> origin/main

/** The file (without .wav) under /sounds that plays for `kind`; an unknown complete sound
 *  falls back to the classic one. */
export function soundFile(kind: string, completeSound?: string): string {
  if (kind === "failed") return "failed";
  if (kind === "queue") return "queue";
  return completeSound && completeSound !== "classic" && COMPLETE_SOUNDS.some((s) => s.id === completeSound) ? `complete-${completeSound}` : "complete";
}
