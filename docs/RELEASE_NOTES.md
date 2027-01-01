# Prism 1.4.6 — Empty windows, memory and damaged files

A fast, open-source download manager for Windows, Linux and macOS, with browser integration
and video downloads.

## What's new in 1.4.6

Fixes for empty windows, memory, damaged files and downloads that got stuck slow, and a few small
things you asked for.

* **Draw without the graphics card** ([#566](https://github.com/FortoGraphy/prism-download-manager/issues/566), [#568](https://github.com/FortoGraphy/prism-download-manager/issues/568)). For windows that stay empty or flicker, or a
  graphics driver that takes hundreds of MB. It's in *Settings* → *Appearance*. When you can't see
  Settings at all, start Prism once with `--software-rendering`: on Windows press Win+R and enter
  `"%LOCALAPPDATA%\Prism\prism.exe" --software-rendering`, on Linux run `prism --software-rendering`.
* **Drag links from a page** ([#576](https://github.com/FortoGraphy/prism-download-manager/issues/576)). Select a part of a page with several links and drop it on Prism.
  The links open in a list where you pick what to download.
* **Enter starts the download** in the windows that ask about a file, a video or a torrent.
* **Export only the links** ([#510](https://github.com/FortoGraphy/prism-download-manager/issues/510)). *Settings* → *Advanced* → *Download list* → *Export…* can save a
  .txt file with one link per line.
* **Linux on ARM64.** The deb, rpm and AppImage now also come for Raspberry Pi, Asahi Linux and other
  ARM64 computers. By m-badawi ([PR #511](https://github.com/FortoGraphy/prism-download-manager/pull/511)). Thank you!
* **Ukrainian**, by VoronUA1 ([PR #548](https://github.com/FortoGraphy/prism-download-manager/pull/548)). Thank you!

### Fixes

* **Windows come back by themselves** ([#566](https://github.com/FortoGraphy/prism-download-manager/issues/566)). When the part of Windows or Linux that draws Prism's
  windows crashed, they stayed empty until you restarted Prism. Now they load again, downloads keep
  running, and the diagnostics say what happened. A window that can't be shown says so instead of
  staying blank.
* **Damaged beginnings of files** ([#570](https://github.com/FortoGraphy/prism-download-manager/issues/570)). Some servers send a short message, such as "too many connections",
  labelled as a part of the file. Prism kept it, and archives then failed to open. The start of an answer
  now counts only once the file really goes on.
* **Downloads that stayed slow after a dropout** ([#550](https://github.com/FortoGraphy/prism-download-manager/issues/550)). When all connections dropped at once,
  Prism took the server's first refusals for its limit and went on with a few connections. It now
  returns to all of them.
* **Prism Send: files that failed right at the end.** Another program, often an antivirus, was
  checking the finished file at that moment. Prism now waits for it. The same goes for downloads.
* **HTTP 403 from some servers** ([#575](https://github.com/FortoGraphy/prism-download-manager/issues/575)), for example pictures from lg.com.
* **Telegram Web** files are left to the browser. They exist only inside its page, so Prism got an
  HTTP 302 instead.
* **Posts with several videos** on X. They used to fail, now you tick the ones you want.
  By Basheer009 ([PR #564](https://github.com/FortoGraphy/prism-download-manager/pull/564)). Thank you!
* **Brave on macOS** ([#562](https://github.com/FortoGraphy/prism-download-manager/issues/562)). The extension finds Prism even without Chrome installed. By chendashiFFF
  ([PR #563](https://github.com/FortoGraphy/prism-download-manager/pull/563)). Thank you!
* **Progress bars in download windows** ([#546](https://github.com/FortoGraphy/prism-download-manager/issues/546)) move smoothly again, and *Resume* no longer shows 0 %
  while connecting.
* **Update yt-dlp now** said "up to date" even when Prism used an old yt-dlp installed on the computer.
  It now gets the newest one.

## What's new in 1.4.5

A smaller update, mostly fixes.

* **Links from a text file** ([#510](https://github.com/FortoGraphy/prism-download-manager/issues/510), [#549](https://github.com/FortoGraphy/prism-download-manager/issues/549)). *Settings* → *Advanced* → *Download list* →
  *Import…* also takes a .txt file with one link per line. The links open in a list where you pick
  what to download and where to.
* **Shift+click in playlists** ([#537](https://github.com/FortoGraphy/prism-download-manager/issues/537)). Click one video, then another with Shift held, and
  everything between them is ticked or unticked.
* **Windows open faster** ([#504](https://github.com/FortoGraphy/prism-download-manager/issues/504)). Each one loads only the language you use, and progress bars take
  less of your processor. By limburatorul ([PR #559](https://github.com/FortoGraphy/prism-download-manager/pull/559)). Thank you!

### Fixes

* **Delete with files only takes Prism's own file.** Deleting a download that had never started could
  also delete another file of the same name in that folder. *Download again* had the same problem.
* **Narrow windows** ([#556](https://github.com/FortoGraphy/prism-download-manager/issues/556)). The title and the filters above the list no longer overlap. By XMbht
  ([PR #557](https://github.com/FortoGraphy/prism-download-manager/pull/557)). Thank you!
* **Speed chart** ([#524](https://github.com/FortoGraphy/prism-download-manager/issues/524)). Its scale says MB/s instead of MB. By cbhat5 ([PR #525](https://github.com/FortoGraphy/prism-download-manager/pull/525)).
* **Google Photos albums** ([#553](https://github.com/FortoGraphy/prism-download-manager/issues/553)). *Download all* is left to the browser. Google gives the file
  only to the browser that asked for it, so Prism got a web page instead.
* **Servers that refuse parts of a file.** When a server allows only the whole file, Prism now
  downloads it in one piece instead of failing. By Manaswint ([PR #515](https://github.com/FortoGraphy/prism-download-manager/pull/515)).
* **Download later keeps its size** when you click it before the server has answered.
* **Cookies of finished videos** are removed from Prism's database, as they already were for files.
  By Basheer009 ([PR #552](https://github.com/FortoGraphy/prism-download-manager/pull/552)).
* **Less memory on Linux.** Every closed window left a process running until Prism quit. By m-badawi
  ([PR #512](https://github.com/FortoGraphy/prism-download-manager/pull/512)). Thank you!
* **Browsers from Flatpak** ([#452](https://github.com/FortoGraphy/prism-download-manager/issues/452)). Prism no longer calls them ready when it can't reach them.
* **Diagnostics say why connections drop**, which helps with slow or stuck downloads ([#550](https://github.com/FortoGraphy/prism-download-manager/issues/550)).

## What's new in 1.4.4

* **Sleep or shut down at the end** ([#467](https://github.com/FortoGraphy/prism-download-manager/issues/467)). Click the number of active downloads in the status bar
  and pick what happens once everything has finished: exit Prism, sleep, hibernate or shut down.
  It happens once, and you have 30 seconds to cancel it. The window of a new download has the same
  choice.
* **Downloads at once, one click away** ([#359](https://github.com/FortoGraphy/prism-download-manager/issues/359), [#492](https://github.com/FortoGraphy/prism-download-manager/issues/492)). The same menu sets how many downloads
  run at a time.
* **TS and MKV saved as MP4** ([#437](https://github.com/FortoGraphy/prism-download-manager/issues/437)), without encoding them again. Turn it on in *Settings* →
  *Video & streams*; you can also have the original deleted once the MP4 is checked. By Manaswint
  ([PR #482](https://github.com/FortoGraphy/prism-download-manager/pull/482)). Thank you!
* **Torrents straight into your folder** ([#487](https://github.com/FortoGraphy/prism-download-manager/issues/487)). Turn off *A folder for each torrent* in
  *Settings* → *Connection*. A torrent still gets its own folder when a file there has the same name.
* **A proxy just for some sites** ([#486](https://github.com/FortoGraphy/prism-download-manager/issues/486)). *Settings* → *Proxy* can use the proxy only for the
  sites you list. Everything else connects directly.
* **Finished downloads can leave the list right away** ([#492](https://github.com/FortoGraphy/prism-download-manager/issues/492)), in *Settings* → *General*. The files
  stay, and so do downloads kept with *Keep in list*.
* **No finished window for queues** ([#479](https://github.com/FortoGraphy/prism-download-manager/issues/479)). Downloads in a queue can finish with just a
  notification, in *Settings* → *General*.
* **The speed limit is easier to notice** ([#478](https://github.com/FortoGraphy/prism-download-manager/issues/478)). It's highlighted in the status bar while it's on,
  and Prism can start with it off, in *Settings* → *Speed & queues*.
* **A calmer speed.** The speed changes once a second instead of four times, so you can read it.

### Fixes

* **"HW capability found" at start** ([#495](https://github.com/FortoGraphy/prism-download-manager/issues/495)). Prism didn't start on Windows when the variable
  `OPENSSL_ia32cap` was set for another program.
* **Cancel really cancels** ([#499](https://github.com/FortoGraphy/prism-download-manager/issues/499)). When two queues finished shortly after each other, the first one's
  shutdown could still happen after *Cancel*. Found and fixed by hasnainmumtaz
  ([PR #500](https://github.com/FortoGraphy/prism-download-manager/pull/500)). Thank you!
* **HTTP 468 and similar answers** ([#463](https://github.com/FortoGraphy/prism-download-manager/issues/463)). Trying again now goes through the original link, as
  pausing and resuming does. Until now it kept asking an address that had run out.
* **Parts of videos on macOS** ([#483](https://github.com/FortoGraphy/prism-download-manager/issues/483)). ffmpeg finds the certificates it needs. By BiparJoy
  ([PR #489](https://github.com/FortoGraphy/prism-download-manager/pull/489)).
* **Videos no longer show 0 connections** ([#484](https://github.com/FortoGraphy/prism-download-manager/issues/484)) while they download. By BiparJoy ([PR #490](https://github.com/FortoGraphy/prism-download-manager/pull/490)).
* **Window corners on Windows 10** ([#505](https://github.com/FortoGraphy/prism-download-manager/issues/505)). Prism's windows have square corners there, like the
  outline Windows draws around them. Rounded ones left a gap in each corner.
* **Traditional Chinese** reads better in nine places. By jason7773 ([PR #491](https://github.com/FortoGraphy/prism-download-manager/pull/491)).
* **Sleep or shutdown from a queue** now shows a notification when Prism's window is closed, so you
  can still cancel it.

## What's new in 1.4.3

* **More for torrents**, in *Settings* → *Connection*: a folder of their own ([#456](https://github.com/FortoGraphy/prism-download-manager/issues/456)), a watched
  folder whose new .torrent files are added and start by themselves ([#419](https://github.com/FortoGraphy/prism-download-manager/issues/419)), and the port other
  peers connect to, for a router or VPN that forwards one.
* **Better sound from sites.** Music in M4A, FLAC and other formats is made from the best sound a
  site has. It could come from a weaker one before.
* **The language of the sound** ([#476](https://github.com/FortoGraphy/prism-download-manager/issues/476)). For a video dubbed into several languages, the
  video window lets you pick one.
* **Subtitles on their own** ([#435](https://github.com/FortoGraphy/prism-download-manager/issues/435)). *More options* in the video window downloads just the
  subtitles of a video, also the automatic ones. Playlists don't have it yet.
* **Paste links into the list.** Ctrl+V in Prism's window opens *Add URL* for one link and a list
  for several.
* **Prism Send tells you when it's done**, with a sound, and with a notification when its window
  isn't in front.
* **How much is left** ([#449](https://github.com/FortoGraphy/prism-download-manager/issues/449)). The status bar shows what's still to download, and the number and
  size of the downloads you select.
* **Your font** ([#475](https://github.com/FortoGraphy/prism-download-manager/issues/475)). *Settings* → *Appearance* takes the name of any installed font.
* **Two new languages**: Polish, and Traditional Chinese by jason7773
  ([PR #461](https://github.com/FortoGraphy/prism-download-manager/pull/461), [#459](https://github.com/FortoGraphy/prism-download-manager/issues/459)). Thank you!

### Fixes

* **Fedora 45** ([#457](https://github.com/FortoGraphy/prism-download-manager/issues/457)). Prism didn't start there because of a missing `libssl.so.3`. It no longer
  needs OpenSSL.
* **HTTP 468 and similar answers** ([#463](https://github.com/FortoGraphy/prism-download-manager/issues/463)). When a server refuses a part of a download that was
  already running, Prism tries again by itself instead of failing.
* **Streams without sound** ([#447](https://github.com/FortoGraphy/prism-download-manager/issues/447)). One more kind of stream with separate sound is downloaded with it.
* **The finished window** ([#466](https://github.com/FortoGraphy/prism-download-manager/issues/466)) no longer covers the question Windows asks before it opens a file.
* **Letters typed with AltGr**, such as Polish ą or ł, no longer set off keyboard shortcuts.
* **Cmd+W on a Mac** ([#453](https://github.com/FortoGraphy/prism-download-manager/issues/453)) closes the open sheet or window again.
* **Updates on macOS** ([#450](https://github.com/FortoGraphy/prism-download-manager/issues/450)). When macOS runs Prism from a read-only copy although it is in
  *Applications*, the message now says how to fix it.
* **"Remember this folder"** stays ticked in the download window ([#456](https://github.com/FortoGraphy/prism-download-manager/issues/456)).
* **Dates over the next column** ([#474](https://github.com/FortoGraphy/prism-download-manager/issues/474)) with a 12-hour clock.
* **Browsers that aren't there** ([#418](https://github.com/FortoGraphy/prism-download-manager/issues/418)). A folder left by another program no longer counts as a
  browser. Based on work by MusfiqDehan.
* **The Windows installer** ([#458](https://github.com/FortoGraphy/prism-download-manager/issues/458)) no longer prints an error about a process that isn't running.

## What's new in 1.4.2

* **Queues are easier to work with.** *Move to queue* → *New queue* in a download's menu makes a
  queue and puts the download in it ([PR #445](https://github.com/FortoGraphy/prism-download-manager/pull/445)). In a queue's view, drag the rows (or press Alt+↑/↓) to
  change their order, and *Scheduler* → *Files* is a table with the status, sorted by any column
  ([PR #446](https://github.com/FortoGraphy/prism-download-manager/pull/446)). Thanks to EbiDevSharp!
* **Sizes in a list of links** ([#440](https://github.com/FortoGraphy/prism-download-manager/issues/440)). When you add several links, Prism asks their servers how big
  the files are and shows it before you download.
* **Progress on the taskbar** ([#420](https://github.com/FortoGraphy/prism-download-manager/issues/420)). A download's own window is named `3% file.zip`, so you see how
  far it is without opening it.
* **A sound when a download is added** ([#443](https://github.com/FortoGraphy/prism-download-manager/issues/443)). Off at first; turn it on in *Settings* → *Notifications & sounds*,
  with Prism's sound or a file of your own.
* **The page with the fresh link** ([discussion #438](https://github.com/FortoGraphy/prism-download-manager/discussions/438)). *Refresh download address…* shows
  the page a download came from, with a button that opens it.
* **Connections or speed.** The small progress window can show the speed chart instead of the
  connections, and remembers which one you picked.

### Fixes

* **Torrents added together** ([#434](https://github.com/FortoGraphy/prism-download-manager/issues/434)). Several .torrent files added at the same moment could end up
  as one and the same torrent. Each one is now its own, and rows that were mixed up before find
  their torrent again.
* **Files you left out of a torrent** were downloaded anyway when the torrent had been in Prism before
  ([#427](https://github.com/FortoGraphy/prism-download-manager/issues/427)), and torrents you removed could come back to life ([#428](https://github.com/FortoGraphy/prism-download-manager/issues/428)).
* **"The system cannot find the file specified" at 100%** ([#433](https://github.com/FortoGraphy/prism-download-manager/issues/433), [#392](https://github.com/FortoGraphy/prism-download-manager/issues/392)). When two downloads had the same
  file name, deleting one, or starting it again, could take away the other's unfinished file.
  Prism now keeps track of whose file is whose, and a finished download is saved again if
  its file disappears at the last moment.
* **Streams without sound** ([#447](https://github.com/FortoGraphy/prism-download-manager/issues/447)). When a stream has its picture and its sound apart, Prism gets ffmpeg
  first if there is none, instead of saving the sound next to a silent video. It also finds the
  sound in playlists that don't say where it belongs.
* **Archives that gave an empty folder** ([#439](https://github.com/FortoGraphy/prism-download-manager/issues/439)). ZIP files with full paths inside are unpacked like in
  7-Zip, and *Delete the archive afterwards* also works while a virus scanner is still reading it.
* **YouTube videos in a list of links** ([#430](https://github.com/FortoGraphy/prism-download-manager/issues/430)) were saved as web pages. They download as videos now, in
  the quality from *Settings* → *Video & streams*.
* **Minimum size** ([#426](https://github.com/FortoGraphy/prism-download-manager/issues/426)). Small files stay in the browser also when the browser didn't know their size.
* **Bandcamp** ([#424](https://github.com/FortoGraphy/prism-download-manager/issues/424)). Its links work for one request only, so Prism downloads them in one piece.
* **YouTube's "403 Forbidden".** Prism looks for a newer yt-dlp and tries the video once more.
* **A crash after choosing a folder** ([#411](https://github.com/FortoGraphy/prism-download-manager/issues/411)). On some computers Windows closed Prism a while after
  its folder window was used. Prism now keeps the part of Windows that crashed loaded.
* **Sounds in the tray.** On Windows, Prism made no sound once it had been in the tray for a while.
* **The tray** kept saying "1 downloading" after a running download was deleted ([#423](https://github.com/FortoGraphy/prism-download-manager/issues/423)).
* **Repair is always there** in *Settings* → *Browser integration* ([#432](https://github.com/FortoGraphy/prism-download-manager/issues/432)).
* **Updates on macOS.** Prism opened straight from Downloads or the disk image can't replace itself;
  it now says to move it to *Applications* first.

## What's new in 1.4.1

* **Faster from servers that start slowly.** Debrid services and file hosts like Real-Debrid take a
  moment before each response, and Prism kept asking them for small pieces, so downloads stayed
  slow (about 10 MB/s in one measurement, 94 MB/s now). The pieces grow for as long as that makes
  the download faster. Thanks to moey88 ([PR #352](https://github.com/FortoGraphy/prism-download-manager/pull/352))!
* **Windows stand out from what's behind them.** The download, details and other small windows have
  a thin edge and the system's shadow.
* **Join Discord.** Settings has a link to the Prism server below *About Prism*.
* **How long a download took** ([#404](https://github.com/FortoGraphy/prism-download-manager/issues/404)). The details of a finished download show *Download time*,
  counted from when it was last started.
* **Torrent files from the command line** ([#407](https://github.com/FortoGraphy/prism-download-manager/issues/407)). `add` takes a `.torrent` file on this
  computer, not only links.
* **Better Armenian**, corrected throughout by a native speaker. Thanks to hranthakobian
  ([#395](https://github.com/FortoGraphy/prism-download-manager/issues/395))!
* Announcements are asked for each time Prism starts, and again soon after a try without a network.
  Each one is shown once.

### Security

* **Prism Send checks who it talks to before it sends anything** (GHSA-65fm-7m56-7r96). Someone on the
  same network could claim to be a device you know, and a text sent to that device reached them
  instead (files did not). A known device now keeps its place in the list unless its certificate
  proves it moved, only a proven device gets the star, and texts and file names go out only
  after the certificate matches. Thanks to 0x5t4l1n for the report!
* **Newer libraries for ZIP archives and cookies** (GHSA-83f9-cv3p-5rmj), which fix weaknesses found in
  them. (Since 1.4.0, unpacking already stops an archive that holds more than it says.) Thanks to
  fittnes108-hub for the report!

### Fixes

* **Nothing is lost when the system closes Prism** ([#399](https://github.com/FortoGraphy/prism-download-manager/issues/399)). Quitting with Cmd+Q or from the
  Dock, logging out and shutting down save the running downloads first, and the log says why Prism
  quit.
* **Cut-off windows with bigger text in Windows** ([#410](https://github.com/FortoGraphy/prism-download-manager/issues/410)). Settings → Accessibility → *Text size* in
  Windows makes everything inside Prism's windows bigger, but the windows stayed the same size. Now they grow
  with it.
* **Downloads from sites that hang up on Prism** ([#402](https://github.com/FortoGraphy/prism-download-manager/issues/402)). Some servers, like 1001fonts.com, close
  the connection when a program names itself as a browser. Prism now asks again under its own name.
* **Many torrents at once on macOS** ([#408](https://github.com/FortoGraphy/prism-download-manager/issues/408)). macOS lets an app open only 256 files and
  connections unless it asks for more; Prism now asks (on Linux too).
* **Updates on macOS** ([#406](https://github.com/FortoGraphy/prism-download-manager/issues/406)). After an update inside the app, macOS could refuse to open Prism.
  From this version on, an installed update, whose signature Prism checks, is no longer marked as a file
  from the internet. (The update to 1.4.1 itself is still installed by the older version.)
* A details window closed while maximized opens at its own place next time, not small in the screen's
  corner.

## What's new in 1.4.0

* **Prism Send (beta).** *Tools* → *Prism Send* sends files, whole folders and text to phones and
  computers on the same Wi‑Fi or network, and receives them. Devices find each other by
  themselves (or by address on networks that hide them); phones use the free LocalSend app, which
  speaks the same open protocol. Pick what to send from your finished downloads, drop files from
  anywhere, or right-click downloads → *Send with Prism Send…*. Each device has a name (*Blue
  Beam*, *Pink Beam*… or your own), and you accept or decline what comes in (favourite devices can
  send without asking; a PIN can be required). Received files go to a *Prism Send* folder in your
  downloads folder and show up in the download list. Between two Prisms, big files go over several connections.
  Everything travels encrypted, straight between the two devices. Prism receives only while the
  Prism Send window is open. It is new, so it is marked *beta*.
* **Setup guide.** Settings → *General* → *Start the guide* walks through the language (on a
  globe), the look, the layout (with a picture of the main window), downloads and windows, from a
  starting point (*Simple*, *Balanced* or *Power user*), and shows what changed before *Save*.
  Nothing changes until then; *Cancel* puts everything back. New installs are offered it at the end
  of the welcome.
* **Archives unpack themselves** ([#339](https://github.com/FortoGraphy/prism-download-manager/issues/339), [#345](https://github.com/FortoGraphy/prism-download-manager/issues/345)). Settings → *Downloads* → *Extract archives
  when they finish*: ZIP, 7z, RAR and tar (gz, xz, bz2, zst) files go into a new folder named after
  the archive, next to it. Saved passwords are tried in order, a protected archive asks for one, and
  split archives wait for all their parts. The archive can be deleted afterwards. Off by default;
  *Extract here* in the list's menu and the *Download complete* window work for any archive.
* **Open files when they finish** ([#391](https://github.com/FortoGraphy/prism-download-manager/issues/391)). Tick *Open when finished* in the download window, or
  turn it on for types like PDF in Settings → *Downloads*. Programs and scripts never open by
  themselves.
* **Lightweight mode** ([#396](https://github.com/FortoGraphy/prism-download-manager/issues/396)). Settings → *Appearance* → *Lightweight mode*, for older graphics
  cards and slow PCs: no glass, window material, shadows or animations. Download windows now also
  draw only what changes, and minimized windows stop drawing.
* **Announcements.** Now and then Prism may show news from its authors (a new community, a
  survey). It downloads one small file from GitHub for them and sends nothing about you;
  *Don't show announcements* below each one, or Settings → *General*, turns them off.
* **Browser extension 1.4.0** (in the stores once they have reviewed it):
  * *Download with Prism* on a magnet link opens it in Prism. Thanks to limburatorul ([PR #274](https://github.com/FortoGraphy/prism-download-manager/pull/274))!
  * *Capture only with the key* ([#191](https://github.com/FortoGraphy/prism-download-manager/issues/191)): the browser keeps downloads, and holding the key while
    clicking a link sends that one to Prism. Off by default. Thanks to JlassiRafet ([PR #254](https://github.com/FortoGraphy/prism-download-manager/pull/254))!
  * *Let me move the video button*, remembered per site. Off by default. Thanks to tousifnehal
    ([PR #366](https://github.com/FortoGraphy/prism-download-manager/pull/366))!
  * Firefox no longer keeps a second copy of a captured download ([#371](https://github.com/FortoGraphy/prism-download-manager/issues/371)).
  * The video button no longer stops RTX Video Super Resolution or HDR ([#369](https://github.com/FortoGraphy/prism-download-manager/issues/369)), Facebook and
    Douyin videos are named after the post ([#321](https://github.com/FortoGraphy/prism-download-manager/issues/321)), Facebook and Instagram videos work again
    (thanks to limburatorul, [PR #304](https://github.com/FortoGraphy/prism-download-manager/pull/304)), and Kick is on the list.
  * Persian, right to left, and the extension follows Prism's language. Thanks to EbiDevSharp
    ([PR #367](https://github.com/FortoGraphy/prism-download-manager/pull/367))!
* **Leave sites out of the statistics.** Settings → *Statistics* → *Hidden sites*. Thanks to abid112
  ([PR #380](https://github.com/FortoGraphy/prism-download-manager/pull/380))!
* **The sidebar slides** when it collapses or expands. Thanks to abid112 ([PR #379](https://github.com/FortoGraphy/prism-download-manager/pull/379))!
* **Drag to move** ([#355](https://github.com/FortoGraphy/prism-download-manager/issues/355)). A finished file dragged into a folder in Explorer can be moved as well
  as copied, as Explorer decides for its own files (on the same drive it moves; Shift and Ctrl
  choose). Prism follows the moved file.
* **Armenian** (Հայերեն) for the app ([#395](https://github.com/FortoGraphy/prism-download-manager/issues/395)).

### Fixes

* **One window per download** ([#374](https://github.com/FortoGraphy/prism-download-manager/issues/374)). Double-clicking a download whose progress window is open
  brings that window forward instead of opening its details too.
* **Long queues** ([#397](https://github.com/FortoGraphy/prism-download-manager/discussions/397)): a queue's files tab cut off the list from about the 11th file; the
  whole list now scrolls and can be reordered.
* **The system title bar on Linux** ([#236](https://github.com/FortoGraphy/prism-download-manager/issues/236)): with it on, the main window keeps its buttons; the
  window reopens to apply it.
* **The text next to a checkbox ticks it.** Clicking the words ticked the box and straight away
  unticked it again; only the box itself worked.

## What's new in 1.3.5

* **Playlists in their own folder** ([#375](https://github.com/FortoGraphy/prism-download-manager/issues/375)). For a playlist, the video window has
  *Put playlists in their own folder*, and Settings → *Video & streams* has the same switch: the
  videos go to a folder named after the playlist, inside the folder the window shows. Off by
  default; the choice is remembered.
* **Kick** ([#385](https://github.com/FortoGraphy/prism-download-manager/issues/385)) is a video site for Prism: a link to a Kick video opens the video window
  with its qualities.
* **The Solar Hijri calendar** for Persian: dates, the scheduler and its date picker use it, and
  Settings → *General* → *Calendar* switches to the Gregorian one. Thanks to EbiDevSharp
  ([PR #335](https://github.com/FortoGraphy/prism-download-manager/pull/335))!
* **Columns from the list's header** ([#377](https://github.com/FortoGraphy/prism-download-manager/issues/377)): right-click the column headers to show or
  hide columns, as the *Columns* button does.
* **Downloads only the browser can get stay in the browser.** A link that gives Prism *Not found*
  (404 or 410) while the browser is already receiving it (a file made by the page, as on
  wormhole.app, or a link good for one download) is left to the browser instead of failing in
  Prism. Thanks to HectorEspejo ([PR #382](https://github.com/FortoGraphy/prism-download-manager/pull/382))!

### Fixes

* **Bandcamp downloads no longer stall** ([#336](https://github.com/FortoGraphy/prism-download-manager/issues/336)). A server that sends a file only from its
  start answered every connection after the first with the whole file, and Prism kept asking
  again. A new download from such a server now starts over once with one connection and finishes.
* **Torrents start again after a restart** ([#280](https://github.com/FortoGraphy/prism-download-manager/issues/280)). With *Continue downloads when Prism
  starts*, a torrent resumed while Prism still checked its data stayed paused (with 0 peers) until
  it was paused and resumed by hand.
* **Videos when Prism starts with Windows** ([#386](https://github.com/FortoGraphy/prism-download-manager/issues/386)): yt-dlp could stop with "Permission
  denied: 'C:\Windows\system32\…'". Prism no longer works in the Windows folder.
* **Updates through the proxy** ([#381](https://github.com/FortoGraphy/prism-download-manager/issues/381)): checking for an update and downloading it go
  through the proxy set in Settings → *Proxy*, unless GitHub is on its bypass list.
* **The scheduler's *Once* date** starts on today's date, also just after midnight (it could show
  the day before).

## What's new in 1.3.4

* **Choose a torrent's files again** ([#314](https://github.com/FortoGraphy/prism-download-manager/issues/314)). Right-click a torrent → *Choose files…*
  shows its files with the ones it downloads ticked; *Save* changes them, also while it runs. A
  finished torrent given more files starts again for them, and the data it already has is
  checked, not downloaded again. Thanks to limburatorul ([PR #329](https://github.com/FortoGraphy/prism-download-manager/pull/329))!
* **The second button in download windows.** Settings → *General* → *Second button in download
  windows*: *Download later* (as before), *Add to queue* (pick the queue each time) or always one
  queue. Thanks to mmchokor ([PR #322](https://github.com/FortoGraphy/prism-download-manager/pull/322))!
* **Torrents through the proxy** ([#363](https://github.com/FortoGraphy/prism-download-manager/issues/363)). With a SOCKS5 proxy, Settings → *Proxy* →
  *Use it for torrents too* sends the torrents' connections to peers and the trackers' web
  requests through it. Off by default; it takes effect after a restart.
* **Bangla** for the app, thanks to abid112 ([PR #347](https://github.com/FortoGraphy/prism-download-manager/pull/347))! The browser extension gets Bangla
  with its next update.
* **Mark of the Web for videos, streams and torrents too**, and a switch for it ([#348](https://github.com/FortoGraphy/prism-download-manager/issues/348)):
  Settings → *Security & antivirus* → *Mark files as downloaded from the internet* (Windows, on by default).
  Thanks to limburatorul ([PR #326](https://github.com/FortoGraphy/prism-download-manager/pull/326))!
* **Add URL with a stream link** ([#313](https://github.com/FortoGraphy/prism-download-manager/issues/313)): a link whose server says it is an HLS or DASH
  playlist downloads as a video, not as the playlist file. Thanks to limburatorul ([PR #325](https://github.com/FortoGraphy/prism-download-manager/pull/325))!
* **Douyin** is a video site for Prism. Thanks to limburatorul ([PR #328](https://github.com/FortoGraphy/prism-download-manager/pull/328))!

### Fixes

* **ClamAV in the AppImage** ([#343](https://github.com/FortoGraphy/prism-download-manager/issues/343)). Started from the AppImage, Prism gave the programs
  it runs (the antivirus scan, ffmpeg, yt-dlp, the sound players, the browsers) the AppImage's
  own libraries, and ClamAV stopped with an OpenSSL error. They now run with the system's.
* **"Start minimized" with the tray icon hidden** ([#353](https://github.com/FortoGraphy/prism-download-manager/issues/353), [#342](https://github.com/FortoGraphy/prism-download-manager/issues/342)): Prism starts without
  its window, as asked. Thanks to karayelxyz ([PR #354](https://github.com/FortoGraphy/prism-download-manager/pull/354))!
* **An existing file is never renamed without asking** ([#340](https://github.com/FortoGraphy/prism-download-manager/issues/340)) when a browser download
  skips the dialog: Prism asks what to do, as set in Settings. Thanks to La2o ([PR #357](https://github.com/FortoGraphy/prism-download-manager/pull/357))!
* **A per-download speed limit** starts at the speed saved in Settings → *Speed & queues*
  ([#346](https://github.com/FortoGraphy/prism-download-manager/issues/346)), even while the global limiter is off. Thanks to La2o ([PR #356](https://github.com/FortoGraphy/prism-download-manager/pull/356))!
* **yt-dlp** is checked for an update once a day while Prism runs, not only at start. Thanks to
  limburatorul ([PR #330](https://github.com/FortoGraphy/prism-download-manager/pull/330))!
* **System title bar**: the smaller windows no longer show their title twice. Thanks to
  limburatorul ([PR #327](https://github.com/FortoGraphy/prism-download-manager/pull/327))!

## What's new in 1.3.3

* **Audio in more formats** ([#315](https://github.com/FortoGraphy/prism-download-manager/issues/315)). *Audio only* in the video window offers MP3, M4A, Opus
  and FLAC, for one video and for playlists. It opens on the format picked in the browser's menu,
  or else on Settings → *Video & streams* → *Audio format*. It used to save MP3 every time, even
  when the browser's menu had another format picked.
* **Faster torrents.** Prism now listens for peers (on port 4240, or another free one, with
  UPnP), so peers can connect to Prism and not only the other way around. On Windows, the
  firewall may ask once to let Prism through. Peers that keep Prism waiting are no longer dropped
  after 10 seconds, a torrent that stands still connects to its peers again by itself, and the
  peer count shows in brackets how many peers a torrent knows of. Thanks to MrBlizo and
  limburatorul ([PR #302](https://github.com/FortoGraphy/prism-download-manager/pull/302))!
* **Sidebar sections** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). Settings → *Appearance* → *Sidebar sections* hides Queues, Tools
  or Grabber. Thanks to Abosmra ([PR #303](https://github.com/FortoGraphy/prism-download-manager/pull/303))!
* **The completion window only while the main window is closed** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). Settings → *General* →
  *Show the completion dialog* → *Only while the main window is closed*: with the list on screen,
  finished downloads show there. Thanks to Abosmra ([PR #295](https://github.com/FortoGraphy/prism-download-manager/pull/295))!
* **System title bar** ([#236](https://github.com/FortoGraphy/prism-download-manager/issues/236)). Settings → *Appearance* → *System title bar* gives Prism's windows
  the system's own title bar and frame. The mini window and the drop zone keep Prism's. Thanks to
  limburatorul ([PR #305](https://github.com/FortoGraphy/prism-download-manager/pull/305))!
* **Browser sign-in** ([#268](https://github.com/FortoGraphy/prism-download-manager/issues/268)). Settings → *File types & capture* → *Browser sign-in* chooses
  whose cookies and sign-in the browser may pass to Prism with a download: from every site (as
  before), only from the sites you list, or from none. Thanks to limburatorul ([PR #299](https://github.com/FortoGraphy/prism-download-manager/pull/299))!
* **Persian**, with right-to-left layout, for the app, thanks to EbiDevSharp ([PR #311](https://github.com/FortoGraphy/prism-download-manager/pull/311))! The
  browser extension gets Persian with its next update.
* **Mark of the Web** (Windows). A finished download is marked as coming from the internet, as
  browsers mark theirs: SmartScreen checks a downloaded installer before it runs, and Office opens
  a downloaded document in Protected View. Thanks to AstralunaProject ([PR #309](https://github.com/FortoGraphy/prism-download-manager/pull/309))!

### Fixes

* **A paused video goes on from where it stopped** ([#270](https://github.com/FortoGraphy/prism-download-manager/issues/270)) instead of starting over. Thanks to
  limburatorul ([PR #297](https://github.com/FortoGraphy/prism-download-manager/pull/297)), and to SnikS1337 for the report!
* **Cancel always cancels.** A cancel that comes while a download pauses, saves or checks its
  checksum now stops it for good. A file whose checksum doesn't match no longer replaces the file
  already there (with *Overwrite*), and a server that answers with a broken *Content-Range* is no
  longer asked again and again. Thanks to limburatorul ([PR #300](https://github.com/FortoGraphy/prism-download-manager/pull/300))!
* **Downloads from servers that can't resume**: one that starts over after a network error no
  longer keeps the earlier attempt's bytes at the end of the file. Thanks to syumari ([PR #318](https://github.com/FortoGraphy/prism-download-manager/pull/318))!
* **New categories** get their own ID: one named in Japanese or another script no longer
  replaces another category, and one named *VIDEO* no longer replaces *Video*. Thanks to syumari
  ([PR #316](https://github.com/FortoGraphy/prism-download-manager/pull/316))!
* **bilibili** links with `/en/` in them work ([#75](https://github.com/FortoGraphy/prism-download-manager/issues/75)). Thanks to limburatorul ([PR #307](https://github.com/FortoGraphy/prism-download-manager/pull/307))!
* **Column widths**: the edge you drag follows the pointer, and the *Name* column can be resized
  too. Thanks to limburatorul ([PR #301](https://github.com/FortoGraphy/prism-download-manager/pull/301))!
* A custom sound in Settings shows only its file name on Windows. Thanks to syumari ([PR #317](https://github.com/FortoGraphy/prism-download-manager/pull/317))!
* UDP trackers that are down no longer fill the log. Thanks to limburatorul ([PR #298](https://github.com/FortoGraphy/prism-download-manager/pull/298))!

## What's new in 1.3.2

* **Arrange the columns** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). Drag a column header to put the column where you want it.
  The order is kept, and a column you show again comes back next to its neighbours. Thanks to
  JlassiRafet ([PR #255](https://github.com/FortoGraphy/prism-download-manager/pull/255))!
* **Narrow sidebar** ([#239](https://github.com/FortoGraphy/prism-download-manager/issues/239)). The button next to the Prism logo narrows the sidebar to its
  icons, and the list gets the room. Prism remembers it. Thanks to JlassiRafet ([PR #252](https://github.com/FortoGraphy/prism-download-manager/pull/252))!
* **Move to category.** Right-click one download or several → *Move to category*. Thanks to
  limburatorul ([PR #275](https://github.com/FortoGraphy/prism-download-manager/pull/275))!
* **Fewer details** in a download's window: the button at the bottom hides the file map and the
  connections, and the window shrinks to fit. Each window remembers it. Thanks to Abosmra
  ([PR #286](https://github.com/FortoGraphy/prism-download-manager/pull/286))!
* **Auto-generated subtitles** ([#257](https://github.com/FortoGraphy/prism-download-manager/issues/257)). When a video has no subtitles in your languages, Prism
  can save the ones the site made automatically (YouTube's automatic captions, for example).
  Turn it on in Settings → *Video & streams* or in the video window. Off by default.
* **Greek**, for the app, thanks to Camthalion77 ([PR #285](https://github.com/FortoGraphy/prism-download-manager/pull/285))! The browser extension gets Greek
  with its next update.
* **Split archives** ([#277](https://github.com/FortoGraphy/prism-download-manager/issues/277)). Parts named `.001`, `.002` and so on are captured from the
  browser on a new installation. If Prism was already installed, add `0??` to Settings → *File
  types & capture* → *File extensions*.
* **Settings → Browser integration** shows the extension's status live, and says when Prism last
  heard from it (*2 min ago*). The extension checks in about once a minute while the browser is
  open, also when nothing is downloading ([#291](https://github.com/FortoGraphy/prism-download-manager/issues/291), thanks to abid112).

### Fixes

* **Files a server sends compressed come out right** ([#290](https://github.com/FortoGraphy/prism-download-manager/issues/290), [#250](https://github.com/FortoGraphy/prism-download-manager/issues/250)). Prism asks servers
  for the file as it is, but some send it gzipped anyway, and the saved file was the compressed
  one: an installer then wouldn't start (*Unsupported 16-Bit Application*). Prism now unpacks
  such a file when it's complete, the way a browser does. A `.gz` or `.tgz` stays as it is, and
  one that arrived damaged and won't unpack ends with an error instead of a broken file.
  Thanks to UltimaX101 for finding the cause, and to RammahXD for the report!
* **Dragging files out of the list** works for files on network drives and mapped drives, with
  long paths and with names like `CON.mp4` (Windows, [#245](https://github.com/FortoGraphy/prism-download-manager/issues/245)). When a file can't be dragged,
  Prism now says so instead of doing nothing. The fix comes from drag-rs ([pull request #101](https://github.com/crabnebula-dev/drag-rs/pull/101)),
  which Prism uses until it is released. Thanks to Yasine8710 for tracking it down, and to
  gameceo for the tests!
* **Proxy**: a SOCKS5 or HTTP proxy with a user name and password now works for videos too; it
  only did for files ([#262](https://github.com/FortoGraphy/prism-download-manager/issues/262)). *Bypass for* is no longer ignored: the hosts listed there
  connect directly, for files and videos alike.
* **Links pasted together** take the file name the server gives, as single downloads do,
  instead of a name made up from the link ([#264](https://github.com/FortoGraphy/prism-download-manager/issues/264)).
* **Torrents**: a torrent still downloading when Prism was closed without pausing it (by an
  installer, for example) comes back paused, and resuming it works; it used to run unseen and
  then fail with *torrent is already live*. Thanks to limburatorul ([PR #279](https://github.com/FortoGraphy/prism-download-manager/pull/279))!
* **Torrents on Windows**: the DHT keeps finding peers after a network error. It could stop for
  the rest of the session, which can slow torrents down or stall them ([#287](https://github.com/FortoGraphy/prism-download-manager/issues/287)). librqbit
  9.1.0, thanks to limburatorul ([PR #278](https://github.com/FortoGraphy/prism-download-manager/pull/278))!
* **Portable version for Windows**: File Explorer showed the zip as empty; it now shows
  `prism.exe` and the rest ([#266](https://github.com/FortoGraphy/prism-download-manager/issues/266), [#284](https://github.com/FortoGraphy/prism-download-manager/issues/284)).
* **Linux**: an AppImage that was extracted (`--appimage-extract`) no longer crashes when it
  starts at login ([#256](https://github.com/FortoGraphy/prism-download-manager/issues/256)).
* The progress bar's shine stays inside the filled part. Thanks to limburatorul ([PR #276](https://github.com/FortoGraphy/prism-download-manager/pull/276))!

## What's new in 1.3.1

* **Drag files out of the list** ([#245](https://github.com/FortoGraphy/prism-download-manager/issues/245), [#48](https://github.com/FortoGraphy/prism-download-manager/issues/48), [#64](https://github.com/FortoGraphy/prism-download-manager/issues/64), [#169](https://github.com/FortoGraphy/prism-download-manager/issues/169)). Drag a finished download by
  its icon into a folder, a chat, an e-mail or a video editor. When its row is selected, every
  selected finished file goes along. The rest of the row still selects by dragging. Windows and
  macOS.
* **Open the file from its notification** ([#124](https://github.com/FortoGraphy/prism-download-manager/issues/124)). On Windows, clicking the *Download
  complete* notification opens the file, while the notification is on screen. Thanks to
  mvanhorn ([PR #237](https://github.com/FortoGraphy/prism-download-manager/pull/237))!
* **Source page opens in the browser** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). The *Source page* row under the list has a
  button that opens the page.
* **Toolbar buttons show their icons** in Settings → Appearance, and *Stop all* has a pause sign
  like *Start all*'s play sign ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)).

### Fixes

* **Windows**: Prism no longer turns itself back on in the startup apps after you turned it off in
  Windows (Task Manager or Settings → Apps → Startup). Prism's own setting now follows Windows
  ([#247](https://github.com/FortoGraphy/prism-download-manager/issues/247)).
* **macOS**: long MP4 videos no longer lose their sound after about 5 minutes in QuickTime and other
  Apple players. ffmpeg 9.1 stopped writing the movie timescale Apple expects. Prism now sets it
  for every MP4 and M4A it writes, including what yt-dlp merges ([#241](https://github.com/FortoGraphy/prism-download-manager/issues/241)). Thanks to
  Stelf4659 for finding the cause, and to JlassiRafet ([PR #246](https://github.com/FortoGraphy/prism-download-manager/pull/246))!
* **Windows**: the installer shows what it's doing instead of hiding it behind *Show details*
  ([#242](https://github.com/FortoGraphy/prism-download-manager/issues/242)). Thanks to JlassiRafet ([PR #248](https://github.com/FortoGraphy/prism-download-manager/pull/248))!
* When a file can't be prepared for dragging out of Prism, the drag now stops and the log says
  why, instead of Prism closing.

## What's new in 1.3.0

* **Prism for AI agents and the command line** ([#232](https://github.com/FortoGraphy/prism-download-manager/issues/232)). Claude, Cursor, VS Code and
  other apps that speak MCP can download with Prism: files, videos from video sites and magnet
  links, then follow them, wait until they finish and find the file. Your scripts get the same
  from the command line (`prism-native-host add <url> --wait`, `list`, `pause`, `limit 2M`, …).
  It's off until you turn it on in Settings → *MCP & CLI*, which also has the MCP
  configuration to copy. Agents and scripts never delete files: *remove* only takes a download
  off the list. [How to set it up](https://github.com/FortoGraphy/prism-download-manager/blob/main/docs/guide/agents-and-command-line.md).
* **Start all** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). A toolbar button next to *Stop all* starts every paused or
  failed download at once.
* **Select all from the header** ([#227](https://github.com/FortoGraphy/prism-download-manager/issues/227)). The box above the list's checkboxes selects every
  download in view, or none.
* **Select by dragging** ([#208](https://github.com/FortoGraphy/prism-download-manager/issues/208)). Press on a download and drag over the list to select the
  ones in between; with Ctrl the drag adds to the selection. It works from the empty space under
  the list too, and the list scrolls when you reach its edge.
* **Cancel stops the download** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). *Cancel* in a download's window pauses it and
  closes the window, without asking about the partial file. The download stays in the list, to
  resume or delete there.
* **Japanese**, for the app and the browser extension, thanks to syumari ([PR #228](https://github.com/FortoGraphy/prism-download-manager/pull/228))!
* **Browser extension**: the toolbar popup shows each video once, with its qualities to pick
  from, instead of a row for every address the site loaded it from. It follows the page when a
  site moves to another view without reloading, and *Clear* empties it ([#234](https://github.com/FortoGraphy/prism-download-manager/issues/234)). Thanks to
  Dragonchan12 ([PR #230](https://github.com/FortoGraphy/prism-download-manager/pull/230))!

### Fixes

* **macOS**: closing a download's window or the mini window no longer crashes Prism ([#233](https://github.com/FortoGraphy/prism-download-manager/issues/233)).
* **Windows**: the extension folder shown for installing it by hand (Settings → Browser
  integration) no longer starts with `\\?\`, which browsers' folder pickers refuse. Thanks to
  syumari ([PR #228](https://github.com/FortoGraphy/prism-download-manager/pull/228)).
* A box that's only partly ticked (some files of a torrent, a playlist or a list of links chosen)
  shows its minus again; it was invisible.

## What's new in 1.2.17

* **Statistics.** Settings → *Statistics* shows how much you downloaded today, in the last 7 and
  30 days and in all, a column for each of the last 30 days, the sites you download from most
  and your categories. It's counted on this computer only, downloads you remove from the list
  stay counted, and *Clear statistics* starts it again from zero. Downloads finished before
  this version count too, as far as the list goes back.
* **Interface size** ([#86](https://github.com/FortoGraphy/prism-download-manager/issues/86)). Settings → Appearance → *Interface size* makes
  every Prism window bigger or smaller, from 80 % to 200 %, apart from the system's display
  scaling. Ctrl+plus, Ctrl+minus and Ctrl+0 do it from any window.
* **Download again.** Right-click any download, or several → *Download again* starts it over
  from the beginning. When a finished file is still on disk, Prism asks first: the new one
  replaces it.
* **File missing, quieter** ([#225](https://github.com/FortoGraphy/prism-download-manager/issues/225)). It's a small word in front of the site
  under the file's name now, and a dot on the file's icon in compact rows; the status stays
  *Completed*. *Missing* above the list shows just those downloads.

## What's new in 1.2.16

* **A calmer File missing** ([#225](https://github.com/FortoGraphy/prism-download-manager/issues/225)). A finished download whose file was moved or deleted
  stays *Completed* in the list, with a quiet *File missing* under it instead of a warning. It
  fits the Status column in every language.
* After an update that only fixes things, *What's new* no longer opens by itself.

## What's new in 1.2.15

* **File missing** ([#225](https://github.com/FortoGraphy/prism-download-manager/issues/225)). A finished download whose file was moved, renamed or deleted
  outside Prism shows *File missing* in the list instead of looking finished. A folder that's
  away (an unplugged drive) doesn't count.
* **Already in your list** ([#221](https://github.com/FortoGraphy/prism-download-manager/issues/221)). When the address of a new download is already in the list,
  the download window says so, with a way to its file or its details.
* **Your toolbar** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). Settings → Appearance → *Toolbar buttons* hides the ones you
  don't use.
* **Categories off means off** ([#216](https://github.com/FortoGraphy/prism-download-manager/issues/216)). With *Show categories* off, the download windows, the
  details and the list no longer show them either.
* **A list that tidies itself** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). Settings → General can remove finished downloads from the
  list after a day, a week or a month. Their files stay, and so do downloads kept with *Keep in
  list*.
* **In its own folder** ([#223](https://github.com/FortoGraphy/prism-download-manager/issues/223)). The download window can put a file in a folder of its own name
  (`Downloads/Example/Example.zip`).
* **Source page** ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). The details show the page a download came from.
* **Quick proxy switch** ([discussion #222](https://github.com/FortoGraphy/prism-download-manager/discussions/222)). Once a proxy is set up, the status bar switches
  between no proxy, the system's and yours.
* **Thorium** ([#219](https://github.com/FortoGraphy/prism-download-manager/issues/219)). Prism connects the browser extension in Thorium too.
* **Fixes.** The progress window no longer opens maximized after it was maximized once
  ([#224](https://github.com/FortoGraphy/prism-download-manager/issues/224)). On a Mac, Prism comes back with its window after an update, also when it had
  started at login. *Keep in list* has its icon in the menu. Batch download shows category names
  in your language.
* **Fuzz tests** for the HLS and DASH playlist readers, thanks to Illumye
  ([#218](https://github.com/FortoGraphy/prism-download-manager/pull/218)).

## What's new in 1.2.14

* **Recent folders** ([discussion #212](https://github.com/FortoGraphy/prism-download-manager/discussions/212)). Next to *Browse…* in the download, video,
  torrent and batch windows, a clock lists the folders you saved to lately.
* **Keep in list** ([#217](https://github.com/FortoGraphy/prism-download-manager/issues/217)). Right-click a download › *Keep in list*: *Remove completed*
  leaves it, and a small lock marks it in the list.
* **Downloads that pick up again** ([discussion #213](https://github.com/FortoGraphy/prism-download-manager/discussions/213)). Settings → General → *Continue
  downloads when Prism starts* starts again what was downloading or waiting in a queue when
  Prism closed. *Open on* can open Prism on your unfinished downloads.
* **No more overwritten videos** ([#108](https://github.com/FortoGraphy/prism-download-manager/issues/108)). Saving a video that's already in the folder asks
  whether to keep both or replace it, like other downloads; without asking, both are kept.
* **Subtitles that aren't there** ([#108](https://github.com/FortoGraphy/prism-download-manager/issues/108)). When a video has no subtitles in the languages you
  asked for, the video window says so and lists the ones it has.
* **A smaller button on videos** ([#215](https://github.com/FortoGraphy/prism-download-manager/issues/215)). The browser extension can show just a small round
  Prism icon instead of the *Download* pill (Settings → Appearance → Button on videos, or the
  extension's options). It needs the browser extension from this release or later.
* **Release pages show their own changes** ([discussion #211](https://github.com/FortoGraphy/prism-download-manager/discussions/211)), so the files to download
  are no longer below every earlier version's notes.
* **Security (browser extension).** The video button reads a video's qualities only when you
  open its menu, no longer when the pointer rests on it; those reads carry no session cookies on
  sites that lock accounts for it (Instagram, Facebook, LinkedIn, Threads, Hotstar, Netflix,
  Prime Video), and *Never capture on these sites* hides the button there. The extension also
  checks that its messages come from its own pages. Thanks to BiparJoy, Illumye and Vemast for
  the reports.

## What's new in 1.2.13

* **Quick speed limits.** Click **Limit** in the status bar to pick no limit or one of three
  limits (10 MB/s, 2 MB/s and 256 KB/s to start with; Settings → Speed & queues changes them).
  The slowest keeps downloads going in the background without taking the whole line. Ctrl+L
  still switches the limiter on and off.
* **Subtitles your player reads** ([#108](https://github.com/FortoGraphy/prism-download-manager/issues/108)). Saved subtitles are SRT by default, which KMPlayer
  and almost every player reads; *Original* keeps the site's format (usually WebVTT). The video
  window has a **Subtitle files** row, so one video can keep its subtitles without changing
  Settings. A video's work folder no longer stays behind when Prism finished it with yt-dlp.
* **Shortcuts on every keyboard layout** ([#200](https://github.com/FortoGraphy/prism-download-manager/issues/200)). Ctrl+K, Ctrl+A, Ctrl+N and the others work
  on Russian, Belarusian, Ukrainian, Armenian and other non-Latin layouts.
* **Downloads from Microsoft no longer stop as changed** ([#201](https://github.com/FortoGraphy/prism-download-manager/issues/201)). Microsoft's servers hand
  out the .NET installers from two uploads with their own ETags. When both carry the same
  checksum of the whole file, Prism now goes on.
* **Big downloads resume on Linux** ([#207](https://github.com/FortoGraphy/prism-download-manager/issues/207)). Prism reserves a file's space when the download
  starts; resuming asked for the missing part's space again, so a half-done 200 GB download
  stopped with "not enough disk space".
* **Category and queue names are translated** in the list's title, the Category column and the
  details pane.

## What's new in 1.2.12

* **Your own accent colour.** Settings → Appearance → Custom opens a colour picker (and an
  eyedropper on Windows). Save the colours you like: they sit next to the presets, and a small
  × removes one.
* **A tidier window.** The total speed, the browser's state and Settings each show once, in the
  sidebar (the compact view keeps them in the status bar and toolbar). When the browser is
  closed, the sidebar says so instead of warning. Check for updates moved to its own group. The
  download list fits the window: narrow columns give way instead of the list sliding sideways
  under a touchpad.
* **Downloads from itch.io no longer stop partway** ([#199](https://github.com/FortoGraphy/prism-download-manager/issues/199)). Its links expire a minute
  after the click, and every connection Prism opened later was refused. A link like that is
  now downloaded in one request, the way a browser does it.
* **Magnet links open in Prism** ([#197](https://github.com/FortoGraphy/prism-download-manager/issues/197)): Windows lists Prism in "Select an app to open
  this 'magnet' link" and in Default apps.
* **A broken yt-dlp from the system is replaced** ([#193](https://github.com/FortoGraphy/prism-download-manager/issues/193)). When the system's yt-dlp
  doesn't run (Arch's package after a Python update), Prism installs its own copy instead of
  failing on every video.
* **Subtitles as files** ([#108](https://github.com/FortoGraphy/prism-download-manager/issues/108)): Settings → Video & streams → Save subtitles as files
  keeps them next to the video as `.srt` or `.vtt`.
* **One dialog per download** ([#196](https://github.com/FortoGraphy/prism-download-manager/issues/196)): when the same download is handed over twice,
  the dialog that's open comes forward instead of a second one.
* **Security.** The video button reads a video's qualities when the pointer rests on it; those
  reads no longer carry your session to sites that lock accounts for it (Instagram, Facebook,
  LinkedIn, Threads, Hotstar, Netflix, Prime Video), and *Never capture on these sites* now
  covers the video button too. Thanks to BiparJoy for the report.
* **More security fixes**, from reports by Illumye and Vemast:
  * a small HLS or DASH playlist could make Prism take gigabytes of memory;
  * a stream's cookies and credentials no longer go to other sites its playlist points to, and
    a video page's cookies stay with that page's site;
  * an imported settings file can't change the programs Prism runs (the virus scanner, yt-dlp,
    ffmpeg);
  * the browser helper makes sure it is talking to Prism before it passes anything on;
  * a torrent can't write or delete files outside its folder;
  * yt-dlp, ffmpeg and Deno are downloaded over HTTPS only;
  * the site grabber keeps to its limits after a redirect.

## What's new in 1.2.11

* **What's new shows what's new** ([#189](https://github.com/FortoGraphy/prism-download-manager/issues/189)). After an update, this window still listed
  the changes of 1.2.0. It now shows the recent ones, with a link to every version's notes.
* **Sounds no longer play over each other** ([#190](https://github.com/FortoGraphy/prism-download-manager/issues/190)): picking one sound after another
  in Settings stops the previous one, and a sound file of your own plays up to 5 seconds.
* **A video's qualities come up without waiting for ffmpeg**
  ([#172](https://github.com/FortoGraphy/prism-download-manager/issues/172)). When Prism's ffmpeg download had broken off, the Download video window
  waited for all of it again before it showed the qualities, which don't need ffmpeg. When the
  window does wait for a tool, it now says which one and how far along it is.
* **Extract here** ([#56](https://github.com/FortoGraphy/prism-download-manager/issues/56)): the Download complete window of a ZIP file extracts it into
  a new folder next to it and opens it.
* **Icons for categories** ([#188](https://github.com/FortoGraphy/prism-download-manager/issues/188)): pick one when you add or edit a category.
* **A progress window only while Prism's window is closed**
  ([#108](https://github.com/FortoGraphy/prism-download-manager/issues/108)): Settings → General → Only while the main window is closed, under Open a
  progress window for new downloads.
* Kani proofs of the video index decoders and the segment table, run weekly. Thanks to Illumye
  (PR #195)!

## What's new in 1.2.10

* **Prism no longer grows in memory while you browse videos**
  ([#186](https://github.com/FortoGraphy/prism-download-manager/issues/186)). Resting the pointer on a video makes Prism read its qualities, and Prism
  kept every answer it got: up to a few MB a video, for as long as it ran. It now keeps only
  the last few.
* **The window buttons stay in reach**
  ([#182](https://github.com/FortoGraphy/prism-download-manager/issues/182)). In a narrow window, or with longer labels such as in French, the toolbar
  pushed Close, Maximize and Minimize off the window. Now the buttons that don't fit step aside,
  and so do the texts of the status bar.
* **How many downloads run at once**
  ([#112](https://github.com/FortoGraphy/prism-download-manager/issues/112)): Settings → Downloads → Downloads at once. The others wait and start as
  downloads finish, queues included. 0 keeps it unlimited, as before.
* **Your own sounds**
  ([#67](https://github.com/FortoGraphy/prism-download-manager/issues/67)): Settings → Notifications & sounds → Choose a file… for a download complete,
  failed or a queue finished. MP3, WAV, OGG, FLAC and M4A work. Thanks to stdarkpha for the
  first take on it (PR #114)!
* **No dialog for files that have a category**
  ([#183](https://github.com/FortoGraphy/prism-download-manager/issues/183)): Settings → General → Skip it for files with a category. Videos, music,
  documents and the like start right away in their category's folder; other files still ask.
* **Hide the categories** ([#146](https://github.com/FortoGraphy/prism-download-manager/issues/146), [#180](https://github.com/FortoGraphy/prism-download-manager/issues/180)): Settings → Appearance →
  Categories in the sidebar. To save everything into one folder, turn off Sort into category
  folders in Settings → Downloads.
* **Rename links before downloading them** ([#144](https://github.com/FortoGraphy/prism-download-manager/issues/144)): in the Download links window,
  the pencil next to a name, or a double-click on it.
* **Move to folder…** ([#163](https://github.com/FortoGraphy/prism-download-manager/issues/163)): moves the selected downloads to another folder at once,
  finished files included.
* **The server's date on a file** ([#116](https://github.com/FortoGraphy/prism-download-manager/issues/116)): Settings → Downloads → Use server
  timestamp gives a downloaded file the date the server reports, instead of the time of the
  download. Thanks to Dragonchan12 (PR #187)!
* Fuzz targets for the video index and file names, in `fuzz/`. Thanks to Illumye (PR #184)!

## What's new in 1.2.9

* **Torrents show where their data comes from**
  ([#176](https://github.com/FortoGraphy/prism-download-manager/issues/176)). The details window
  and the pane below the list now show which pieces of a torrent are in, and the peers it
  downloads from, each with its speed. A torrent always came from many peers at once; Prism
  showed an empty file map and no connections instead.
* **Extra trackers for torrents**
  ([#175](https://github.com/FortoGraphy/prism-download-manager/issues/175)): Settings →
  Connection → Extra trackers adds your trackers to every torrent next to its own. Private
  torrents keep only theirs.
* **A click on a checkbox in a list of links ticks it**
  ([#149](https://github.com/FortoGraphy/prism-download-manager/issues/149)). In Download links,
  a video playlist and Site Grabber, only a click next to the box worked.
* **The window keeps its colours after the computer wakes up**
  ([#174](https://github.com/FortoGraphy/prism-download-manager/issues/174)). On Windows, the
  background behind the sidebar could switch to the system's light or dark mode instead of
  Prism's theme.
* **Browsers installed as snaps**
  ([#170](https://github.com/FortoGraphy/prism-download-manager/issues/170)): Brave, Chromium,
  Opera and Vivaldi from the Snap Store can't reach Prism. Settings → Browser integration now
  says so, and which package to install instead, rather than calling them not installed.
  Flatpak browsers get the same note.
* **Brazilian Portuguese**, thanks to AstralunaProject (PR #178)!
* **On macOS, Prism uses the Mac's words and keys**: Show in Finder, Get Info, the menu bar and
  ⌘ shortcuts, with ⌘⌫ to delete and ⌘I for the info. Thanks to katsi14 (PR #161)!
* A video index with offsets past the end of what a file can hold is now refused (PR #166), and
  SECURITY.md explains how to verify a download (PR #165). Thanks to Illumye!

## What's new in 1.2.8

* **Security: a site's cookies and password stay with that site**
  ([GHSA-gxhj-w822-gjmv](https://github.com/FortoGraphy/prism-download-manager/security/advisories/GHSA-gxhj-w822-gjmv)).
  When a server passed a download on to another server, such as a CDN, Prism's further
  connections to that server still carried the site's cookies and the user name and password
  you gave it. Now only the site itself gets them. Also fixed: the browser extension no longer
  fills in cookies of normal windows for a download from a private window, a Hugging Face token
  is sent only over https, FTP addresses with line breaks are refused, and a broken MP4 file can
  no longer crash Prism while it reads a video's index. Thanks to Vemast for the report and the
  fixes!
* **Hundreds of finished downloads no longer flood the desktop**
  ([#153](https://github.com/FortoGraphy/prism-download-manager/issues/153)): at most three
  Download complete windows, and three progress windows, are open at a time. The rest show in
  the list, with a few notifications instead of one each. On Linux a sound plays at most once a
  second.
* **Pick the video codec you prefer**
  ([#152](https://github.com/FortoGraphy/prism-download-manager/issues/152)): Settings → Video &
  streams → Preferred codec. AV1, VP9 or H.264 wins when a video offers several at the same
  quality; the quality itself doesn't change.
* **Two more languages** for the app, thanks to thuyetbn (PR #157) and EmitterLight (PR #158)!
* Every file of a release comes with a build provenance attestation, which
  `gh attestation verify <file> -R FortoGraphy/prism-download-manager` checks, and the release
  workflows run pinned versions of their actions. Thanks to Illumye (PRs #147 and #148)!

## What's new in 1.2.7

* **Security: only Prism's own extension can talk to Prism**
  ([GHSA-v59w-jfj8-7pf6](https://github.com/FortoGraphy/prism-download-manager/security/advisories/GHSA-v59w-jfj8-7pf6)).
  The browser helper also let in a Firefox extension with the ID Prism's extension used before
  1.1.6, an ID that belongs to someone else on Firefox Add-ons; the `.deb` and `.rpm` packages
  allowed only that ID. Now only Prism's extensions are let in, and the helper turns away
  anyone else even when an old manifest is still around. The helper also no longer tells the
  extension where Prism keeps its data (the path holds your account name). If you added the
  Firefox extension by hand before 1.1.6, install it from
  [Firefox Add-ons](https://addons.mozilla.org/firefox/addon/prism-download-manager/) instead.
  Thanks to Illumye for the careful report!
* **Downloading a part of a video no longer keeps the processor at 100 %**
  ([#135](https://github.com/FortoGraphy/prism-download-manager/issues/135)). The part is copied
  instead of encoded again, so it's also much faster; a video part may start up to a couple of
  seconds earlier, on the nearest keyframe.
* **Name videos after their artist, channel or date**
  ([#145](https://github.com/FortoGraphy/prism-download-manager/issues/145)): the name template in
  Settings → Video & streams understands `%(artist)s`, `%(uploader)s`, `%(channel)s`,
  `%(upload_date)s`, `%(playlist_index)s` and more, and fallbacks like `%(artist,uploader)s`.
  A title with a `/` keeps its whole name.
* **Make smaller works again with videos that have sound**
  ([#128](https://github.com/FortoGraphy/prism-download-manager/issues/128)) on recent ffmpeg
  builds. Thanks to burhanbty (PR #133)!
* **The browser and Prism no longer both download the same file**
  ([#130](https://github.com/FortoGraphy/prism-download-manager/issues/130),
  [#98](https://github.com/FortoGraphy/prism-download-manager/issues/98)). The extension now waits
  long enough for Prism to start, and Prism opens no dialog for a download the browser has
  already taken over.
* **File types you didn't pick stay in the browser**
  ([#137](https://github.com/FortoGraphy/prism-download-manager/issues/137)): a server's generic
  "binary file" type no longer makes the extension take a file whose type isn't in your list.
* **The video button** hides in fullscreen, also in embedded players
  ([#77](https://github.com/FortoGraphy/prism-download-manager/issues/77),
  [#87](https://github.com/FortoGraphy/prism-download-manager/issues/87),
  [#110](https://github.com/FortoGraphy/prism-download-manager/issues/110)), has a **×** that
  hides it for one video until you reload the page
  ([#81](https://github.com/FortoGraphy/prism-download-manager/issues/81)), fits its menu into
  small windows, and no longer appears over videos a page keeps hidden
  ([#66](https://github.com/FortoGraphy/prism-download-manager/issues/66)). Thanks to YosuaPWH
  (PR #103)!
* **Brave Beta, Dev and Nightly, and Brave Origin's channels** find Prism
  ([#132](https://github.com/FortoGraphy/prism-download-manager/issues/132)). Thanks to
  HousseinTlili (PR #139)!
* **Add URL and Download Links no longer stay above every window**
  ([#143](https://github.com/FortoGraphy/prism-download-manager/issues/143)) once you've used them,
  so you can copy links from another window.
* The toolbar fits in every language at narrow widths (thanks to burhanbty, PR #134), and the
  app's copyright line matches its MIT license (thanks to Illumye, PR #125). A security policy
  explains how to report a vulnerability privately (thanks to Illumye, PR #126).
* The browser extension's updates reach Chrome Web Store and Firefox Add-ons separately, after
  their review.

## What's new in 1.2.6

* **Drag a finished download into another app**
  ([#48](https://github.com/FortoGraphy/prism-download-manager/issues/48)): grab the file in the
  Download complete window and drop it into a chat, an e-mail or a folder (Windows and macOS).
  Thanks to ibtkir (PR #95)!
* **Hide the tray icon** in Settings → General or from the tray menu. The window then has a Quit
  button, and starting Prism again brings the window back. Thanks to karayelxyz (PR #60)!
* **Windows: the browser extension connects on every computer**
  ([#111](https://github.com/FortoGraphy/prism-download-manager/issues/111)). Prism's browser
  helper needed the Visual C++ Redistributable, and without it the extension said "Prism isn't
  reachable". Thanks to Googlezpay for spotting it, and to alensoji2005 for the detailed report!
* **Windows: the tray icon can be seen on a light taskbar**
  ([#118](https://github.com/FortoGraphy/prism-download-manager/issues/118)), and it follows a
  switch between light and dark at once.
* **A queue's stop time runs its finish action**
  ([#119](https://github.com/FortoGraphy/prism-download-manager/issues/119)): when the stop time
  ends a queue, the computer shuts down, sleeps or does whatever the queue is set to, as it does
  when the queue finishes. Stopping a queue by hand still runs nothing.
* **Files keep their type** ([#121](https://github.com/FortoGraphy/prism-download-manager/issues/121)):
  a file the browser named without an extension, like a `.webp` image, gets the extension of
  the type the server sends.
* **Playlists in 480p and 360p**, and a playlist starts at the preferred quality from Settings.
* **Windows: the Downloading window keeps its size**
  ([#102](https://github.com/FortoGraphy/prism-download-manager/issues/102)) as well as its place.

## What's new in 1.2.5

* **Pausing a big download no longer keeps the disk busy**
  ([#70](https://github.com/FortoGraphy/prism-download-manager/issues/70)). On Windows, pausing
  made the system write zeros over the whole rest of the file: minutes of full disk activity
  for a 10 GB file, with the download stuck between downloading and paused. Pause, Cancel and
  errors now stop at once. Thanks to FarrelF for the precise report!
* **Finished torrents let go of their files**
  ([#82](https://github.com/FortoGraphy/prism-download-manager/issues/82)). A finished torrent's
  files stayed open in Prism, so they couldn't be deleted, and a deleted file came back at the
  next start. Torrents finished with an older version are cleaned up too.
* **Encrypted HLS videos are put together**
  ([#80](https://github.com/FortoGraphy/prism-download-manager/issues/80)). Some AES-128
  streams (Gaia, other Brightcove players) encrypt the very start of the video too; Prism now
  decrypts it, so the video no longer fails at 100 % with "moov atom not found". Thanks to
  superflyin for the analysis!
* **Thai and other non-Latin file names stay readable**
  ([#91](https://github.com/FortoGraphy/prism-download-manager/issues/91)) when a download comes
  from Firefox or the server sends the name without encoding it.
* **Videos from the browser are named after their page**
  ([#59](https://github.com/FortoGraphy/prism-download-manager/issues/59)), not "1080p.mp4".
* **Rename a video before it downloads**: the Download video window has a file name field.
* **Settings search finds the settings themselves**
  ([#63](https://github.com/FortoGraphy/prism-download-manager/issues/63)), not only the names
  of the sections.
* **Right-click no longer opens the web view's menu**
  ([#62](https://github.com/FortoGraphy/prism-download-manager/issues/62)) with Back, Save as and
  Print. Text fields keep Cut, Copy and Paste.
* **Windows: the main window keeps its size**
  ([#53](https://github.com/FortoGraphy/prism-download-manager/issues/53)). It came back a little
  taller at every start until it reached under the taskbar; a window that already grew is fitted
  back on the screen. Thanks to karayelxyz for finding the cause (PR #61) and to Eerye!
* **Windows: dialogs open where you last put them**
  ([#92](https://github.com/FortoGraphy/prism-download-manager/issues/92)) instead of in the
  middle of the screen.
* **Waterfox** ([#51](https://github.com/FortoGraphy/prism-download-manager/issues/51)) works with
  the browser extension, and **Chrome Beta, Dev and Canary** on macOS and Linux find Prism.
  Thanks to vazw (PR #52) and rsmnarts (PR #90)!
* A paused download whose link expired in the meantime says so and offers *Refresh address*,
  instead of an HTTP error. Thanks to BiparJoy (PR #39)!
* The site grabber sends a site's cookies and password only to that site, not to other hosts the
  page links to. Thanks to vergiLgood1 (PR #38)!

## What's new in 1.2.4

* **Linux: Prism's window no longer stops updating when a download finishes**
  ([#41](https://github.com/FortoGraphy/prism-download-manager/issues/41)). Right when a download
  finished or failed, or a queue ended, the window could freeze until it was opened again. Those
  are the moments Prism plays a sound, which WebKitGTK played inside every open window. On Linux
  the sounds now play once, through the system's own player (PipeWire, PulseAudio or ALSA).
* **No more full disks when putting a video together**
  ([#49](https://github.com/FortoGraphy/prism-download-manager/issues/49)). Joining a video's
  picture and sound needs about as much free space again as the downloaded streams. Prism now
  checks before it starts and says how much is needed, instead of filling the disk. The
  downloaded streams stay, so *Retry* after making room only puts them together.
* **A system ffmpeg that doesn't run is replaced**
  ([#45](https://github.com/FortoGraphy/prism-download-manager/issues/45)). When the ffmpeg on
  your system is missing or doesn't start, Prism downloads its own before a video download, so
  the video doesn't stop at the end with "ffmpeg not found".
* The bottom corners of the download list are rounded like the rest of the window
  ([#47](https://github.com/FortoGraphy/prism-download-manager/issues/47)). Thanks to Eerye!

## What's new in 1.2.3

* **Simplified Chinese** ([#42](https://github.com/FortoGraphy/prism-download-manager/issues/42)).
  Prism now speaks 简体中文: it follows your system's language, or pick it in Settings › General ›
  Language. Thanks to jtyking for asking!
* **AI models in Tools.** The Hugging Face downloader is now also in the sidebar's *Tools*, next
  to *Convert* and *Make smaller*.
* **Prism's window on Linux**
  ([#36](https://github.com/FortoGraphy/prism-download-manager/issues/36),
  [#41](https://github.com/FortoGraphy/prism-download-manager/issues/41),
  [#44](https://github.com/FortoGraphy/prism-download-manager/issues/44)): since 1.1.8 the window
  could stay empty (KDE Plasma with Intel graphics, Hyprland with AMD, also under XWayland), be
  drawn only in parts, or stop updating, so a finished download still showed as downloading until
  the window was opened again. Prism no longer chooses WebKit's renderer: WebKitGTK picks it, as
  in 1.1.7. `WEBKIT_DISABLE_DMABUF_RENDERER` set by you still applies. Thanks to sxdot,
  Reno-Sifana, nckrkllkc and HaixueNiyi for the screenshots, videos and the A/B test!
* **A queue with nothing to download no longer runs its finishing action**
  ([#41](https://github.com/FortoGraphy/prism-download-manager/issues/41)). *Run now* on an empty
  queue put the computer to sleep (or shut it down) right away; now it only says that the queue
  has nothing left to download.
* **Videos with an old yt-dlp on Linux**
  ([#43](https://github.com/FortoGraphy/prism-download-manager/issues/43)). With a
  distribution's yt-dlp installed, every video stopped with "no such option: --js-runtimes".
  Prism now downloads its own current yt-dlp in that case (YouTube needs it), and without a
  connection leaves that option out so other sites still work.

## What's new in 1.2.2

* **Parts of videos download much faster.** *Only a part* had ffmpeg fetch the part over a single
  connection, which YouTube slows down. Prism now reads the index at the start of the video,
  downloads only the pieces around the part over several connections, and cuts it out on the
  exact frame. A minute of 1080p60 takes about 10 seconds instead of 25–30, and the difference
  grows with 4K and slower connections. A video without such an index (some sites) is cut the
  way it was before.
* **Updating on Windows no longer stops with an error.** With a browser open, the update could
  fail to replace the browser helper (`prism-native-host.exe`), which the browser starts again
  right after the installer stops it, and showed *Error opening file for writing*. The installer
  now moves the running helper aside and puts the new one in its place; the old copy is removed
  with the next update.
* Starting a queue could, rarely, mark it finished at once and leave its downloads waiting in a
  stopped queue.

## What's new in 1.2.1

* **The Download button next to a video opens the Download video window.** A quality picked in
  the browser's menu (or with right-click › Download with Prism on a video) now opens Prism's
  *Download video* window with that quality picked, so *Only a part*, the folder and the other
  options are there too. Before, it went to the plain *Download file* window. The window uses the
  browser tab's session, so age-restricted and members' videos work as before. With *Show the
  Download File dialog* off, the download still starts right away.

## What's new in 1.2.0

* **Convert and make smaller.** A new *Tools* section in the sidebar, *Convert to* and *Make
  smaller* in a finished download's menu, and two buttons in the *Download complete* window.
  * **Convert** pictures (also iPhone HEIC photos), music and videos: MP3, WAV, FLAC, M4A, JPG,
    PNG, WebP, MP4, WebM, GIF for short clips, or just the sound of a video as MP3. Several files
    at once can also be packed into a ZIP.
  * **Make smaller** pictures, music and videos to fit Discord (20 MB), e-mail (25 MB), WhatsApp
    (16 MB) or a size you choose. Before it starts, Prism shows the resulting size, resolution and
    quality, and says so when a file is too long to look good at that size. The result is checked
    and made again smaller if it came out too big.
  * The new file is saved next to the original, which stays as it is. Prism uses its own ffmpeg
    (downloaded on first use, like for videos).
* **Just a part of a video.** In the *Download video* window, choose *Only a part* and pick the
  start and end with the two handles or by typing the times, or click a chapter. Prism downloads
  only that part, cut exactly, as a video or as MP3.
* **What's inside a ZIP.** The *Download file* window shows the folders and files in a ZIP before
  you download it, reading only a few kilobytes from its end. One file can be downloaded on its
  own, without the rest of the archive.
* **Finished downloads show as finished**
  ([#41](https://github.com/FortoGraphy/prism-download-manager/issues/41)): a download that
  finished while the window was open could still look like it was downloading until the window was
  opened again. Thanks to nckrkllkc for the report!
* The sidebar fades out at its bottom edge when there's more below (Grabber, Trash).
* Cancelling a download and deleting its file is quicker: Prism no longer writes the file to disk
  first.
* The Chrome Web Store extension (1.1.0) keeps working as it is; nothing to update there.

### Prism 1.1.8

* Lists of links open once ([#37](https://github.com/FortoGraphy/prism-download-manager/issues/37)),
  Linux: WebKit's previous renderer against empty windows on KDE Plasma and memory given back after
  long downloads ([#36](https://github.com/FortoGraphy/prism-download-manager/issues/36),
  [#40](https://github.com/FortoGraphy/prism-download-manager/issues/40)), and *Hide the Dock icon*
  on the Mac ([#34](https://github.com/FortoGraphy/prism-download-manager/issues/34)).

### Prism 1.1.7

* AI models from Hugging Face ([#29](https://github.com/FortoGraphy/prism-download-manager/issues/29)),
  Turkish ([#31](https://github.com/FortoGraphy/prism-download-manager/issues/31)), Linux windows
  shown on creation ([#30](https://github.com/FortoGraphy/prism-download-manager/issues/30)), and a
  window background that matches the theme.

### Prism 1.1.6

* The light theme is fully light on Windows
  ([#21](https://github.com/FortoGraphy/prism-download-manager/issues/21)); Brave Origin connects on
  Linux and macOS; VK videos ([#25](https://github.com/FortoGraphy/prism-download-manager/issues/25));
  YouTube while signed in ([#23](https://github.com/FortoGraphy/prism-download-manager/pull/23)); the
  Firefox Add-ons ID.

### Prism 1.1.5

* Links to .torrent files open *Add torrent* instead of failing
  ([#20](https://github.com/FortoGraphy/prism-download-manager/issues/20)).

### Prism 1.1.4

* The window opens again on Linux
  ([#18](https://github.com/FortoGraphy/prism-download-manager/issues/18)).
* Lighter in the tray ([#11](https://github.com/FortoGraphy/prism-download-manager/issues/11)):
  after a minute there, Prism closes its window to free the web view's memory.
* Compact view (Settings › Appearance); magnet links and .torrent files open in Prism on Linux;
  with *Close button hides to the tray* off, the close button quits Prism.

### Prism 1.1.3

* Downloads from sites with a robot check (like softpedia.com) are left to the browser
  ([#14](https://github.com/FortoGraphy/prism-download-manager/issues/14)), and an error page is
  never saved as your file.
* *Remove downloads whose files were deleted* (Settings › General, off by default).

### Prism 1.1.2

* Arabic (the whole window mirrored right to left) and Indonesian: 8 languages now.
* Copied links without popups: turn off *Ask before adding copied links* in Settings › General.
* A fuller torrent window (category, queue, free space) and *Delete with files* asking once.

### Prism 1.1.1

* Czech, German, Spanish, French and Italian, besides English; Prism follows your system's
  language (Settings › General › Language).
* The portable version finds the browser extension again
  ([#12](https://github.com/FortoGraphy/prism-download-manager/issues/12)); torrents with several
  files get their own folder; Start minimized and starting with the computer keep Prism in the
  tray; Zen and Firefox with new profiles connect on Linux; the rpm works with RPM Fusion's ffmpeg
  ([#10](https://github.com/FortoGraphy/prism-download-manager/issues/10)).

## Downloads

| Your system | File |
|---|---|
| Windows 10 / 11 | `Prism_1.1.7_x64-setup.exe` (recommended) · `Prism_1.1.7_x64_en-US.msi` (all users) · `Prism-1.1.7-windows-x64-portable.zip` |
| macOS — Apple Silicon | `Prism_1.1.7_aarch64.dmg` |
| macOS — Intel | `Prism_1.1.7_x64.dmg` |
| Ubuntu / Debian / Mint | `Prism_1.1.7_amd64.deb` |
| Fedora / openSUSE | `Prism-1.1.7-1.x86_64.rpm` |
| Any Linux | `Prism_1.1.7_amd64.AppImage` |
| Browser extension | [Chrome Web Store](https://chromewebstore.google.com/detail/prism-download-manager/mmcdeiglkbfbicdjboocmhehodogilfl) (Chrome, Edge, Brave, Opera, Vivaldi) · `prism-firefox.zip` (Firefox) |

Step-by-step guides: [installing Prism](https://github.com/FortoGraphy/prism-download-manager/blob/main/docs/guide/installation.md) ·
[installing the browser extension](https://github.com/FortoGraphy/prism-download-manager/blob/main/docs/guide/browser-extension.md).
Verify downloads with `SHA256SUMS.txt`.

## What's inside

* **Multi-connection engine** written in Rust: up to 32 connections per file, dynamic
  segmentation (a freed connection splits the largest remaining range), automatic
  detection of server connection limits, writes straight into the final file.
* **Resume that survives crashes**: pause, quit, lose power — Prism continues where it
  stopped and validates the file against the server.
* **Browser integration**: click a download link and Prism takes over. A *Download video*
  button over video players, a popup listing every stream on the page, right-click menus.
* **Video and audio**: YouTube and every site yt-dlp supports. Choose **MP4 + quality** (up
  to 8K/HDR) or **MP3 only**. Subtitles, chapters, thumbnails, SponsorBlock.
* **More protocols**: FTP/FTPS, HLS and DASH streams, BitTorrent and magnet links.
* **Organisation**: categories, queues with schedules and speed limits, actions when a
  queue finishes (sleep, shut down…), site grabber, batch downloads, clipboard monitor.
* **AI models from Hugging Face**: by name, link or search, the right files picked for you,
  checked by SHA-256.
* **Liquid-glass UI** with dark and light themes, six accent colours and a mini window.

## Known limitations

* The installers are **not code-signed** (signing certificates are paid):
  * Windows SmartScreen: click **More info → Run anyway**.
  * macOS: run `xattr -dr com.apple.quarantine /Applications/Prism.app` once (or System
    Settings → Privacy & Security → **Open Anyway**). In-app updates don't need this again.
* Firefox: Prism isn't in Firefox Add-ons yet. Its extension is loaded by hand, and Firefox
  keeps unsigned add-ons only until restart, except in Developer Edition / Nightly / ESR.
* macOS builds are produced by CI and tested there; feedback from real Macs is very welcome.
* Flatpak browsers on Linux can't talk to native apps (a browser sandbox limitation) — use
  the deb/rpm version of your browser.

Found a bug? [Open an issue](https://github.com/FortoGraphy/prism-download-manager/issues/new/choose).
Like Prism? A ⭐ helps a lot.
