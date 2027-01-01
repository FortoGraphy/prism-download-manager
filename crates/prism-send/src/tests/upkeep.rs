//! What runs beside the transfers: the disk, the lists that grow, the saved history.

use super::*;
use crate::fsutil::slow;
use crate::service::{MAX_DEVICES, OVER_KEPT};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

fn texts(h: &[HistoryEntry]) -> Vec<&str> {
    h.iter().filter_map(|h| h.text.as_deref()).collect()
}

fn blue_beam() -> PeerRef {
    PeerRef {
        id: "p".into(),
        alias: "Blue Beam".into(),
        device_type: DeviceType::Mobile,
        prism: true,
    }
}

/// A file has the name of a folder that is sent: that folder can't be made, the rest arrives,
/// and both sides know soon.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_that_cannot_be_made_is_said() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |c| c.favourites = vec![a.fingerprint()]).await;
    let to = a.add(&b).await.id;
    let src = tempfile::tempdir().unwrap();
    let trip = src.path().join("Trip");
    write(&trip.join("a.jpg"), b"a");
    write(&trip.join("b.jpg"), b"b");
    let single = src.path().join("single.txt");
    write(&single, b"here");
    write(&b.folder.join("Trip"), b"a file of the user's");
    let clock = Instant::now();
    let items = vec![SendItem::Path(trip.clone()), SendItem::Path(single)];
    let id = a
        .svc
        .send(std::slice::from_ref(&to), items)
        .unwrap()
        .remove(0);
    let out = a.transfer_over(&id).await;
    assert_eq!(
        (out.state, out.error.as_deref()),
        (TransferState::Partial, Some("otherDeviceError"))
    );
    let over = |e: &SendEvent| match e {
        SendEvent::Transfer(t) if t.state.is_over() => Some(t.clone()),
        _ => None,
    };
    let inc = b.wait("the end", over).await;
    assert_eq!(
        (inc.state, inc.error.as_deref()),
        (TransferState::Partial, Some("cannotSave"))
    );
    let failed = |t: &TransferInfo| {
        t.files
            .iter()
            .filter(|f| f.state == FileState::Failed)
            .count()
    };
    assert_eq!((failed(&inc), inc.done), (2, 4));
    assert!(
        clock.elapsed() < Duration::from_secs(20),
        "{:?}",
        clock.elapsed()
    );
    assert_eq!(std::fs::read(b.folder.join("single.txt")).unwrap(), b"here");

    // Nothing at all can be saved.
    let mut c = b.cfg.clone();
    c.folder = b.folder.join("Trip");
    b.svc.set_config(c);
    let id = a
        .svc
        .send(&[to], vec![SendItem::Path(trip)])
        .unwrap()
        .remove(0);
    assert_eq!(a.transfer_over(&id).await.state, TransferState::Failed);
    let inc = b.wait("the end", over).await;
    assert_eq!(
        (inc.state, inc.error.as_deref()),
        (TransferState::Failed, Some("cannotSave"))
    );
    assert!(b.svc.inner.st.lock().incoming.is_none());
}

/// The screen asks for its lists and answers on its own thread: a slow disk doesn't stop it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_screen_does_not_wait_for_a_slow_disk() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    slow::make(&b.folder, Duration::from_millis(700));
    let to = a.add(&b).await.id;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("Many");
    for n in 0..6 {
        write(&dir.join(format!("{n}.txt")), b"x");
    }
    let svc = Arc::new(b.svc);
    let (screen, over) = (svc.clone(), Arc::new(AtomicBool::new(false)));
    let o = over.clone();
    let screen = std::thread::spawn(move || {
        let mut longest = Duration::ZERO;
        while !o.load(Ordering::SeqCst) {
            let t = Instant::now();
            screen.transfers();
            screen.devices();
            if let Some(r) = screen.pending_request() {
                screen.respond(&r.id, true, None);
            }
            longest = longest.max(t.elapsed());
            std::thread::sleep(Duration::from_millis(3));
        }
        longest
    });
    let id = a
        .svc
        .send(&[to], vec![SendItem::Path(dir)])
        .unwrap()
        .remove(0);
    let t = a.transfer_over(&id).await;
    over.store(true, Ordering::SeqCst);
    let longest = screen.join().unwrap();
    assert_eq!(t.state, TransferState::Done, "{:?}", t.error);
    assert!(
        longest < Duration::from_millis(500),
        "the screen stood for {longest:?}"
    );
    b.svc = SendService::new();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transfers_that_are_over_do_not_pile_up() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let to = a.add(&b).await.id;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("Many");
    for n in 0..350 {
        write(&dir.join(format!("{n}.txt")), b"xy");
    }
    // The oldest one waits for its answer all the time.
    let waiting = a
        .svc
        .send(std::slice::from_ref(&to), vec![SendItem::Path(dir)])
        .unwrap()
        .remove(0);
    let r = b.request().await;
    let mut last = String::new();
    for _ in 0..OVER_KEPT + 20 {
        let gone = SendItem::Path(src.path().join("gone.txt"));
        last = a
            .svc
            .send(std::slice::from_ref(&to), vec![gone])
            .unwrap()
            .remove(0);
        a.transfer_over(&last).await;
    }
    let list = a.svc.transfers();
    assert_eq!(list.len(), OVER_KEPT + 1);
    assert_eq!((&list[0].id, &list[OVER_KEPT].id), (&waiting, &last));
    b.svc.respond(&r.id, true, None);
    let t = a.transfer_over(&waiting).await;
    assert_eq!((t.state, t.done), (TransferState::Done, 700));
    // What it showed at its end is still there, without a counter for each file.
    let st = a.svc.inner.st.lock();
    assert_eq!((st.transfers.len(), st.order.len()), (OVER_KEPT, OVER_KEPT));
    let t = &st.transfers[&waiting];
    assert!(t.file_done.is_empty());
    assert!(
        t.info
            .files
            .iter()
            .all(|f| f.done == 2 && f.state == FileState::Done)
    );
    drop(st);
    assert_eq!(b.svc.transfers()[0].files.len(), 300);
}

/// Anybody can make hundreds of certificates. They push out each other, not the others.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_address_with_many_certificates_does_not_push_the_others_out() {
    let b = node("Blue Beam", |c| c.favourites = vec!["FAVOURITE".into()]).await;
    let device = |id: &str, ip: &str| Device {
        id: id.into(),
        alias: id.into(),
        model: None,
        device_type: DeviceType::Mobile,
        ip: ip.into(),
        port: 1,
        https: true,
        fingerprint: id.into(),
        verified: true,
        prism: true,
        favourite: false,
        manual: false,
        last_seen: now_ms(),
    };
    let add = |d: Device| b.svc.inner.upsert_device(d);
    add(device("FAVOURITE", "10.0.0.1"));
    for n in 0..30 {
        add(device(&format!("FRIEND{n}"), &format!("10.0.0.{}", n + 2)));
    }
    for n in 0..1_000 {
        add(device(&format!("MADE UP {n}"), "10.0.0.99"));
    }
    let list = b.svc.devices();
    let count = |name: &str| list.iter().filter(|d| d.alias.starts_with(name)).count();
    assert_eq!(list.len(), MAX_DEVICES);
    assert_eq!((count("FAVOURITE"), count("FRIEND")), (1, 30));
    // A newcomer still gets in.
    add(device("NEW", "10.0.0.50"));
    assert!(b.svc.devices().iter().any(|d| d.alias == "NEW"));
    assert_eq!(b.svc.devices().len(), MAX_DEVICES);
}

/// A phone knows its favourites (they stay in the list), and still asks about their files.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_favourite_can_ask_too() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |c| {
        c.favourites = vec![a.fingerprint()];
        c.always_ask = true;
    })
    .await;
    let to = a.add(&b).await.id;
    assert!(b.svc.devices()[0].favourite);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.txt"), b"a");
    let id = a
        .svc
        .send(&[to], vec![SendItem::Path(src.path().join("a.txt"))])
        .unwrap()
        .remove(0);
    let r = b.request().await;
    assert!(b.svc.pending_request().is_some());
    b.svc.respond(&r.id, false, None);
    assert_eq!(a.transfer_over(&id).await.state, TransferState::Declined);
}

/// The history is there but can't be read right now: it isn't taken for an empty one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_history_that_cannot_be_read_is_not_written_over() {
    let mut a = node("Pink Beam", |_| {}).await;
    a.svc.inner.message("1".into(), &blue_beam(), "old");
    a.svc.stop().await;
    a.svc = SendService::new();
    a.rx = a.svc.subscribe();
    let path = a.cfg.data_dir.join("send").join("history.json");
    let aside = path.with_extension("aside");
    // Nobody can read a folder like a file; this works on every system.
    std::fs::rename(&path, &aside).unwrap();
    std::fs::create_dir(&path).unwrap();
    a.svc.start(a.cfg.clone()).await.unwrap();
    a.svc.inner.message("2".into(), &blue_beam(), "new");
    assert_eq!(texts(&a.svc.history()), ["new"]);
    // Leaving the screen and coming back loses nothing either.
    a.svc.stop().await;
    a.svc.start(a.cfg.clone()).await.unwrap();
    assert_eq!(texts(&a.svc.history()), ["new"]);

    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&aside, &path).unwrap();
    // On its own after a while. It's said once the file has it: the list knows a moment before.
    a.wait("the old line", |e| match e {
        SendEvent::History(h) => (h.len() == 2).then_some(()),
        _ => None,
    })
    .await;
    assert_eq!(texts(&a.svc.history()), ["new", "old"]);
    let saved =
        || -> Vec<HistoryEntry> { serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap() };
    assert_eq!(texts(&saved()), ["new", "old"]);
    a.svc.inner.message("3".into(), &blue_beam(), "newest");
    assert_eq!(texts(&saved()), ["newest", "new", "old"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_history_cleared_unread_stays_cleared() {
    let mut a = node("Pink Beam", |_| {}).await;
    a.svc.inner.message("1".into(), &blue_beam(), "old");
    a.svc.stop().await;
    a.svc = SendService::new();
    let path = a.cfg.data_dir.join("send").join("history.json");
    let aside = path.with_extension("aside");
    std::fs::rename(&path, &aside).unwrap();
    std::fs::create_dir(&path).unwrap();
    a.svc.start(a.cfg.clone()).await.unwrap();
    a.svc.clear_history();
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&aside, &path).unwrap();
    a.svc.inner.message("2".into(), &blue_beam(), "new");
    a.svc.stop().await;
    a.svc.start(a.cfg.clone()).await.unwrap();
    assert_eq!(texts(&a.svc.history()), ["new"]);
}

/// "Another app is using its network port" is said only when one does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_port_is_called_taken_only_when_it_is() {
    use crate::service::{bind_port, cannot_listen};
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let here = std::net::Ipv4Addr::LOCALHOST;
    // Another one is found.
    let (_l, other) = bind_port(here, port).await.unwrap();
    assert_ne!(other, port);
    // The last port there is, taken by somebody.
    let _last = std::net::TcpListener::bind("127.0.0.1:65535");
    let e = bind_port(here, 65535).await.unwrap_err();
    assert_eq!(cannot_listen(&e), "portBusy");
    // An address this computer doesn't have (TEST-NET-3).
    let e = bind_port([203, 0, 113, 1].into(), port).await.unwrap_err();
    assert_eq!(cannot_listen(&e), "startFailed");
    // Too many open files: of this app, of the whole system.
    let codes: &[i32] = if cfg!(windows) {
        &[10024, 10055]
    } else {
        &[24, 23]
    };
    for code in codes {
        let e = std::io::Error::from_raw_os_error(*code);
        assert_eq!(cannot_listen(&e), "startFailed", "{e}");
    }
}

/// A phone with nothing on the way looks around every two seconds. A transfer is followed as
/// closely as on a PC, from its first moment to its last.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_calm_one_rests_until_something_is_on_the_way() {
    let pc = node("PC", |_| {}).await;
    let mut a = node("Pink Beam", |c| c.calm = true).await;
    let mut b = node("Blue Beam", |c| c.calm = true).await;
    let to = a.add(&b).await.id;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let ticks = |n: &Node| n.svc.inner.ticks.load(Ordering::Relaxed);
    let (was, pc_was) = (ticks(&b), ticks(&pc));
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(ticks(&b) - was <= 3, "{}", ticks(&b) - was);
    assert!(ticks(&pc) - pc_was >= 8, "{}", ticks(&pc) - pc_was);

    let src = tempfile::tempdir().unwrap();
    let file = src.path().join("big.bin");
    write(&file, &noise(64 << 20, 5));
    let id = a
        .svc
        .send(
            std::slice::from_ref(&to),
            vec![SendItem::Path(file.clone())],
        )
        .unwrap()
        .remove(0);
    let ask = b.request().await;
    // A busy computer looks less often, but at both alike.
    let (was, pc_was) = (ticks(&b), ticks(&pc));
    tokio::time::sleep(Duration::from_secs(2)).await;
    let (asked, on_pc) = (ticks(&b) - was, ticks(&pc) - pc_was);
    assert!(2 * asked >= on_pc, "{asked}, on the PC {on_pc}");
    b.svc.respond(&ask.id, true, None);
    let out = a.transfer_over(&id).await;
    assert_eq!(out.state, TransferState::Done);
    assert_eq!(sha(&b.folder.join("big.bin")), sha(&file));
}
