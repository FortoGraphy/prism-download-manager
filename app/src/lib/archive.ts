// Extracting finished archives (#339, #345): what the list and the Download complete window show.

import { t } from "./i18n";
import type { ArchiveNote, DownloadItem } from "./types";

/** ZIP, 7z, RAR (a part of a split one too), tar and tar packed with gzip, xz, bzip2 or zstd:
 * what `prism_core::archive::detect` extracts. */
const ARCHIVE = /\.(zip|7z|rar|tar|tgz|txz|tbz2?|tzst|tar\.(gz|xz|bz2|zst|zstd))$|\.(7z|zip)\.\d{3,}$|\.r\d\d$/i;

export function isArchiveName(name: string): boolean {
  return ARCHIVE.test(name);
}

/** A finished archive "Extract" works on (not a video, which can be named anything). */
export function isExtractable(item: DownloadItem | undefined): item is DownloadItem {
  return !!item && item.status === "completed" && !["video", "hls", "dash"].includes(item.kind) && isArchiveName(item.fileName);
}

/** What became of the download's archive, if it was extracted or tried. */
export function archiveNote(item: DownloadItem | undefined): ArchiveNote | null {
  return item?.request?.archive ?? null;
}

/** Why an extraction didn't work, in plain words. */
export function extractProblem(reason: string | null | undefined, detail?: string | null): string {
  switch (reason) {
    case "needsPassword":
      return t("Needs a password");
    case "missingParts":
      return detail ? t("Waiting for the other parts: {parts}", { parts: detail }) : t("Waiting for the other parts");
    case "noSpace":
      return t("Not enough free space to extract it");
    case "tooBig":
      return t("It would unpack to far too much, so Prism stopped");
    case "damaged":
      return t("The archive is damaged or incomplete");
    case "unsupported":
      return t("Prism can’t extract this kind of archive");
    case "interrupted":
      return t("Prism was closed while extracting");
    case "busy":
      return t("Extracting…");
    default:
      return t("Couldn’t extract the archive");
  }
}

/** The short status the list shows for a finished archive, if any. */
export function archiveStatus(note: ArchiveNote | null): string | null {
  if (!note) return null;
  switch (note.state) {
    case "extracting":
      return t("Extracting…");
    case "extracted":
      return note.deleted ? t("Extracted, archive deleted") : t("Extracted");
    case "needsPassword":
      return t("Needs a password");
    case "waiting":
      return t("Waiting for the other parts");
    case "failed":
      return t("Couldn’t extract");
  }
}
