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
  -e TZ=Europe/Berlin \
  -v prism-config:/config -v /srv/downloads:/downloads \
  prism-server
```

Or with Compose, using [`docker-compose.yml`](../../docker-compose.yml) from the repository:

```bash
docker compose up -d
```

| Volume | What's in it |
|---|---|
| `/config` | Your account, settings, the list of downloads, logs, and the video tools Prism fetches (yt-dlp, ffmpeg). |
| `/downloads` | Where downloads go until you choose another folder in **Settings → Downloads**. |

Set `TZ` to your time zone so the scheduler starts and stops queues at your local time;
without it, the container runs on UTC.

Prism runs as user and group **1000** inside the container, and gives itself the two folders
when it starts. Set `PUID` and `PGID` to run it as another user, for example the owner of your
downloads share. Folders you choose later in Settings must be ones the container can write to,
so mount them as volumes too.

## Your account

The first time you open **http://\<server\>:8800**, Prism asks you to **create your account**:
a user name and a password (8 characters or more). The page also asks for a **setup code**,
which Prism prints in its log when it starts without an account:

```bash
docker logs prism
# … No account yet: open Prism in your browser and create one with the setup code K7QM-2XRD
```

The code makes sure the account is yours: someone who finds a new Prism on your network first
can't claim it. Afterwards Prism shows its sign-in page, and the account is in **Settings →
General → Account**, where you can change the password (other browsers are signed out then)
or sign out. *Stay signed in* keeps a browser signed in for 30 days.

Forgot the password? Stop Prism, delete `web-account.json` from the `/config` volume (or the
data folder), and start it again: it asks for a new account, with a new setup code. The
downloads and settings stay.

## Direct downloads only (no torrents)

Turn off **Settings → Connection → Torrents** and Prism downloads direct links only (HTTP(S),
FTP, video pages, streams). The torrent session stops and never starts again, so Prism opens no
BitTorrent ports and talks to no peers or trackers. Magnet links are refused, a link to a
`.torrent` file is downloaded as an ordinary file, and everything about torrents leaves the
interface: torrent downloads disappear from the list (they're kept, paused, and come back when
torrents are turned on again), and so do the "Add torrent" window, the tracker setting and
torrents in the statistics.

To have a new Prism start that way, set `PRISM_TORRENTS=0` (or pass `--no-torrents`) before its
first start, for example in `docker-compose.yml`:

```yaml
    environment:
      PRISM_TORRENTS: 0
```

It only counts for the first start, as the desktop's first-run guide does: after that the
setting in Settings decides, and Prism's log says so if the variable disagrees with it.

A script can switch it too, with the `update_settings` command (see [The API](#the-api)) and
`{"patch": {"torrents": {"enabled": false}}}`.

## On an iPhone (or another phone)

Prism's page fits phones: the sidebar opens from the menu button, downloads show as cards,
and the dialogs take the whole screen. In Safari, **Share → Add to Home Screen** puts Prism on
the home screen as an app of its own, without the browser's bars.

## Without Docker

Build the interface and the server, then start it:

```bash
npm ci --prefix app && npm run build --prefix app
cargo build --release -p prism-server
./target/release/prism-server --listen 0.0.0.0:8800 --web-dir app/dist --download-dir ~/Downloads/Prism
```

Linux packages need `libssl-dev`, `pkg-config` and `cmake` to build (see [BUILD.md](../../BUILD.md)).
Without `--listen`, Prism listens on this computer only (`127.0.0.1:8800`).

## Options

Each option can be given on the command line or as an environment variable:

| Option | Variable | |
|---|---|---|
| `--listen <addr:port>` | `PRISM_LISTEN` | Where to listen. Default `127.0.0.1:8800`; `0.0.0.0:8800` lets other computers in. |
| `--data-dir <dir>` | `PRISM_DATA_DIR` | Account, settings, database, logs and video tools. |
| `--download-dir <dir>` | `PRISM_DOWNLOAD_DIR` | The download folder Prism starts with (Settings can change it). |
| `--web-dir <dir>` | `PRISM_WEB_DIR` | The built interface (`app/dist`). |
| `--no-torrents` | `PRISM_TORRENTS=0` | Start with torrents turned off (see [Direct downloads only](#direct-downloads-only-no-torrents)). Only the first start uses it. |
| `--no-auth` | `PRISM_WEB_NO_AUTH=1` | No account and no sign-in: only behind a proxy that asks for a password itself. |
| | `PRISM_LOG` | How much to log, e.g. `debug` (the log is on standard output and in `/config/logs`). |

## Security

Whoever can use Prism can download anything to your server and change Prism's settings, and
those include commands Prism runs (the antivirus check, "after the queue" actions). So:

* Every request needs a signed-in session, except the page itself and `/api/health`. The
  password is stored only as an Argon2id hash, sessions only as hashes of their tokens.
* The session lives in a cookie scripts can't read (`HttpOnly`) and other sites can't send
  (`SameSite=Strict`). Commands also need a header only Prism's own page sends.
* After five wrong passwords (or setup codes) from one address, it has to wait a minute.
* Over the internet, put Prism behind a reverse proxy with HTTPS (Caddy, nginx, Traefik), or
  reach it through a VPN such as WireGuard or Tailscale. Behind a proxy that says
  `X-Forwarded-Proto: https`, the cookie only travels over HTTPS.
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
| `POST /api/auth/login` | `{"user", "password", "remember"}`: signs in and sets the session cookie. |
| `POST /api/invoke/<command>` | A command, with its arguments as a JSON object. These are the same commands the desktop app's interface uses (`app/src/lib/api.ts`), for example `add_url`, `confirm_capture`, `pause_items`. |
| `GET /api/events` | The core's events as server-sent events, one JSON object per `data:` line. |
| `GET /api/items/<id>/file` | A finished download's file (with ranges, so videos can seek). |
| `GET /api/health` | `{"ok": true, "version": "…"}`, without signing in. |

Every `POST` needs the header `X-Prism-Request: 1`:

```bash
curl -c prism.cookies -H 'X-Prism-Request: 1' -H 'Content-Type: application/json' \
  -d '{"user": "me", "password": "my password"}' http://server:8800/api/auth/login
curl -b prism.cookies -H 'X-Prism-Request: 1' -H 'Content-Type: application/json' \
  -d '{"args": {"url": "https://example.com/file.zip"}}' http://server:8800/api/invoke/add_url
```
