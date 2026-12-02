/** Payload shapes crossing the popup ⇄ background boundary for media previews. */
import type { ImageTile } from './media-preview';

export interface TabPreviews {
  images: ImageTile[];
  /** media.key → poster URL declared by the page. */
  posters: Record<string, string>;
  /** Populated when the tab is refused; carries the refusal sentence. */
  offSite?: string;
  /** media.key → byte-range support observed on that asset's response (seek enabled). */
  ranges: Record<string, boolean>;
}
