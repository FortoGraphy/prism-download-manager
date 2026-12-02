// Path helpers shared by windows and panes.

import { useApp } from "./store";

export function fullPath(dir: string, name: string): string {
  const sep = dir.includes("\\") ? "\\" : "/";
  return dir.endsWith(sep) ? `${dir}${name}` : `${dir}${sep}${name}`;
}

/** The folder "Put it in its own folder" makes for a file (#223): its name without the extension
 *  (`Example.zip` → `Example`), without the dots and spaces Windows can't end a folder name with. */
export function ownFolderName(fileName: string): string {
  const stem = fileName.replace(/\.[^./\\]{1,12}$/, "").replace(/[. ]+$/, "");
  return stem || fileName;
}

/** Where a category's files go when the user hasn't picked a folder explicitly. */
export function folderFor(categoryId: string, fallback: string): string {
  const st = useApp.getState();
  const cat = st.categories.find((c) => c.id === categoryId);
  const s = st.settings?.downloads;
  if (cat?.saveDir) return cat.saveDir;
  if (!s) return fallback;
  if (!s.useCategoryFolders || !cat) return s.defaultDir;
  const sep = s.defaultDir.includes("\\") ? "\\" : "/";
  return `${s.defaultDir.replace(/[\/]+$/, "")}${sep}${cat.name}`;
}
