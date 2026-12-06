# Prism on a server (Docker, NAS, home server)

Prism can also run without a desktop: on a home server, a NAS or in a Docker container, with
its interface in your web browser. It's the same Prism (the same engine, queues, scheduler,
video downloads, torrents and Hugging Face models) and the same interface. The downloads
land on the server, and you can manage them from any computer or phone on your network.

The server is `prism-server` (`crates/prism-server`). Where the desktop app opens a window, the
browser opens a dialog over the page: Download File, video quality, Download complete and so on.

## Docker

```bash
docker build -t prism-server .
docker run -d --name prism --restart unless-stopped -p 8800:8800 \
  -e PRISM_WEB_PASSWORD=change-me \
  -v prism-config:/config -v /srv/downloads:/downloads \
  prism-server
```

Or with Compose, using [`docker-compose.yml`](../../docker-compose.yml) from the repository
(change the password first):

```bash
docker compose up -d
```

Then open **http://\<server\>:8800** and sign in as **prism** with your password.

| Volume | What's in it |
|---|---|
| `/config` | Settings, the list of downloads, logs, and the video tools Prism fetches (yt-dlp, ffmpeg). |
| `/downloads` | Where downloads go until you choose another folder in **Settings → Downloads**. |

Set `TZ` to your time zone (for example `-e TZ=Europe/Berlin`) so the scheduler starts and
stops queues at your local time; without it, the container runs on UTC.

Prism runs as user and group **1000** inside the container, and gives itself the two folders
when it starts. Set `PUID` and `PGID` to run it as another user, for example the owner of your
downloads share. Folders you choose later in Settings must be ones the container can write to,
so mount them as volumes too.

## Without Docker

Build the interface and the server, then start it:

```bash
npm ci --prefix app && npm run build --prefix app
cargo build --release -p prism-server
PRISM_WEB_PASSWORD=change-me ./target/release/prism-server \
  --listen 0.0.0.0:8800 --web-dir app/dist --download-dir ~/Downloads/Prism
```

Linux packages need `libssl-dev`, `pkg-config` and `cmake` to build (see [BUILD.md](../../BUILD.md)).
Without `--listen`, Prism listens on this computer only (`127.0.0.1:8800`) and needs no
password.

## Options

Each option can be given on the command line or as an environment variable:

| Option | Variable | |
|---|---|---|
| `--listen <addr:port>` | `PRISM_LISTEN` | Where to listen. Default `127.0.0.1:8800`; `0.0.0.0:8800` lets other computers in. |
| `--data-dir <dir>` | `PRISM_DATA_DIR` | Settings, database, logs and video tools. |
| `--download-dir <dir>` | `PRISM_DOWNLOAD_DIR` | The download folder Prism starts with (Settings can change it). |
| `--web-dir <dir>` | `PRISM_WEB_DIR` | The built interface (`app/dist`). |
| `--user <name>` | `PRISM_WEB_USER` | The user name to sign in with. Default `prism`. |
| | `PRISM_WEB_PASSWORD` | The password. |
| `--password-file <file>` | `PRISM_WEB_PASSWORD_FILE` | A file holding the password (Docker secrets). |
| `--no-auth` | `PRISM_WEB_NO_AUTH=1` | No password, also for other computers: only behind a proxy that asks for one itself. |
| | `PRISM_LOG` | How much to log, e.g. `debug` (the log is on standard output and in `/config/logs`). |

## Security

Whoever can use Prism can download anything to your server and change Prism's settings, and
those include commands Prism runs (the antivirus check, "after the queue" actions). So:

* Prism refuses to listen where other computers can reach it **without a password**, unless
  you say a proxy in front of it asks for one (`PRISM_WEB_NO_AUTH=1`).
* The password travels with every request. Over the internet, put Prism behind a reverse proxy
  with HTTPS (Caddy, nginx, Traefik), or reach it through a VPN such as WireGuard or Tailscale.
* Without a password, Prism only answers requests addressed to `localhost`, so a web page can't
  reach it through a DNS name of its own.
* Commands need a header that only Prism's own interface sends, so other web pages can't send
  them in your name.
* Finished files open in a sandbox. A web page you downloaded can't act as Prism's interface.

Behind a reverse proxy, serve Prism at the root of its own (sub)domain, for example
`prism.example.com`, not under a path. The interface keeps one connection open for its live
updates (server-sent events at `/api/events`), so the proxy must not buffer it. Prism asks nginx
not to buffer with `X-Accel-Buffering: no`.

## What's different from the desktop app

* **Open** on a finished download opens it in a new browser tab: videos, music, pictures and
  PDFs play or show there, and other files are saved by your browser. There's no *Show in
  folder*, because the folder is on the server.
* Folders and files are the server's. Where the desktop app shows a folder picker, you type a
  path on the server.
* There's no browser extension, clipboard monitor, tray icon, mini window, autostart or
  self-update. To update, pull or build a newer image (or build a newer `prism-server`).
* Sounds play in the browser tab that has Prism open.
* "Exit Prism" after a queue is ignored, because a server keeps running.

## The API

The interface talks to the server over a small HTTP API, which scripts can use too:

| Request | |
|---|---|
| `POST /api/invoke/<command>` | A command, with its arguments as a JSON object. These are the same commands the desktop app's interface uses (`app/src/lib/api.ts`), for example `add_url`, `confirm_capture`, `pause_items`. Needs the header `X-Prism-Request: 1`. |
| `GET /api/events` | The core's events as server-sent events, one JSON object per `data:` line. |
| `GET /api/items/<id>/file` | A finished download's file (with ranges, so videos can seek). |
| `GET /api/health` | `{"ok": true, "version": "…"}`, without a password. |

```bash
curl -u prism:change-me -H 'X-Prism-Request: 1' -H 'Content-Type: application/json' \
  -d '{"args": {"url": "https://example.com/file.zip"}}' \
  http://server:8800/api/invoke/add_url
```
