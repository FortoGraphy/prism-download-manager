import { useEffect, useMemo, useRef, useState } from "react";
import { Checkbox, Segmented, Select, Switch, TextField } from "../components/Controls";
import { RecentDirs } from "../components/RecentDirs";
import { SecondaryDownloadButton } from "../components/SecondaryDownloadButton";
import { PartPicker } from "../components/PartPicker";
import { WindowFrame } from "../components/WindowFrame";
import { Icon } from "../design/icons";
import { api, onCoreEvent, type PlaylistEntry, type VideoChoice, type VideoProbe } from "../lib/api";
import { formatBytes, formatClock, hostOf } from "../lib/format";
import { autoSubtitleFor, noSubtitlesFor, subtitleFiles, splitLangs, trackLangs } from "../lib/subtitles";
import { getLocale, t, tk } from "../lib/i18n";
import { patchSettings } from "../lib/actions";
import { opensByDefault } from "../lib/openTypes";
import { toggleRange } from "../lib/selection";
import { useApp } from "../lib/store";
import type { SniffedStream, StartMode, VideoCapture, VideoSection } from "../lib/types";
import { attempt, toast } from "../lib/ui";
import { MIN_PART, defaultRange, formatRange, isWhole, ltr, partSize, timelineLength } from "../lib/videoPart";
import { pickFolder, win } from "../lib/win";

type Sponsor = "off" | "mark" | "remove";

/** Quality presets applied to every entry of a playlist (the core resolves them per video). */
const preset = (id: string, kind: "video" | "audio", label: string, subLabel: string, extra: Partial<VideoChoice> = {}): VideoChoice => ({
  id,
  kind,
  label,
  subLabel,
  hdr: false,
  container: "mp4",
  accelerable: false,
  ...extra,
});

export const PLAYLIST_CHOICES: VideoChoice[] = [
  preset("best", "video", tk("Best available"), tk("Highest resolution per video")),
  preset("v1080", "video", "1080p", tk("or the closest below"), { height: 1080 }),
  preset("v720", "video", "720p", tk("smaller files"), { height: 720 }),
  preset("v480", "video", "480p", tk("smaller files"), { height: 480 }),
  preset("v360", "video", "360p", tk("smaller files"), { height: 360 }),
  preset("a-mp3", "audio", "MP3", "320 kbps", { audioFormat: "mp3", audioBitrateKbps: 320 }),
  preset("a-m4a", "audio", "M4A", "", { audioFormat: "m4a" }),
  preset("a-opus", "audio", "Opus", "", { audioFormat: "opus" }),
  preset("a-flac", "audio", "FLAC", "", { audioFormat: "flac" }),
];

type Format = "mp4" | "audio";

/** An audio format's name as the buttons show it. */
const audioName = (f: string | null | undefined) => (f === "opus" ? "Opus" : (f || "mp3").toUpperCase());

/** The audio-only rows (#315): the format as the label, what the file holds underneath. */
function audioRow(c: VideoChoice): VideoChoice {
  const kbps = c.audioBitrateKbps;
  const detail =
    c.audioFormat === "flac"
      ? t("Lossless, smaller than WAV")
      : kbps
        ? `${c.audioFormat === "m4a" ? "AAC " : ""}${kbps} kbps`
        : t("Original quality, not converted");
  return { ...c, label: audioName(c.audioFormat), subLabel: detail };
}
type Extent = "whole" | "part";

/** The video's id where its address has it (prism-core `video_id`: YouTube links). */
function videoId(pageUrl: string): string | undefined {
  let u: URL;
  try {
    u = new URL(pageUrl);
  } catch {
    return undefined;
  }
  const host = u.hostname.replace(/^(www\.)+/, "").replace(/^(m\.)+/, "");
  const seg = u.pathname.split("/").slice(1);
  let id: string | null | undefined;
  if (host === "youtube.com" || host === "music.youtube.com") id = u.searchParams.has("v") ? u.searchParams.get("v") : ["shorts", "live", "embed"].includes(seg[0]) ? seg[1] : undefined;
  else if (host === "youtu.be") id = seg[0];
  return id || undefined;
}

/**
 * The name a single video gets without one typed, minus the extension: the name template from
 * Settings (prism-core `render_name_template` and `sanitize_name`). Only shown in the name
 * field; an unchanged name isn't sent, so the core still decides it.
 */
function videoFileStem(template: string, title: string, pageUrl: string): string {
  let tpl = template.trim();
  if (tpl.endsWith(".%(ext)s")) tpl = tpl.slice(0, -".%(ext)s".length);
  let out = title;
  if (tpl) {
    out = tpl.replaceAll("%(title)s", () => title).replaceAll("%(id)s", () => videoId(pageUrl) ?? "");
    // Fields Prism doesn't know, and the brackets they leave empty.
    for (let start = out.indexOf("%("); start >= 0; start = out.indexOf("%(")) {
      const end = out.indexOf(")s", start);
      if (end < 0) break;
      out = out.slice(0, start) + out.slice(end + 2);
    }
    for (const empty of ["[]", "()", "{}"]) out = out.replaceAll(empty, "");
    out = out.split(/\s+/).filter(Boolean).join(" ").replace(/^[-_\s]+|[-_\s]+$/g, "") || title;
  }
  const safe = (out.split(/[/\\]/).pop() ?? "").replace(/[<>:"|?*\u0000-\u001f]/g, "_").trim().replace(/[. ]+$/, "");
  return safe || "download";
}

/** The simple model: MP4 at a chosen quality, or audio only in one of its formats. */
function splitChoices(all: VideoChoice[]): { video: VideoChoice[]; audio: VideoChoice[] } {
  const seen = new Set<string>();
  const video = all.filter((c) => {
    if (c.kind !== "video") return false;
    const key = `${c.height ?? 0}-${Math.round(c.fps ?? 0)}-${c.hdr ? 1 : 0}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
  const formats = new Set<string>();
  const audio = all.filter((c) => {
    if (c.kind !== "audio") return false;
    const f = c.audioFormat ?? "";
    if (formats.has(f)) return false;
    formats.add(f);
    return true;
  });
  return { video, audio };
}

/** "de-DE" as the interface's language names it: "German (Germany)". */
function languageName(code: string): string {
  try {
    return new Intl.DisplayNames([getLocale()], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** The tools' names as `toolsProgress` gives them. */
const TOOL_NAMES: Record<string, string> = { ytdlp: "yt-dlp", deno: "Deno", ffmpeg: "ffmpeg", ffprobe: "ffprobe" };

export default function VideoWindow({ id }: { id: string }) {
  const settings = useApp((s) => s.settings);
  const [cap, setCap] = useState<VideoCapture | null>(null);
  const [probe, setProbe] = useState<VideoProbe | null>(null);
  const [error, setError] = useState("");
  const [choice, setChoice] = useState<string>("");
  const [format, setFormat] = useState<Format>("mp4");
  // The sound's language, when the video has several (#476); "" is the original one.
  const [audioLang, setAudioLang] = useState("");
  // The audio-only format (#315): the one picked in the browser's menu, else Settings' own.
  const [audioId, setAudioId] = useState("");
  const [more, setMore] = useState(false);
  const [entries, setEntries] = useState<Set<string>>(new Set());
  const [subs, setSubs] = useState(settings?.video.embedSubtitles ?? false);
  const [saveSubs, setSaveSubs] = useState(settings?.video.writeSubtitles ?? false);
  const [subFormat, setSubFormat] = useState<"srt" | "original">(settings?.video.subtitleFormat ?? "srt");
  const [langs, setLangs] = useState(settings?.video.subtitleLangs ?? "en.*");
  const [autoSubs, setAutoSubs] = useState(settings?.video.autoSubtitles ?? false);
  const [thumb, setThumb] = useState(settings?.video.embedThumbnail ?? true);
  const [meta, setMeta] = useState(settings?.video.embedMetadata ?? true);
  const [embedChapters, setEmbedChapters] = useState(settings?.video.embedChapters ?? true);
  const [sponsor, setSponsor] = useState<Sponsor>(settings?.video.sponsorblock ?? "off");
  const [dir, setDir] = useState("");
  const [oneByOne, setOneByOne] = useState(false);
  const [extent, setExtent] = useState<Extent>("whole");
  const [range, setRange] = useState<VideoSection | null>(null);
  // The file name as typed; `null` until the user changes it.
  const [typedName, setTypedName] = useState<string | null>(null);
  // "Open when finished" for a single video (#391): as Settings › Downloads says, until ticked.
  const [openChoice, setOpenChoice] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  // The container set in Settings › Video & streams (MP4, MKV or WebM).
  const container = (["mp4", "mkv", "webm"] as const).find((c) => c === settings?.video.container) ?? "mp4";
  const containerName = container === "webm" ? "WebM" : container.toUpperCase();

  // A tool Prism downloads before it can read the formats (first use, #172): its progress.
  const [fetching, setFetching] = useState<{ tool: string; downloaded: number; total?: number | null } | null>(null);
  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void onCoreEvent((e) => {
      if (e.type !== "toolsProgress") return;
      const { tool, downloaded, total } = e.payload;
      setFetching(total && downloaded >= total ? null : { tool, downloaded, total });
    }).then((u) => (gone ? u() : (off = u)));
    return () => {
      gone = true;
      off?.();
    };
  }, []);

  useEffect(() => {
    void (async () => {
      const c = await attempt(api.getVideo(id), t("Could not load the video"));
      if (!c) return setError(t("This video request is no longer available."));
      setCap(c);
      try {
        const p = await api.probeVideo(c.pageUrl);
        setProbe(p);
        if (p.kind === "video") {
          const pref = settings?.video.preferredHeight ?? 1080;
          const pick = p.choices.find((x) => x.kind === "video" && (x.height ?? 0) <= pref) ?? p.choices[0];
          // A quality or audio format picked in the browser's menu comes picked here.
          const pre = c.preselected ? p.choices.find((x) => x.id === c.preselected) : undefined;
          if (pre?.kind === "audio") {
            setFormat("audio");
            setAudioId(pre.id);
          }
          setChoice((pre && pre.kind !== "audio" ? pre.id : pick?.id) ?? "");
        } else {
          // The preferred quality from Settings, or the closest preset below it (#99).
          const pref = settings?.video.preferredHeight ?? 1080;
          const pick = PLAYLIST_CHOICES.find((x) => x.kind === "video" && (x.height ?? 0) > 0 && (x.height ?? 0) <= pref);
          setChoice(pick?.id ?? "v1080");
          setEntries(new Set(p.entries.map((e) => e.url)));
        }
      } catch (e) {
        setError(e instanceof Error ? e.message : String(e));
      }
    })();
  }, [id, settings?.video.preferredHeight]);

  const choices = probe?.kind === "video" ? probe.choices : PLAYLIST_CHOICES;
  const { video, audio } = useMemo(() => splitChoices(choices), [choices]);
  const audioPicked =
    audio.find((c) => c.id === audioId) ?? audio.find((c) => c.audioFormat === (settings?.video.audioFormat ?? "m4a")) ?? audio[0];
  const audioLabel = audioName(audioPicked?.audioFormat);
  const picked = format === "audio" ? audioPicked : video.find((c) => c.id === choice) ?? video[0];
  const oneAtATime = probe?.kind === "playlist" && oneByOne;
  // #375: remembered in Settings › Video for the next playlist.
  const [plistFolder, setPlistFolder] = useState(settings?.video.playlistFolder ?? false);
  const choosePlistFolder = (v: boolean) => {
    setPlistFolder(v);
    void patchSettings({ video: { playlistFolder: v } });
  };
  // The core sends a list of tracks; its indexes were shown as languages (#257).
  const subLangs = useMemo(() => (probe?.kind === "video" ? trackLangs(probe.subtitles, false) : []), [probe]);
  const autoLangs = useMemo(() => (probe?.kind === "video" ? trackLangs(probe.subtitles, true) : []), [probe]);
  // The subtitles on their own (#435).
  const subFiles = useMemo(() => (probe?.kind === "video" ? subtitleFiles(probe.subtitles, splitLangs(settings?.video.subtitleLangs ?? "en.*")) : []), [probe, settings?.video.subtitleLangs]);
  const [subLang, setSubLang] = useState("");
  const subFile = subFiles.find((f) => f.lang === subLang) ?? subFiles[0];
  const named = (probe?.kind === "video" ? probe.title : probe?.kind === "playlist" ? probe.title : null) ?? cap?.title;
  // The English fallback goes to the core; only the shown one is translated.
  const title = named ?? "Video";
  // A single video can be renamed (#94); the format decides the extension, as in the core.
  const stem = cap ? videoFileStem(settings?.video.fileTemplate ?? "", title, cap.pageUrl) : "";
  const ext = format === "audio" ? (picked?.audioFormat ?? "mp3") : container;
  const fileName = typedName?.trim();
  // The same file already in the folder (#108): ask, as the download dialog does.
  const [exists, setExists] = useState(false);
  const [conflict, setConflict] = useState<"rename" | "overwrite">(settings?.downloads.conflict === "overwrite" ? "overwrite" : "rename");
  const target = probe?.kind === "video" ? `${fileName || stem}.${ext}` : "";
  useEffect(() => {
    if (!target) return setExists(false);
    let live = true;
    const timer = setTimeout(() => {
      api
        .videoFileExists(dir.trim() || undefined, target, format === "audio")
        .then((e) => live && setExists(!!e))
        .catch(() => live && setExists(false));
    }, 250);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [target, dir, format]);

  // "Only a part": a single video of known length that isn't live.
  const info = probe?.kind === "video" ? probe : null;
  const live = !!info && (info.isLive || ["is_live", "is_upcoming", "post_live"].includes(info.liveStatus ?? ""));
  const total = info?.duration && !live ? timelineLength(info.duration) : 0;
  const canCut = total > MIN_PART;
  const chapters = useMemo(() => (info?.chapters ?? []).filter((c) => c.end > c.start), [info]);
  const cutting = canCut && extent === "part" && range != null;
  // Everything selected is the whole video: a normal download.
  const section = cutting && !isWhole(range, total) ? range : null;
  const pickExtent = (v: Extent) => {
    setExtent(v);
    if (v === "part" && !range) setRange(defaultRange(total, chapters));
  };
  // The part panel makes the quality list scroll: keep the picked quality in sight.
  const qualities = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const list = qualities.current;
    const row = list?.querySelector(".qopt.on")?.getBoundingClientRect();
    const box = list?.getBoundingClientRect();
    if (!list || !row || !box) return;
    if (row.bottom > box.bottom) list.scrollTop += row.bottom - box.bottom + 4;
    else if (row.top < box.top) list.scrollTop -= box.top - row.top + 4;
  }, [cutting, picked?.id, probe]);

  const confirm = async (mode: StartMode) => {
    if (!cap || !picked) return;
    setBusy(true);
    const n = await attempt(
      api.confirmVideo({
        captureId: cap.id,
        pageUrl: cap.pageUrl,
        choice: audioLang ? { ...picked, audioLang } : picked,
        options: {
          container,
          audioFormat: picked.audioFormat ?? "mp3",
          embedSubtitles: subs,
          writeSubtitles: saveSubs,
          subtitleFormat: subFormat,
          subLangs: splitLangs(langs),
          autoSubtitles: autoSubs,
          embedThumbnail: thumb,
          embedMetadata: meta,
          embedChapters,
          sponsorblock: { mode: sponsor, categories: ["sponsor", "selfpromo", "interaction"] },
        },
        saveDir: dir || undefined,
        title,
        thumbnail: info?.thumbnail ?? undefined,
        duration: info?.duration ?? undefined,
        entries:
          probe?.kind === "playlist"
            ? probe.entries.flatMap((e, i) => (entries.has(e.url) ? [{ url: e.url, title: e.title ?? null, index: i + 1 }] : []))
            : [],
        oneAtATime,
        playlistFolder: probe?.kind === "playlist" ? plistFolder : undefined,
        section: section ?? undefined,
        fileName: probe?.kind === "video" && fileName && fileName !== stem ? fileName : undefined,
        conflict: exists ? conflict : undefined,
        openWhenFinished: probe?.kind === "video" ? (openChoice ?? undefined) : undefined,
        mode,
      }),
      t("Could not add the video"),
    );
    setBusy(false);
    if (n !== undefined) void win.close();
  };
  const onlySubtitles = async () => {
    if (!cap || !subFile) return;
    setBusy(true);
    const n = await attempt(
      api.addSubtitles({ url: subFile.url, fileName: `${fileName || stem}.${subFile.lang}.${subFile.ext}`, referer: cap.pageUrl, saveDir: dir.trim() || undefined }),
      t("Could not add the download"),
    );
    setBusy(false);
    if (n !== undefined) cancel();
  };
  const cancel = () => {
    if (cap) void api.cancelVideo(cap.id);
    void win.close();
  };

  return (
    <WindowFrame kind="video" title={t("Download video")} icon={<Icon name="video" size={17} className="text-accent" />} onClose={cancel} enterConfirms className="video">
      <div className="wbody">
        <div className="vhead">
          <span className="vthumb" style={probe?.kind === "video" && probe.thumbnail ? { backgroundImage: `url("${probe.thumbnail}")` } : undefined}>
            {probe?.kind === "video" && probe.duration ? <span className="thumb__dur">{formatClock(probe.duration)}</span> : null}
            {!probe && !error && <span className="vthumb__shimmer" />}
          </span>
          <div className="vhead__txt">
            <b>{named ?? t("Video")}</b>
            <small>
              {probe?.kind === "video"
                ? [probe.uploader ?? probe.channel, probe.isLive ? t("Live") : null, hostOf(cap?.pageUrl)].filter(Boolean).join(" · ")
                : probe?.kind === "playlist"
                  ? t("Playlist · {count} videos", { count: probe.entries.length })
                  : hostOf(cap?.pageUrl)}
            </small>
          </div>
        </div>

        {!probe && !error && (
          <div className="vloading">
            <Icon name="retry" size={15} className="anim-spin" />{" "}
            {fetching
              ? t("Downloading {tool} for videos… {progress}", {
                  tool: TOOL_NAMES[fetching.tool] ?? fetching.tool,
                  progress: fetching.total ? `${Math.round((fetching.downloaded / fetching.total) * 100)} %` : formatBytes(fetching.downloaded),
                })
              : t("Reading available formats…")}
          </div>
        )}
        {error && (
          <div className="banner banner--warn">
            <Icon name="warning" size={16} />
            <div>
              <b>{t("Couldn’t read this page’s formats")}</b>
              <div className="t-small">{error}</div>
            </div>
          </div>
        )}

        {probe?.kind === "playlist" && <Playlist entries={probe.entries} checked={entries} onChange={setEntries} />}
        {probe?.kind === "playlist" && (
          <div className="vopt vopt--plist">
            <Checkbox checked={oneByOne} onChange={setOneByOne}>
              {t("One at a time")} <span className="text-tertiary">— {t("each video starts when the one before it is done")}</span>
            </Checkbox>
          </div>
        )}
        {probe?.kind === "playlist" && (
          <div className="vopt vopt--plist">
            <Checkbox checked={plistFolder} onChange={choosePlistFolder}>
              {t("Put playlists in their own folder")}
            </Checkbox>
          </div>
        )}

        {probe && (
          <div className="vformat">
            <Segmented<Format>
              label={t("Format")}
              value={format}
              onChange={setFormat}
              options={[
                { value: "mp4", label: t("{format} video", { format: containerName }) },
                { value: "audio", label: t("Audio only") },
              ]}
            />
            {canCut && (
              <Segmented<Extent>
                label={t("Part of the video")}
                value={extent}
                onChange={pickExtent}
                options={[
                  { value: "whole", label: t("Whole video") },
                  { value: "part", label: t("Only a part") },
                ]}
              />
            )}
          </div>
        )}
        {cutting && <PartPicker total={total} chapters={chapters} value={range} onChange={setRange} size={partSize(picked?.estSize, range, info?.duration ?? total)} />}

        {probe && format === "mp4" && (
          <div ref={qualities} className={`choices${cutting && video.length > 2 ? " choices--shrink" : ""}`} role="radiogroup" aria-label={t("Quality")}>
            <div className="qsec">{probe.kind === "playlist" ? t("Quality for every video") : t("Quality")}</div>
            {video.map((c) => (
              <ChoiceRow key={c.id} c={c} on={c.id === picked?.id} onPick={() => setChoice(c.id)} />
            ))}
          </div>
        )}
        {probe && format === "audio" && audio.length > 0 && (
          <div className="choices" role="radiogroup" aria-label={t("Audio format")}>
            <div className="qsec">{t("Audio format")}</div>
            {audio.map((c) => (
              <ChoiceRow key={c.id} c={audioRow(c)} on={c.id === audioPicked?.id} onPick={() => setAudioId(c.id)} />
            ))}
          </div>
        )}

        {probe && (
          <div className="vopts">
            {probe.kind === "video" && (probe.audioLanguages?.length ?? 0) > 1 && (
              <div className="vopt">
                <span>
                  <Icon name="music" size={15} /> {t("Audio language")}
                </span>
                <Select
                  label={t("Audio language")}
                  value={audioLang || probe.audioLanguages![0]!}
                  onChange={(v) => setAudioLang(v === probe.audioLanguages![0] ? "" : v)}
                  options={probe.audioLanguages!.map((code, i) => ({ value: code, label: i ? languageName(code) : `${languageName(code)} · ${t("Original")}` }))}
                />
              </div>
            )}
            {probe.kind === "video" && (
              <div className="vopt">
                <span>
                  <Icon name="file" size={15} /> {t("File name")}
                </span>
                <div className="withbtn">
                  <TextField value={typedName ?? stem} onChange={setTypedName} label={t("File name")} placeholder={stem} trailing={<span className="input__suffix" dir="ltr">.{ext}</span>} />
                </div>
              </div>
            )}
            <div className="vopt">
              <span>
                <Icon name="folder" size={15} /> {t("Save to")}
              </span>
              <div className="withbtn">
                <TextField value={dir} onChange={setDir} label={t("Save folder")} placeholder={format === "audio" ? t("Music folder (default)") : t("Video folder (default)")} />
                <button type="button" className="btn" onClick={async () => setDir((await pickFolder(dir)) ?? dir)}>
                  {t("Browse…")}
                </button>
                <RecentDirs current={dir} onPick={setDir} />
              </div>
            </div>
            {probe.kind === "video" && (
              <div className="vopt">
                <span>
                  <Icon name="open-file" size={15} /> {t("Open when finished")}
                </span>
                <Switch checked={openChoice ?? opensByDefault(`${stem || "video"}.${ext}`, settings?.downloads)} onChange={setOpenChoice} label={t("Open when finished")} />
              </div>
            )}
            {exists && !section && (
              <div className="conflict">
                <Icon name="warning" size={16} className="text-warning" />
                <span>{t("A file with this name already exists.")}</span>
                <Segmented
                  size="sm"
                  label={t("When the file exists")}
                  value={conflict}
                  onChange={setConflict}
                  options={[
                    { value: "rename", label: t("Keep both") },
                    { value: "overwrite", label: t("Overwrite") },
                  ]}
                />
              </div>
            )}
            <button type="button" className="vmore" aria-expanded={more} onClick={() => setMore(!more)}>
              <Icon name={more ? "chevron-up" : "chevron-down"} size={14} /> {t("More options")}
            </button>
          </div>
        )}

        {probe && more && (
          <div className="vopts">
            {section && (
              <div className="vopt vopt--note">
                <Icon name="info" size={15} />
                <span>{t("A part is saved without subtitles, chapters and SponsorBlock — they follow the whole video’s timing.")}</span>
              </div>
            )}
            <div className={`vopt${section ? " is-off" : ""}`} inert={!!section}>
              <span>
                <Icon name="subtitle" size={15} /> {t("Subtitles")} {subLangs.length ? <em>({subLangs.slice(0, 6).join(", ")})</em> : null}
              </span>
              <div className="inline">
                {(subs || saveSubs) && <TextField value={langs} onChange={setLangs} label={t("Subtitle languages")} mono />}
                <Switch checked={subs} label={t("Embed subtitles")} onChange={setSubs} />
              </div>
            </div>
            <div className={`vopt${section ? " is-off" : ""}`} inert={!!section}>
              <span>
                <Icon name="file" size={15} /> {t("Subtitle files")}
              </span>
              <div className="inline">
                {saveSubs && <Segmented size="sm" label={t("Subtitle files")} value={subFormat} onChange={setSubFormat} options={[{ value: "srt", label: "SRT" }, { value: "original", label: t("Original") }]} />}
                <Switch checked={saveSubs} label={t("Save as files")} onChange={setSaveSubs} />
              </div>
            </div>
            {(subs || saveSubs) && !section && (probe.kind !== "video" || autoLangs.length > 0) && (
              <div className="vopt">
                <span>
                  <Icon name="subtitle" size={15} /> {t("Auto-generated subtitles")}
                </span>
                <div className="inline">
                  <Switch checked={autoSubs} label={t("Auto-generated subtitles")} onChange={setAutoSubs} />
                </div>
              </div>
            )}
            {(subs || saveSubs) && !section && probe.kind === "video" && noSubtitlesFor(splitLangs(langs), subLangs) && !(autoSubs && autoSubtitleFor(splitLangs(langs), autoLangs)) && (
              <div className="vopt vopt--note">
                <Icon name="info" size={15} />
                <span>
                  {autoSubtitleFor(splitLangs(langs), autoLangs)
                    ? t("This video has only auto-generated subtitles in {langs}. Turn on Auto-generated subtitles to get them.", { langs: splitLangs(langs).join(", ") })
                    : subLangs.length
                      ? t("This video has no subtitles in {langs}, only in {available}. Type one of them under Subtitles.", { langs: splitLangs(langs).join(", "), available: subLangs.join(", ") })
                      : t("This video has no subtitles.")}
                </span>
              </div>
            )}
            {subFile && (
              <div className="vopt">
                <span>
                  <Icon name="subtitle" size={15} /> {t("Only the subtitles")}
                </span>
                <div className="inline">
                  <Select
                    label={t("Only the subtitles")}
                    value={subFile.lang}
                    onChange={setSubLang}
                    options={subFiles.map((f) => ({ value: f.lang, label: f.auto ? `${languageName(f.lang)} · ${t("Automatic")}` : languageName(f.lang) }))}
                  />
                  <button type="button" className="btn btn--sm" disabled={busy} onClick={() => void onlySubtitles()}>
                    {t("Download")}
                  </button>
                </div>
              </div>
            )}
            <div className="vopt">
              <span>
                <Icon name="thumbnail" size={15} /> {t("Embed")}
              </span>
              <div className="inline">
                <Checkbox checked={thumb} onChange={setThumb}>
                  {t("Thumbnail")}
                </Checkbox>
                <Checkbox checked={meta} onChange={setMeta}>
                  {t("Metadata")}
                </Checkbox>
                <span className={section ? "is-off" : undefined} inert={!!section}>
                  <Checkbox checked={embedChapters} onChange={setEmbedChapters}>
                    {t("Chapters")}
                  </Checkbox>
                </span>
              </div>
            </div>
            <div className={`vopt${section ? " is-off" : ""}`} inert={!!section}>
              <span>SponsorBlock</span>
              <Segmented<Sponsor>
                size="sm"
                label="SponsorBlock"
                value={sponsor}
                onChange={setSponsor}
                options={[
                  { value: "off", label: t("Off") },
                  { value: "mark", label: t("Mark") },
                  { value: "remove", label: t("Remove") },
                ]}
              />
            </div>
          </div>
        )}

        {cap && cap.streams.length > 0 && <Streams streams={cap.streams} pageUrl={cap.pageUrl} title={title} />}
      </div>
      <footer className="dialog__footer">
        <button type="button" className="btn btn--ghost" onClick={cancel}>
          {t("Cancel")}
        </button>
        <span className="spacer" />
        <SecondaryDownloadButton
          disabled={!picked || busy}
          onStart={confirm}
          shortLater
          queueUnavailableReason={oneAtATime ? t("Turn off One at a time to choose a queue") : undefined}
        />
        <button type="button" className="btn btn--primary" disabled={!picked || busy || (probe?.kind === "playlist" && !entries.size)} onClick={() => confirm({ type: "now" })}>
          <Icon name="download" size={15} />
          {probe?.kind === "playlist"
            ? format === "audio"
              ? t("Download {number} as {format}", { number: entries.size, format: audioLabel })
              : t("Download {count} videos", { count: entries.size })
            : section
              ? format === "audio"
                ? t("Download {range} · {format}", { range: ltr(formatRange(section)), format: audioLabel })
                : t("Download {range} · {quality} {format}", { range: ltr(formatRange(section)), quality: quality(picked), format: containerName })
              : format === "audio"
                ? t("Download {format}", { format: audioLabel })
                : picked
                  ? t("Download {quality} {format}", { quality: quality(picked), format: containerName })
                  : t("Download")}
        </button>
      </footer>
    </WindowFrame>
  );
}

/** `1080p60` from `1080p60 · H.264`. */
const quality = (c: VideoChoice | undefined) => (c ? t(c.label).split(" · ")[0] : "");

function ChoiceRow({ c, on, onPick }: { c: VideoChoice; on: boolean; onPick: () => void }) {
  return (
    <button type="button" role="radio" aria-checked={on} className={`qopt${on ? " on" : ""}`} onClick={onPick}>
      <span className="radio" />
      <span className="lbl">
        {t(c.label)}
        {c.hdr && <span className="badge badge--accent">HDR</span>}
        <em>{t(c.subLabel)}</em>
      </span>
      <span className="sz tnum">{c.estSize && !c.subLabel.includes("~") ? `~${formatBytes(c.estSize)}` : ""}</span>
    </button>
  );
}

function Playlist({ entries, checked, onChange }: { entries: PlaylistEntry[]; checked: Set<string>; onChange: (s: Set<string>) => void }) {
  const all = entries.every((e) => checked.has(e.url));
  // The last row clicked: Shift+click takes everything from there (#537).
  const last = useRef<string | null>(null);
  return (
    <div className="plist">
      <div className="plist__head">
        <Checkbox checked={all} indeterminate={!all && checked.size > 0} onChange={(v) => onChange(new Set(v ? entries.map((e) => e.url) : []))}>
          {t("{count} of {total} selected", { count: checked.size, total: entries.length })}
        </Checkbox>
      </div>
      <div className="plist__rows">
        {entries.map((e, i) => {
          // The row and its checkbox both toggle (the checkbox stops its click from reaching the row).
          const toggle = (shift: boolean) => {
            onChange(toggleRange(entries.map((x) => x.url), checked, e.url, shift ? last.current : null));
            last.current = e.url;
          };
          return (
            <div key={e.url} className="plist__row" onClick={(ev) => toggle(ev.shiftKey)}>
              <Checkbox checked={checked.has(e.url)} label={t("Select {name}", { name: e.title ?? e.url })} onChange={(_, shift) => toggle(shift)} />
              <span className="tnum text-tertiary">{i + 1}</span>
              <span className="thumb" style={e.thumbnail ? { backgroundImage: `url("${e.thumbnail}")` } : undefined} />
              <span className="ellipsis">{e.title ?? e.url}</span>
              <span className="tnum text-tertiary">{formatClock(e.duration)}</span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

function Streams({ streams, pageUrl, title }: { streams: SniffedStream[]; pageUrl: string; title: string }) {
  return (
    <div className="streams">
      <div className="qsec">{t("Streams detected on the page")}</div>
      {streams.map((s) => (
        <div key={s.url} className="stream">
          <span className="badge">{s.kind.toUpperCase()}</span>
          <span className="ellipsis t-mono" title={s.url}>
            {s.label || s.url}
          </span>
          <span className="tnum text-tertiary">{formatBytes(s.size)}</span>
          <button
            type="button"
            className="btn btn--sm"
            onClick={async () => {
              const item = await attempt(api.addStream(s, pageUrl, title), t("Could not add the stream"));
              if (item) toast(t("Stream added"), { kind: "success", body: item.fileName });
            }}
          >
            {t("Download")}
          </button>
        </div>
      ))}
    </div>
  );
}
