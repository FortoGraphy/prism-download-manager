import { AnimatePresence, motion } from "motion/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Checkbox, Switch, TextArea, TextField } from "../components/Controls";
import { Modal } from "../components/Modal";
import { FileTile, ProgressBar } from "../components/Visuals";
import { WindowFrame } from "../components/WindowFrame";
import { Icon, type IconName } from "../design/icons";
import { api, inTauri, onAppEvent } from "../lib/api";
import { formatAgo, formatBytes, formatSpeed } from "../lib/format";
import { t } from "../lib/i18n";
import { openUrl } from "../lib/links";
import { fullPath } from "../lib/paths";
import { showInFolderLabel } from "../lib/platform";
import { fileVisual } from "../lib/present";
import {
  type HistoryEntry,
  type IncomingRequest,
  type PathInfo,
  type RouteChoice,
  type RouteStatus,
  type NetInterface,
  type SendDevice,
  type SendEvent,
  type SendItem,
  type SendStatus,
  type TextMessage,
  type Transfer,
  beamColor,
  deviceIcon,
  directionLabel,
  filesSummary,
  firstUrl,
  isActive,
  networkLabel,
  onSendEvent,
  pathName,
  selectedRoute,
  send,
  sendProblem,
  transferLine,
} from "../lib/send";
import { useApp } from "../lib/store";
import { attempt, toast } from "../lib/ui";
import { copyText, pickFolder, readClipboardText, win } from "../lib/win";
import "../styles/send.css";

/** What the window was opened with: files to send (from the list's menu, or dropped on Prism). */
export interface SendRoute {
  paths?: string[];
}

type Staged = PathInfo & { key: string };

/** Files and folders from the system's picker. */
async function choose(folder: boolean): Promise<string[]> {
  if (!inTauri) return folder ? ["C:\\Users\\you\\Pictures\\Trip"] : ["C:\\Users\\you\\Downloads\\report.pdf"];
  const { open } = await import("@tauri-apps/plugin-dialog");
  const r = await open({ multiple: true, directory: folder });
  return Array.isArray(r) ? r : typeof r === "string" ? [r] : [];
}

/**
 * Prism Send: files, folders and text to devices on the same network (phones too), and from
 * them. Listens only while this window is open.
 */
export default function SendWindow({ route }: { route: SendRoute }) {
  const wakeRoutes = useRef<(id?: string) => void>(() => {});
  const [status, setStatus] = useState<SendStatus | null>(null);
  const [devices, setDevices] = useState<SendDevice[]>([]);
  const [transfers, setTransfers] = useState<Transfer[]>([]);
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [request, setRequest] = useState<IncomingRequest | null>(null);
  const [requestHidden, setRequestHidden] = useState(false);
  const [messages, setMessages] = useState<TextMessage[]>([]);
  const [pinAsk, setPinAsk] = useState<{ transferId: string; device: string; wrong: boolean } | null>(null);
  const [folder, setFolder] = useState("");
  const [startError, setStartError] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [staged, setStaged] = useState<Staged[]>([]);
  const [mode, setMode] = useState<"files" | "text">("files");
  const [text, setText] = useState("");
  const [over, setOver] = useState(false);
  const [picking, setPicking] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [closing, setClosing] = useState(false);
  const [sending, setSending] = useState(false);

  const applySnapshot = useCallback((s: Awaited<ReturnType<typeof send.start>>) => {
    setStatus(s.status);
    setDevices(s.devices);
    setTransfers(s.transfers);
    setHistory(s.history);
    setFolder(s.folder);
    if (s.request) setRequest(s.request);
  }, []);

  // Start listening when the window opens; the app stops it when the window goes away.
  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void onSendEvent((e: SendEvent) => {
      switch (e.type) {
        case "status":
          setStatus(e.payload);
          break;
        case "routeChanged":
          wakeRoutes.current(e.payload);
          break;
        case "devices":
          setDevices(e.payload);
          break;
        case "transfer":
          setTransfers((list) => {
            const i = list.findIndex((x) => x.id === e.payload.id);
            if (i < 0) return [...list, e.payload];
            const next = list.slice();
            next[i] = e.payload;
            return next;
          });
          if (e.payload.state === "needPin") break;
          setPinAsk((p) => (p && p.transferId === e.payload.id && e.payload.state !== "needPin" ? null : p));
          break;
        case "history":
          setHistory(e.payload);
          break;
        case "request":
          setRequest(e.payload);
          setRequestHidden(false);
          break;
        case "requestClosed":
          setRequest((r) => {
            if (r && r.id === e.payload.id && e.payload.reason === "cancelled") toast(t("{device} withdrew the request.", { device: r.device.alias }));
            if (r && r.id === e.payload.id && e.payload.reason === "timeout") toast(t("The request from {device} expired.", { device: r.device.alias }));
            return r && r.id === e.payload.id ? null : r;
          });
          break;
        case "message":
          setMessages((m) => [e.payload, ...m].slice(0, 20));
          break;
        case "needPin":
          setPinAsk(e.payload);
          break;
        case "received":
          break;
      }
    }).then((u) => (gone ? u() : (off = u)));
    void send.start().then(
      (s) => (s ? applySnapshot(s) : setStartError("notRunning")),
      (err) => setStartError(String(err)),
    );
    return () => {
      gone = true;
      off?.();
    };
  }, [applySnapshot]);

  // Files from the route, and from later requests while the window is open.
  const stage = useCallback(async (paths: string[]) => {
    const fresh = [...new Set(paths)];
    if (!fresh.length) return;
    setMode("files");
    const infos = await attempt(send.inspect(fresh), t("Could not read the files"));
    if (!infos) return;
    setStaged((s) => {
      const have = new Set(s.map((x) => x.path));
      return [...s, ...infos.filter((i) => !have.has(i.path)).map((i) => ({ ...i, key: i.path }))];
    });
  }, []);

  useEffect(() => {
    if (route.paths?.length) void stage(route.paths);
    let off: (() => void) | undefined;
    let gone = false;
    void onAppEvent<SendRoute>("send-request", (r) => {
      if (r.paths?.length) void stage(r.paths);
    }).then((u) => (gone ? u() : (off = u)));
    return () => {
      gone = true;
      off?.();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Files dropped on the window (Tauri hands over their paths).
  useEffect(() => {
    if (!inTauri) return;
    let off: (() => void) | undefined;
    let gone = false;
    void import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
      getCurrentWebview()
        .onDragDropEvent((e) => {
          const p = e.payload;
          if (p.type === "enter" || p.type === "over") setOver(true);
          else if (p.type === "leave") setOver(false);
          else if (p.type === "drop") {
            setOver(false);
            if (p.paths.length) void stage(p.paths);
          }
        })
        .then((u) => (gone ? u() : (off = u))),
    );
    return () => {
      gone = true;
      off?.();
    };
  }, [stage]);

  // A device that left can't stay picked; the only device is picked by itself.
  useEffect(() => {
    setSelected((sel) => {
      const ids = new Set(devices.map((d) => d.id));
      const kept = new Set([...sel].filter((id) => ids.has(id)));
      if (!kept.size && devices.length === 1) kept.add(devices[0].id);
      return kept.size === sel.size && [...kept].every((id) => sel.has(id)) ? sel : kept;
    });
  }, [devices]);

  const active = transfers.filter((x) => isActive(x.state));
  const ownColor = status ? beamColor(status.alias, status.presets) : "var(--accent)";
  const network = status?.interfaces[0];
  const items: SendItem[] = mode === "text" ? (text.trim() ? [{ kind: "text", value: text }] : []) : staged.filter((s) => !s.missing).map((s) => ({ kind: "path", value: s.path }));
  const targets = devices.filter((d) => selected.has(d.id));
  const [choices, setChoices] = useState<Map<string, RouteChoice>>(new Map());
  const hasCable = !!status?.interfaces.some((i) => i.kind === "wired" && i.ip.startsWith("169.254."));
  // Poll only the selected Prism peers when there is a cable or a pinned choice.
  // A new destination or adapter invalidates the previous check immediately.
  const checkKey = JSON.stringify([
    targets.filter((d) => d.prism && (hasCable || choices.has(d.id) || d.ip.startsWith("169.254."))).map((d) => [d.id, d.ip, d.verified]),
    status?.interfaces,
  ]);
  const [checked, setChecked] = useState<{ key: string; paths: Map<string, RouteStatus> }>();
  useEffect(() => {
    if (!status?.running) return;
    const [peers]: [[string, string, boolean][]] = JSON.parse(checkKey);
    if (!peers.length) return;
    let stopped = false;
    const paths = new Map<string, RouteStatus>();
    const timers = new Map<string, number>();
    const busy = new Set<string>();
    const again = new Set<string>();
    const check = async (id: string) => {
      if (stopped) return;
      if (busy.has(id)) {
        again.add(id);
        return;
      }
      window.clearTimeout(timers.get(id));
      busy.add(id);
      const result = await send.checkRoute(id).catch(() => undefined);
      if (stopped) return;
      busy.delete(id);
      if (result) paths.set(id, result);
      else paths.delete(id);
      // Publish each peer independently. A silent device must not delay other cards.
      setChecked({ key: checkKey, paths: new Map(paths) });
      const waiting = !result || (hasCable && (!result.ethernet || !result.incoming));
      const delay = again.delete(id) ? 60 : waiting ? 650 : 2500;
      timers.set(id, window.setTimeout(() => void check(id), delay));
    };
    const refresh = (id?: string) => {
      for (const [peer] of peers) if (!id || id === peer) void check(peer);
    };
    const focus = () => refresh();
    wakeRoutes.current = refresh;
    window.addEventListener("focus", focus);
    refresh();
    return () => {
      stopped = true;
      wakeRoutes.current = () => {};
      window.removeEventListener("focus", focus);
      timers.forEach((timer) => window.clearTimeout(timer));
    };
  }, [checkKey, hasCable, status?.running]);
  const links = new Map<string, PeerLink>();
  for (const d of targets) {
    if (!d.prism || (!hasCable && !choices.has(d.id) && !d.ip.startsWith("169.254."))) continue;
    const paths = checked?.key === checkKey ? checked.paths.get(d.id) : undefined;
    const choice = paths ? selectedRoute(paths, choices.get(d.id)) : choices.get(d.id);
    links.set(d.id, { paths, choice });
  }
  const endpoints = targets.map((d) => {
    const link = links.get(d.id);
    if (!link) return d.prism ? d.ip : "";
    return link.choice && link.paths?.[link.choice];
  });
  const canSend = !!status?.running && items.length > 0 && targets.length > 0 && !sending && endpoints.every((ip) => ip != null);
  const stagedTotal = staged.reduce((s, x) => s + x.size, 0);
  const stagedFiles = staged.reduce((s, x) => s + x.files, 0);

  const doSend = async () => {
    if (!canSend) return;
    setSending(true);
    const ids = await attempt(send.items(targets.map((d) => d.id), items, links.size ? endpoints.map((ip) => ip ?? "") : undefined), t("Could not send"));
    setSending(false);
    if (ids) {
      if (mode === "text") setText("");
      else setStaged([]);
    }
  };

  const close = () => (active.length ? setClosing(true) : void win.close());

  const sendLabel =
    targets.length === 0
      ? t("Pick a device")
      : targets.length === 1
        ? t("Send to {device}", { device: targets[0].alias })
        : t("Send to {count} devices", { count: targets.length });

  return (
    <WindowFrame
      kind="send"
      title={
        <span className="sendwin__title">
          {t("Prism Send")}
          <span className="badge badge--accent sendwin__beta" data-tip={t("Prism Send is new. Some things may not work yet.")}>
            {t("Beta")}
          </span>
        </span>
      }
      icon={<Icon name="send" size={17} className="text-accent" />}
      className="sendwin"
      minimizable
      onClose={close}
    >
      <div
        className={`wbody send${over ? " is-over" : ""}`}
        onDragOver={(e) => {
          if (inTauri) return;
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => !inTauri && setOver(false)}
        onDrop={(e) => {
          if (inTauri) return;
          e.preventDefault();
          setOver(false);
          void stage(Array.from(e.dataTransfer.files).map((f) => `C:\\Users\\you\\Downloads\\${f.name}`));
        }}
      >
        <aside className="send__side">
          <ThisDevice status={status} color={ownColor} network={network} startError={startError} onSettings={() => setSettingsOpen(true)} onRenamed={applySnapshot} />
          <Devices
            links={links}
            choose={(id, path) => setChoices((prev) => new Map(prev).set(id, path))}
            status={status}
            devices={devices}
            selected={selected}
            onToggle={(id) =>
              setSelected((s) => {
                const n = new Set(s);
                if (n.has(id)) n.delete(id);
                else n.add(id);
                return n;
              })
            }
          />
        </aside>

        <main className="send__main">
          {request && requestHidden && (
            <section className="smsg sreq-banner" aria-label={t("{device} wants to send you files", { device: request.device.alias })}>
              <div className="smsg__head">
                <Icon name="arrow-down" size={15} className="text-accent" />
                <b className="ellipsis">{t("{device} wants to send you files", { device: request.device.alias })}</b>
                <span className="spacer" />
                <button type="button" className="btn btn--sm btn--primary" onClick={() => setRequestHidden(false)}>
                  {t("Show")}
                </button>
              </div>
            </section>
          )}
          <AnimatePresence initial={false}>
            {messages.map((m) => (
              <MessageCard key={m.id} message={m} onDismiss={() => setMessages((list) => list.filter((x) => x.id !== m.id))} />
            ))}
          </AnimatePresence>

          <section className="send__compose" aria-label={t("What to send")}>
            <div className="send__modes" role="tablist" aria-label={t("What to send")}>
              <button type="button" role="tab" aria-selected={mode === "files"} className={mode === "files" ? "on" : ""} onClick={() => setMode("files")}>
                <Icon name="file" size={14} /> {t("Files")}
              </button>
              <button type="button" role="tab" aria-selected={mode === "text"} className={mode === "text" ? "on" : ""} onClick={() => setMode("text")}>
                <Icon name="message" size={14} /> {t("Text")}
              </button>
            </div>

            {mode === "files" ? (
              staged.length === 0 ? (
                <div className={`send__drop${over ? " is-over" : ""}`}>
                  <span className="send__drop-beam" aria-hidden />
                  <span className="send__drop-icon">
                    <Icon name="send" size={24} />
                  </span>
                  <b>{t("Drop files or folders here")}</b>
                  <span className="t-small text-tertiary">{t("Or pick them:")}</span>
                  <div className="send__pick">
                    <button type="button" className="btn btn--sm" onClick={() => void choose(false).then(stage)}>
                      <Icon name="file" size={14} /> {t("Files…")}
                    </button>
                    <button type="button" className="btn btn--sm" onClick={() => void choose(true).then(stage)}>
                      <Icon name="folder" size={14} /> {t("Folder…")}
                    </button>
                    <button type="button" className="btn btn--sm" onClick={() => setPicking(true)}>
                      <Icon name="download" size={14} /> {t("From downloads…")}
                    </button>
                  </div>
                </div>
              ) : (
                <div className={`send__staged${over ? " is-over" : ""}`} role="list" aria-label={t("Files to send")}>
                  {staged.map((s) => {
                    const v = fileVisual({ fileName: s.name, kind: "http", category: "" });
                    return (
                      <div key={s.key} role="listitem" className="sfile" title={s.path}>
                        <span className="file-tile" style={{ ["--tint" as string]: `var(${s.folder ? "--type-archive" : v.tint})`, width: 30, height: 30, borderRadius: 9 }}>
                          <Icon name={s.folder ? "folder" : v.icon} size={16} />
                        </span>
                        <div className="sfile__txt">
                          <b className="ellipsis">{s.name}</b>
                          {s.missing ? (
                            <small className="text-danger">{t("Not there any more")}</small>
                          ) : (
                            <small className="tnum">{s.folder ? filesSummary(s.files, s.size) : formatBytes(s.size)}</small>
                          )}
                        </div>
                        <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={t("Remove {name}", { name: s.name })} data-tip={t("Remove")} onClick={() => setStaged((list) => list.filter((x) => x.key !== s.key))}>
                          <Icon name="close" size={13} />
                        </button>
                      </div>
                    );
                  })}
                  <div className="send__more">
                    <button type="button" className="btn btn--ghost btn--sm" onClick={() => void choose(false).then(stage)}>
                      <Icon name="plus" size={14} /> {t("Files…")}
                    </button>
                    <button type="button" className="btn btn--ghost btn--sm" onClick={() => void choose(true).then(stage)}>
                      <Icon name="folder" size={14} /> {t("Folder…")}
                    </button>
                    <button type="button" className="btn btn--ghost btn--sm" onClick={() => setPicking(true)}>
                      <Icon name="download" size={14} /> {t("From downloads…")}
                    </button>
                    <span className="spacer" />
                    <span className="t-small text-tertiary tnum">{filesSummary(stagedFiles, stagedTotal)}</span>
                    <button type="button" className="btn btn--ghost btn--sm" onClick={() => setStaged([])}>
                      {t("Clear")}
                    </button>
                  </div>
                </div>
              )
            ) : (
              <div className="send__text">
                <TextArea value={text} onChange={setText} label={t("Text to send")} placeholder={t("A note, a link, a code… it shows up on the other device.")} rows={5} />
                <div className="send__more">
                  <button
                    type="button"
                    className="btn btn--ghost btn--sm"
                    onClick={() =>
                      void readClipboardText().then((c) => {
                        if (c) setText((x) => (x ? `${x}\n${c}` : c));
                      })
                    }
                  >
                    <Icon name="clipboard" size={14} /> {t("Paste")}
                  </button>
                  <span className="spacer" />
                  <span className="t-small text-tertiary tnum">{t("{count} characters", { count: [...text].length })}</span>
                </div>
              </div>
            )}

            <div className="send__go">
              <span className="send__tagline">{t("Send faster with Prism")}</span>
              <span className="spacer" />
              <button type="button" className="btn btn--primary send__button" disabled={!canSend} onClick={() => void doSend()}>
                <Icon name="send" size={15} /> {sendLabel}
              </button>
            </div>
          </section>

          <Activity networks={status?.interfaces ?? []} transfers={transfers} history={history} folder={folder} onClear={() => void attempt(send.clearHistory(), t("Could not clear the history"))} onForget={(id) => setTransfers((l) => l.filter((x) => x.id !== id))} />
        </main>
      </div>

      <footer className="dialog__footer send__footer">
        <Icon name="info" size={14} className="text-tertiary" />
        <span className="t-small text-tertiary">{t("Devices find each other on the same Wi‑Fi or network. Prism receives only while this window is open.")}</span>
        <span className="spacer" />
        <button type="button" className="btn btn--ghost" onClick={close}>
          {t("Close")}
        </button>
      </footer>

      {request && !requestHidden && <RequestDialog request={request} onDone={() => setRequest(null)} onHide={() => setRequestHidden(true)} />}
      {pinAsk && <PinDialog ask={pinAsk} onDone={() => setPinAsk(null)} />}
      <DownloadsPicker open={picking} onClose={() => setPicking(false)} onPick={(paths) => void stage(paths)} />
      {status && <SettingsDialog open={settingsOpen} status={status} folder={folder} devices={devices} onClose={() => setSettingsOpen(false)} onChanged={applySnapshot} />}
      <Modal
        open={closing}
        onClose={() => setClosing(false)}
        title={t("Stop the transfers?")}
        width={420}
        footer={
          <>
            <span className="spacer" />
            <button type="button" className="btn btn--ghost" onClick={() => setClosing(false)}>
              {t("Keep open")}
            </button>
            <button type="button" className="btn btn--danger" onClick={() => void win.close()}>
              {t("Close and stop")}
            </button>
          </>
        }
      >
        <p className="send__modal-text">{t("Files are still on their way. Closing Prism Send stops them.")}</p>
      </Modal>
    </WindowFrame>
  );
}

// ---- this device ------------------------------------------------------------------------------

function ThisDevice({
  status,
  color,
  network,
  startError,
  onSettings,
  onRenamed,
}: {
  status: SendStatus | null;
  color: string;
  network: SendStatus["interfaces"][number] | undefined;
  startError: string | null;
  onSettings: () => void;
  onRenamed: (s: Awaited<ReturnType<typeof send.start>>) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);

  const save = async (alias: string) => {
    try {
      onRenamed(await send.update({ alias }));
      setEditing(false);
      setError(null);
    } catch (e) {
      setError(sendProblem(String(e)));
    }
  };

  const problem = startError ?? status?.problem ?? null;
  const ready = !!status?.running && !problem;
  return (
    <section className="sdev-me" style={{ ["--beam" as string]: color }} aria-label={t("This device")}>
      <div className="sdev-me__head">
        <span className="sdev-me__orb" aria-hidden>
          <Icon name="monitor" size={18} />
        </span>
        <div className="sdev-me__name">
          <span className="sdev-me__caption">{t("This device")}</span>
          <b className="ellipsis" title={status?.alias}>
            {status?.alias ?? "…"}
          </b>
        </div>
        <button
          type="button"
          className="btn btn--icon btn--ghost btn--sm"
          aria-label={t("Rename this device")}
          data-tip={t("Rename")}
          onClick={() => {
            setName(status?.alias ?? "");
            setEditing((v) => !v);
            setError(null);
          }}
        >
          <Icon name="rename" size={14} />
        </button>
        <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={t("Prism Send settings")} data-tip={t("Settings")} onClick={onSettings}>
          <Icon name="settings" size={14} />
        </button>
      </div>

      <AnimatePresence initial={false}>
        {editing && status && (
          <motion.div className="sdev-me__edit" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} transition={{ duration: 0.2 }}>
            <TextField value={name} onChange={setName} label={t("Device name")} autoFocus onEnter={() => void save(name)} invalid={!!error} />
            <div className="sdev-me__presets" role="list" aria-label={t("Ready-made names")}>
              {status.presets.map((p) => (
                <button key={p.name} type="button" role="listitem" className={`spreset${p.name === status.alias ? " on" : ""}`} style={{ ["--c" as string]: p.color }} onClick={() => void save(p.name)}>
                  <span className="spreset__dot" />
                  {p.name}
                </button>
              ))}
            </div>
            {error && <small className="text-danger">{error}</small>}
            <div className="sdev-me__edit-actions">
              <span className="t-small text-tertiary">{t("Others see this name.")}</span>
              <span className="spacer" />
              <button type="button" className="btn btn--ghost btn--sm" onClick={() => setEditing(false)}>
                {t("Cancel")}
              </button>
              <button type="button" className="btn btn--sm btn--primary" disabled={!name.trim()} onClick={() => void save(name)}>
                {t("Save")}
              </button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      <div className={`sdev-me__state${ready ? " is-ready" : problem ? " is-problem" : ""}`} role="status">
        <span className={`status-dot${ready ? " status-dot--live" : ""}`} />
        {!status && !startError ? (
          <span>{t("Starting…")}</span>
        ) : problem ? (
          <span>{sendProblem(problem)}</span>
        ) : (
          <span className="ellipsis">{t("Ready to receive · {network}", { network: status?.loopback ? "127.0.0.1" : networkLabel(network) })}</span>
        )}
      </div>
      {ready && status && !status.multicast && !status.loopback && <p className="sdev-me__note">{t("This network hides devices from each other, so Prism looks for them address by address. That takes a few seconds.")}</p>}
      {ready && status?.otherPort && !status.loopback && <p className="sdev-me__note">{t("Another app uses Prism Send’s usual port, so this one uses port {port}.", { port: status.port })}</p>}
      {ready && status?.pin && (
        <p className="sdev-me__note">
          <Icon name="lock-closed" size={12} /> {t("Senders need your PIN.")}
        </p>
      )}
    </section>
  );
}

// ---- devices nearby ---------------------------------------------------------------------------

type PeerLink = { paths?: RouteStatus; choice?: RouteChoice };

function RoutePicker({ device, link, networks, choose }: {
  device: SendDevice;
  link: PeerLink;
  networks: NetInterface[];
  choose: (route: RouteChoice) => void;
}) {
  const { paths, choice } = link;
  const cables = networks.filter((i) => i.kind === "wired" && i.ip.startsWith("169.254."));
  const rate = cables.length === 1 ? cables[0].linkMbps : undefined;
  const other = paths?.network ?? paths?.incomingNetwork;
  const label = other ? pathName(other, networks) : networks.some((i) => i.kind === "wifi") ? t("Wi‑Fi") : t("Network");
  return (
    <div role="group" aria-label={t("Send to {device}", { device: device.alias })} className="sdevice-routes">
      {(["ethernet", "network"] as const).map((kind) => {
        const direct = kind === "ethernet";
        const incoming = direct ? !!paths?.incoming : !!paths?.incomingNetwork;
        const outgoing = !!paths?.[kind];
        return (
          <button key={kind} type="button" aria-pressed={choice === kind} onClick={() => choose(kind)}
            data-tip={paths?.[kind] ?? undefined} data-connected={outgoing || incoming}>
            <b><i aria-hidden />{direct ? "Ethernet" : label}</b>
            <small>{paths ? directionLabel(outgoing, incoming) : t("Checking…")}</small>
            {direct && rate && (incoming || outgoing) ? <small className="tnum">{rate} Mbps</small> : null}
          </button>
        );
      })}
    </div>
  );
}

function Devices({ status, devices, selected, onToggle, links, choose }: {
  status: SendStatus | null;
  devices: SendDevice[];
  selected: Set<string>;
  onToggle: (id: string) => void;
  links: Map<string, PeerLink>;
  choose: (id: string, path: RouteChoice) => void;
}) {
  const [adding, setAdding] = useState(false);
  const [address, setAddress] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const add = async () => {
    if (!address.trim()) return;
    setBusy(true);
    setError(null);
    try {
      const d = await send.addDevice(address.trim());
      setAddress("");
      setAdding(false);
      if (!selected.has(d.id)) onToggle(d.id);
    } catch (e) {
      setError(sendProblem(String(e), address.trim()));
    }
    setBusy(false);
  };

  const running = !!status?.running;
  return (
    <section className="sdevs" aria-label={t("Devices nearby")}>
      <div className="sdevs__head">
        <span className="field__label">{t("Devices nearby")}</span>
        <span className="spacer" />
        <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={t("Add a device by its address")} data-tip={t("Add by address")} disabled={!running} onClick={() => setAdding((v) => !v)}>
          <Icon name="plus" size={14} />
        </button>
        <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={t("Look again")} data-tip={t("Look again")} disabled={!running} onClick={() => void send.refresh()}>
          <Icon name="retry" size={14} className={status?.scanning ? "anim-spin" : undefined} />
        </button>
      </div>

      {adding && (
        <div className="sdevs__add">
          <TextField value={address} onChange={setAddress} label={t("Address")} placeholder="192.168.1.20" mono autoFocus onEnter={() => void add()} invalid={!!error} />
          <button type="button" className="btn btn--sm" disabled={busy || !address.trim()} onClick={() => void add()}>
            {busy ? <Icon name="retry" size={13} className="anim-spin" /> : t("Add")}
          </button>
          {error ? <small className="text-danger">{error}</small> : <small className="text-tertiary">{t("The other device shows its address in its app.")}</small>}
        </div>
      )}

      <div className="sdevs__list" role="listbox" aria-multiselectable aria-label={t("Devices nearby")}>
        {devices.map((d) => {
          const link = links.get(d.id);
          const ip = link?.choice && link.paths?.[link.choice];
          const row = <DeviceRow key={d.id} device={d} ip={ip || undefined} presets={status?.presets ?? []} selected={selected.has(d.id)} onToggle={() => onToggle(d.id)} />;
          return link ? (
            <div key={d.id} className="sdevice-pair">
              {row}
              <RoutePicker device={d} networks={status?.interfaces ?? []} link={link} choose={(path) => choose(d.id, path)} />
            </div>
          ) : row;
        })}
        {running && devices.length === 0 && (
          <div className="sdevs__empty">
            <span className="sradar" aria-hidden>
              <span />
              <span />
              <span />
            </span>
            <b>{t("Looking for devices…")}</b>
            <span className="t-small text-tertiary">{t("Open Prism Send on the other computer. Phones can use the free LocalSend app. Both need the same Wi‑Fi.")}</span>
          </div>
        )}
      </div>
    </section>
  );
}

function DeviceRow({ device: d, ip, presets, selected, onToggle }: { device: SendDevice; ip?: string; presets: { name: string; color: string }[]; selected: boolean; onToggle: () => void }) {
  const canRemember = d.verified && !d.id.includes(":");
  return (
    <div
      role="option"
      aria-selected={selected}
      tabIndex={0}
      className={`sdevice${selected ? " on" : ""}`}
      style={{ ["--beam" as string]: beamColor(d.alias, presets) }}
      onClick={onToggle}
      onKeyDown={(e) => {
        if (e.key === " " || e.key === "Enter") {
          e.preventDefault();
          onToggle();
        }
      }}
    >
      <span className="sdevice__icon">
        <Icon name={deviceIcon(d.deviceType)} size={17} />
      </span>
      <div className="sdevice__txt">
        <b className="ellipsis">{d.alias}</b>
        <small className="ellipsis">
          {d.prism ? "Prism" : (d.model ?? t("Device"))} · {ip ?? d.ip}
        </small>
      </div>
      <span className="sdevice__end">
        {d.prism && (
          <span className="sdevice__fast" data-tip={t("Prism: big files go over several connections")}>
            <Icon name="bolt" size={12} />
          </span>
        )}
        {canRemember && (
          <button
            type="button"
            className={`btn btn--icon btn--ghost btn--sm sdevice__star${d.favourite ? " on" : ""}`}
            aria-pressed={d.favourite}
            aria-label={d.favourite ? t("Stop accepting {device}’s files without asking", { device: d.alias }) : t("Accept {device}’s files without asking", { device: d.alias })}
            data-tip={d.favourite ? t("Files come in without asking") : t("Accept files without asking")}
            onClick={(e) => {
              e.stopPropagation();
              void attempt(send.setFavourite(d.fingerprint, d.alias, !d.favourite), t("Could not change the device"));
            }}
          >
            <Icon name="star" size={13} />
          </button>
        )}
        {d.manual && (
          <button
            type="button"
            className="btn btn--icon btn--ghost btn--sm"
            aria-label={t("Remove {name}", { name: d.alias })}
            data-tip={t("Remove")}
            onClick={(e) => {
              e.stopPropagation();
              void send.removeDevice(d.id);
            }}
          >
            <Icon name="close" size={12} />
          </button>
        )}
        <span className="sdevice__check" aria-hidden>
          {selected && <Icon name="check" size={12} strokeWidth={2.5} />}
        </span>
      </span>
    </div>
  );
}

// ---- messages ---------------------------------------------------------------------------------

function MessageCard({ message: m, onDismiss }: { message: TextMessage; onDismiss: () => void }) {
  const url = firstUrl(m.text);
  return (
    <motion.section className="smsg" aria-label={t("Text from {device}", { device: m.device.alias })} initial={{ opacity: 0, y: -6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, height: 0, marginBottom: -10 }}>
      <div className="smsg__head">
        <Icon name="message" size={15} className="text-accent" />
        <b>{t("Text from {device}", { device: m.device.alias })}</b>
        <span className="t-small text-tertiary">{formatAgo(m.at)}</span>
        <span className="spacer" />
        <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={t("Dismiss")} data-tip={t("Dismiss")} onClick={onDismiss}>
          <Icon name="close" size={13} />
        </button>
      </div>
      <p className="smsg__text selectable">{m.text}</p>
      <div className="smsg__actions">
        <button
          type="button"
          className="btn btn--sm"
          onClick={() =>
            void copyText(m.text).then((ok) => {
              if (ok) toast(t("Copied"), { ms: 1500 });
            })
          }
        >
          <Icon name="copy" size={14} /> {t("Copy")}
        </button>
        {url && (
          <>
            <button type="button" className="btn btn--sm" onClick={() => void attempt(openUrl(url), t("Could not open the link"))}>
              <Icon name="external" size={14} /> {t("Open link")}
            </button>
            <button
              type="button"
              className="btn btn--sm"
              onClick={() =>
                void attempt(api.addUrl({ url }), t("Could not add the address")).then((r) => {
                  if (r !== undefined) toast(t("Added to downloads"), { ms: 1800 });
                })
              }
            >
              <Icon name="download" size={14} /> {t("Download with Prism")}
            </button>
          </>
        )}
      </div>
    </motion.section>
  );
}

// ---- transfers and history ----------------------------------------------------------------------

function Activity({ networks, transfers, history, folder, onClear, onForget }: { networks: NetInterface[]; transfers: Transfer[]; history: HistoryEntry[]; folder: string; onClear: () => void; onForget: (id: string) => void }) {
  const live = [...transfers].sort((a, b) => b.startedAt - a.startedAt);
  const shownIds = new Set(live.map((x) => x.id));
  const older = history.filter((h) => !shownIds.has(h.id));
  return (
    <section className="sact" aria-label={t("Recent")}>
      <div className="tsec__head">
        <span className="field__label">{t("Recent")}</span>
        <span className="spacer" />
        {folder && (
          <button type="button" className="btn btn--ghost btn--sm" onClick={() => void attempt(api.revealPath(folder), t("Could not open the folder"))}>
            <Icon name="folder-open" size={14} /> {t("Received files")}
          </button>
        )}
        {older.length > 0 && (
          <button type="button" className="btn btn--ghost btn--sm" onClick={onClear}>
            {t("Clear history")}
          </button>
        )}
      </div>
      <div className="sact__list">
        {live.map((tr) => (
          <TransferRow networks={networks} key={tr.id} tr={tr} onForget={() => onForget(tr.id)} />
        ))}
        {older.map((h) => (
          <HistoryRow key={h.id} h={h} />
        ))}
        {!live.length && !older.length && <p className="sact__empty t-small text-tertiary">{t("What you send and receive shows up here.")}</p>}
      </div>
    </section>
  );
}

function stateIcon(tr: Transfer): IconName {
  switch (tr.state) {
    case "done":
      return "status-completed";
    case "partial":
      return "warning";
    case "failed":
    case "declined":
    case "busy":
      return "status-error";
    case "cancelled":
      return "x-circle";
    case "needPin":
      return "lock-closed";
    default:
      return tr.direction === "out" ? "arrow-up" : "arrow-down";
  }
}

function TransferRow({ networks, tr, onForget }: { networks: NetInterface[]; tr: Transfer; onForget: () => void }) {
  const running = isActive(tr.state);
  const first = tr.files[0];
  const title = tr.text != null ? t("Text") : tr.fileCount === 1 && first ? first.name : t("{count} files", { count: tr.fileCount });
  const savedFile = tr.direction === "in" && tr.fileCount === 1 ? first?.path : null;
  const tone = tr.state === "done" ? "done" : running ? "running" : tr.state === "cancelled" ? "cancelled" : "failed";
  return (
    <div className="strans" data-state={tone}>
      <Icon name={stateIcon(tr)} size={16} className="strans__icon" />
      <div className="strans__txt">
        <b className="ellipsis">
          <span className="strans__dir">{tr.direction === "out" ? t("To {device}", { device: tr.device.alias }) : t("From {device}", { device: tr.device.alias })}</span>
          {title}
        </b>
        {running && <ProgressBar value={tr.state === "sending" && tr.total > 0 ? tr.done / tr.total : null} state={tr.state === "sending" ? "active" : "queued"} size="thin" label={title} />}
        <small className={`ellipsis${tone === "failed" ? " text-danger" : ""}`}>
          {running && tr.peerIp && <strong data-tip={tr.peerIp}>{pathName(tr.peerIp, networks)} · </strong>}
          {transferLine(tr)}
          {tr.state === "sending" && tr.speed > 0 && <span className="tnum"> · {formatSpeed(tr.speed)}</span>}
          {tr.fast && tr.state === "sending" && <span className="strans__fast"> · {t("several connections")}</span>}
        </small>
      </div>
      <div className="tjob__actions">
        {running && (
          <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={t("Stop")} data-tip={t("Stop")} onClick={() => void send.cancel(tr.id)}>
            <Icon name="close" size={13} />
          </button>
        )}
        {tr.state === "done" && savedFile && (
          <button type="button" className="btn btn--sm" onClick={() => void attempt(api.openFile(savedFile), t("Could not open the file"))}>
            {t("Open")}
          </button>
        )}
        {(tr.state === "done" || tr.state === "partial") && tr.direction === "in" && (savedFile || tr.folder) && (
          <button type="button" className="btn btn--icon btn--sm" aria-label={showInFolderLabel()} data-tip={showInFolderLabel()} onClick={() => void attempt(api.revealPath((savedFile ?? tr.folder)!), t("Could not open the folder"))}>
            <Icon name="folder-open" size={14} />
          </button>
        )}
        {!running && tr.state !== "done" && (
          <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={t("Dismiss")} data-tip={t("Dismiss")} onClick={onForget}>
            <Icon name="close" size={12} />
          </button>
        )}
      </div>
    </div>
  );
}

function HistoryRow({ h }: { h: HistoryEntry }) {
  const title = h.text != null ? h.text : h.fileCount === 1 ? (h.names[0] ?? "") : t("{count} files", { count: h.fileCount });
  return (
    <div className="strans is-past" data-state={h.ok ? "done" : "failed"}>
      <Icon name={h.direction === "out" ? "arrow-up" : "arrow-down"} size={16} className="strans__icon" />
      <div className="strans__txt">
        <b className="ellipsis">
          <span className="strans__dir">{h.direction === "out" ? t("To {device}", { device: h.device }) : t("From {device}", { device: h.device })}</span>
          {title}
        </b>
        <small className="ellipsis">
          {formatAgo(h.at)}
          {h.text == null && ` · ${formatBytes(h.total)}`}
        </small>
      </div>
      <div className="tjob__actions">
        {h.text != null ? (
          <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={t("Copy")} data-tip={t("Copy")} onClick={() => void copyText(h.text ?? "")}>
            <Icon name="copy" size={13} />
          </button>
        ) : (
          h.direction === "in" &&
          (h.paths[0] || h.folder) && (
            <button type="button" className="btn btn--icon btn--ghost btn--sm" aria-label={showInFolderLabel()} data-tip={showInFolderLabel()} onClick={() => void attempt(api.revealPath((h.paths.length === 1 ? h.paths[0] : h.folder)!), t("Could not open the folder"))}>
              <Icon name="folder-open" size={13} />
            </button>
          )
        )}
      </div>
    </div>
  );
}

// ---- dialogs ------------------------------------------------------------------------------------

function RequestDialog({ request: r, onDone, onHide }: { request: IncomingRequest; onDone: () => void; onHide: () => void }) {
  const [chosen, setChosen] = useState<Set<string>>(() => new Set(r.files.map((f) => f.id)));
  const [remember, setRemember] = useState(false);
  const total = r.files.filter((f) => chosen.has(f.id)).reduce((s, f) => s + f.size, 0);
  const all = chosen.size === r.files.length && r.fileCount === r.files.length;
  const tooBig = r.freeSpace != null && total > r.freeSpace;
  const answer = (accept: boolean) => {
    void attempt(send.respond(r.id, accept, accept && !all ? [...chosen] : null, accept && remember), t("Could not answer"));
    onDone();
  };
  return (
    <Modal
      open
      onClose={onHide}
      title={t("{device} wants to send you files", { device: r.device.alias })}
      icon={<Icon name={deviceIcon(r.device.deviceType)} size={18} className="text-accent" />}
      width={520}
      footer={
        <>
          {r.verified && (
            <Checkbox checked={remember} onChange={setRemember}>
              {t("Always accept from {device}", { device: r.device.alias })}
            </Checkbox>
          )}
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={() => answer(false)}>
            {t("Decline")}
          </button>
          <button type="button" className="btn btn--primary" disabled={!chosen.size || tooBig} onClick={() => answer(true)}>
            {t("Accept")}
          </button>
        </>
      }
    >
      <div className="sreq">
        <p className="t-small text-secondary">
          {filesSummary(r.fileCount, r.total)} · {r.ip}
        </p>
        <div className="sreq__files" role="list">
          {r.files.map((f) => {
            const v = fileVisual({ fileName: f.name, kind: "http", category: "" });
            return (
              <label key={f.id} role="listitem" className="sreq__file">
                <Checkbox
                  checked={chosen.has(f.id)}
                  label={t("Accept {name}", { name: f.name })}
                  onChange={(on) =>
                    setChosen((s) => {
                      const n = new Set(s);
                      if (on) n.add(f.id);
                      else n.delete(f.id);
                      return n;
                    })
                  }
                />
                <span className="file-tile" style={{ ["--tint" as string]: `var(${v.tint})`, width: 26, height: 26, borderRadius: 8 }}>
                  <Icon name={v.icon} size={14} />
                </span>
                <span className="ellipsis grow" title={f.name}>
                  {f.name}
                </span>
                <span className="t-small text-tertiary tnum">{formatBytes(f.size)}</span>
              </label>
            );
          })}
          {r.fileCount > r.files.length && <p className="t-small text-tertiary">{t("…and {count} more", { count: r.fileCount - r.files.length })}</p>}
        </div>
        <p className="t-small text-tertiary sreq__where">
          <Icon name="folder" size={12} /> {t("Saved to {folder}", { folder: r.folder })}
        </p>
        {tooBig && <p className="t-small text-danger">{t("Not enough room: {free} free.", { free: formatBytes(r.freeSpace) })}</p>}
        {!r.verified && <p className="t-small text-tertiary">{t("Only accept files you expect.")}</p>}
      </div>
    </Modal>
  );
}

function PinDialog({ ask, onDone }: { ask: { transferId: string; device: string; wrong: boolean }; onDone: () => void }) {
  const [pin, setPin] = useState("");
  const answer = (value: string | null) => {
    void send.pin(ask.transferId, value);
    onDone();
  };
  return (
    <Modal
      open
      onClose={() => answer(null)}
      title={t("PIN for {device}", { device: ask.device })}
      icon={<Icon name="lock-closed" size={17} className="text-accent" />}
      width={400}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={() => answer(null)}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" disabled={!pin.trim()} onClick={() => answer(pin)}>
            {t("Send")}
          </button>
        </>
      }
    >
      <div className="spin">
        <p className="t-small text-secondary">{t("{device} accepts files only with its PIN. Its owner can tell you.", { device: ask.device })}</p>
        <TextField value={pin} onChange={setPin} label={t("PIN")} type="password" autoFocus invalid={ask.wrong} onEnter={() => pin.trim() && answer(pin)} />
        {ask.wrong && <small className="text-danger">{t("That PIN wasn’t right. Try again.")}</small>}
      </div>
    </Modal>
  );
}

function DownloadsPicker({ open, onClose, onPick }: { open: boolean; onClose: () => void; onPick: (paths: string[]) => void }) {
  const items = useApp((s) => s.items);
  const missing = useApp((s) => s.missing);
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const list = useMemo(
    () =>
      Object.values(items)
        .filter((i) => i.status === "completed" && !i.trashed && !missing[i.id])
        .filter((i) => !query.trim() || i.fileName.toLowerCase().includes(query.trim().toLowerCase()))
        .sort((a, b) => (b.finishedAt ?? b.addedAt) - (a.finishedAt ?? a.addedAt))
        .slice(0, 300),
    [items, missing, query],
  );
  const pathOf = (id: string) => {
    const i = items[id];
    return i ? fullPath(i.saveDir, i.fileName) : "";
  };
  const done = () => {
    onPick([...chosen].map(pathOf).filter(Boolean));
    setChosen(new Set());
    onClose();
  };
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t("Send from your downloads")}
      icon={<Icon name="download" size={17} className="text-accent" />}
      width={560}
      height={520}
      footer={
        <>
          <span className="t-small text-tertiary">{chosen.size ? t("{count} chosen", { count: chosen.size }) : ""}</span>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" disabled={!chosen.size} onClick={done}>
            {t("Add")}
          </button>
        </>
      }
    >
      <div className="spick">
        <TextField value={query} onChange={setQuery} label={t("Search")} placeholder={t("Search downloads")} icon="search" />
        <div className="spick__list" role="list">
          {list.map((i) => (
            <label key={i.id} role="listitem" className={`spick__row${chosen.has(i.id) ? " on" : ""}`}>
              <Checkbox
                checked={chosen.has(i.id)}
                label={t("Choose {name}", { name: i.fileName })}
                onChange={(on) =>
                  setChosen((s) => {
                    const n = new Set(s);
                    if (on) n.add(i.id);
                    else n.delete(i.id);
                    return n;
                  })
                }
              />
              <FileTile item={i} size={26} />
              <span className="ellipsis grow" title={i.fileName}>
                {i.fileName}
              </span>
              <span className="t-small text-tertiary tnum">{formatBytes(i.size ?? i.downloaded)}</span>
            </label>
          ))}
          {!list.length && <p className="t-small text-tertiary spick__empty">{query ? t("No downloads match.") : t("Finished downloads show up here.")}</p>}
        </div>
      </div>
    </Modal>
  );
}

function SettingsDialog({
  open,
  status,
  folder,
  devices,
  onClose,
  onChanged,
}: {
  open: boolean;
  status: SendStatus;
  folder: string;
  devices: SendDevice[];
  onClose: () => void;
  onChanged: (s: Awaited<ReturnType<typeof send.start>>) => void;
}) {
  const settings = useApp((s) => s.settings?.send);
  const [pin, setPin] = useState(settings?.pin ?? "");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (open) setPin(settings?.pin ?? "");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  const update = async (patch: Parameters<typeof send.update>[0]) => {
    try {
      onChanged(await send.update(patch));
      setError(null);
    } catch (e) {
      setError(sendProblem(String(e)));
    }
  };
  const favourites = settings?.favourites ?? [];
  return (
    <Modal open={open} onClose={onClose} title={t("Prism Send settings")} icon={<Icon name="settings" size={17} />} width={520}>
      <div className="sset">
        <div className="sset__row">
          <div>
            <b>{t("Received files go to")}</b>
            <small className="ellipsis" title={folder}>
              {folder}
            </small>
          </div>
          <button
            type="button"
            className="btn btn--sm"
            onClick={() =>
              void pickFolder(folder).then((dir) => {
                if (dir) void update({ folder: dir });
              })
            }
          >
            {t("Change…")}
          </button>
          {settings?.folder && (
            <button type="button" className="btn btn--ghost btn--sm" onClick={() => void update({ folder: "" })}>
              {t("Reset")}
            </button>
          )}
        </div>
        <div className="sset__row">
          <div>
            <b>{t("Show received files in the download list")}</b>
            <small>{t("They can be opened, converted and sent on from there.")}</small>
          </div>
          <Switch checked={settings?.addToList ?? true} onChange={(v) => void update({ addToList: v })} label={t("Show received files in the download list")} />
        </div>
        <div className="sset__row">
          <div>
            <b>{t("Ask senders for a PIN")}</b>
            <small>{t("Only people who know it can send you files.")}</small>
          </div>
          <Switch checked={status.pin} onChange={(v) => void update({ pin: v ? pin.trim() || String(Math.floor(1000 + Math.random() * 9000)) : "" })} label={t("Ask senders for a PIN")} />
        </div>
        {status.pin && (
          <div className="sset__sub">
            <TextField value={pin} onChange={setPin} label={t("PIN")} mono onCommit={(v) => v.trim() && void update({ pin: v })} />
          </div>
        )}
        <div className="sset__row">
          <div>
            <b>{t("Several connections between Prisms")}</b>
            <small>{t("Big files go faster when the other device runs Prism too.")}</small>
          </div>
          <Switch checked={settings?.fast ?? true} onChange={(v) => void update({ fast: v })} label={t("Several connections between Prisms")} />
        </div>
        {favourites.length > 0 && (
          <div className="sset__favs">
            <b>{t("Accepted without asking")}</b>
            {favourites.map((f) => {
              const here = devices.find((d) => d.fingerprint === f.fingerprint);
              return (
                <div key={f.fingerprint} className="sset__fav">
                  <Icon name="star" size={13} className="text-accent" />
                  <span className="ellipsis grow">{here?.alias ?? f.alias}</span>
                  <button type="button" className="btn btn--ghost btn--sm" onClick={() => void attempt(send.setFavourite(f.fingerprint, f.alias, false).then(onChanged), t("Could not change the device"))}>
                    {t("Remove")}
                  </button>
                </div>
              );
            })}
          </div>
        )}
        {error && <small className="text-danger">{error}</small>}
        <p className="t-small text-tertiary">{t("Everything travels encrypted, straight between the two devices, never through the internet.")}</p>
      </div>
    </Modal>
  );
}
