# prism-send

Prism Send: files, folders and text to nearby devices on the same network, over HTTPS, speaking the open [LocalSend protocol](https://github.com/localsend/protocol) (v2). `SendService` is the whole service; the desktop app (`app/src-tauri/src/send.rs`) and the phones (`crates/prism-mobile/src/send.rs`) sit on top of it.

## Trying it against another device

Two programs in `examples/` play the other device. Both listen on 127.0.0.1 only, so nobody else in the network sees them.

| Program | What it is | Port |
|---|---|---|
| `peer` | another Prism | 53390 |
| `localsend` | a stand-in for the LocalSend app, written after the public description of the protocol, not after our code | 53392 |

```sh
cargo run -p prism-send --example peer -- 53390 C:/tmp/peer "Blue Beam" --control 53391
cargo run -p prism-send --example localsend -- 53392 C:/tmp/localsend "Pixel" --control 53395
```

The arguments are the port, the folder for received files and the name; all can be left out. More options: `peer --pin 1234`; `localsend --http` (encryption turned off) and `--certificate` (shows its certificate when it sends, like newer versions).

They say what happens as JSON lines. Commands are typed into them, or sent to the control port, also by a test that runs on the phone:

```sh
curl -H "x-peer: 1" -d "make 127.0.0.1:53400 1 200M" http://127.0.0.1:53391/
curl -H "x-peer: 1" "http://127.0.0.1:53391/?after=0"
```

The second one returns the events so far; each has its number `n`, `after` leaves out the first ones. Without the header `x-peer` the answer is 403 (pages in the browser of this computer can't give commands).

### Where the phone is

| | The phone reaches the PC at | The PC reaches the phone at |
|---|---|---|
| Android emulator | `127.0.0.1:53390` after `adb reverse tcp:53390 tcp:53390`, or `10.0.2.2:53390` | `127.0.0.1:53400` after `adb forward tcp:53400 tcp:53317` |
| iPhone simulator (isim in WSL, or on a Mac) | `127.0.0.1:53390` | `127.0.0.1:53317` |

Announcements don't get through to an emulator: add the device by its address, on the phone or with the first `send` from the PC. Use `adb reverse` rather than `10.0.2.2` when the PC sends too: a device that sends is known by the address it came from, and inside the emulator that is 127.0.0.1. With several emulators use `adb -s <serial>` and another port than 53400 for each. The phone listens on 53317 unless another app has it (`SendStatus.addresses` says so).

### Commands of `peer`

| Command | |
|---|---|
| `send <address> <path>` | a file or a folder |
| `text <address> <text>` | a text |
| `make <address> <count> <size>` | makes test files and sends them: one film, or many pictures in folders (`make 127.0.0.1:53400 3000 2K`) |
| `give-pin <pin>` | the PIN the phone asks for |
| `answer yes`, `no` or `ask`, then seconds | what happens to requests from the phone, and after how long: `answer yes 5` |
| `accept`, `decline` | the waiting request, after `answer ask` |
| `pin <pin>`, `pin off` | the PIN the phone has to give |
| `cancel` | everything that is on its way, in both directions |
| `net cut`, `net ok` | every connection breaks and none works, until `ok` |
| `net hang` | nothing passes and nobody is told, as when a phone walks out of the Wi-Fi |
| `net half-open` | the open connections end only for the side that opened them; new ones work |
| `net lose-answers` | the open connections end instead of answering; new ones work |
| `net <state> after <size>` | the same in the middle of a transfer: `net cut after 5M` |
| `net slow <size>`, `net fast` | bytes per second of each connection, to have time to look |
| `files` | received files with SHA-256 |
| `state` | devices, transfers and the waiting request |
| `quit`, `vanish` | ends, with or without telling the other side |

`localsend` knows `send`, `send-pin <pin> <address> <path>`, `text`, `make`, `answer yes`, `no`, `some` (every second file) or `never`, `pin`, `files` and `quit`. It answers `send` when the transfer is over, with how it ended.

What the stand-in doesn't have: announcements, the first version of the protocol, and sharing by a link (Prism doesn't offer it either).

`examples/common/cable.rs` (the network that breaks) and `examples/common/localsend.rs` are also used by this crate's tests.
