//! Prism Send and another app of the LocalSend protocol: a stand-in written after the public
//! description of the protocol, so the two don't share their mistakes.

use super::*;
use std::sync::{Arc, Mutex};

#[path = "../../examples/common/localsend.rs"]
#[allow(dead_code)]
mod localsend;
use localsend::{Answer, LocalSend, Options};

struct Phone {
    app: LocalSend,
    folder: PathBuf,
    said: Arc<Mutex<Vec<serde_json::Value>>>,
    _dir: tempfile::TempDir,
}

async fn phone(https: bool, shows_certificate: bool) -> Phone {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("LocalSend");
    let said = Arc::new(Mutex::new(Vec::new()));
    let (s, options) = (
        said.clone(),
        Options {
            alias: "Quick Pear".into(),
            port: 0,
            folder: folder.clone(),
            https,
            shows_certificate,
        },
    );
    let app = LocalSend::start(options, move |v| s.lock().unwrap().push(v));
    Phone {
        app: app.await.unwrap(),
        folder,
        said,
        _dir: dir,
    }
}

impl Phone {
    fn said(&self, kind: &str) -> usize {
        let said = self.said.lock().unwrap();
        said.iter().filter(|v| v["type"] == kind).count()
    }
}

/// Every way LocalSend may be set up: encrypted or not, with its certificate shown or not.
const SETUPS: [(bool, bool); 3] = [(true, true), (true, false), (false, false)];

fn trip(dir: &Path) -> Vec<PathBuf> {
    let trip = dir.join("Výlet 🏔");
    write(&trip.join("den 1").join("a.jpg"), &noise(3_000_000, 1));
    write(&trip.join("empty.bin"), b"");
    for n in 0..30 {
        write(&trip.join(format!("{n}.txt")), n.to_string().as_bytes());
    }
    // Over Prism's own limit for parts: another app gets it in one piece.
    let film = dir.join("film.mkv");
    write(&film, &noise(33 << 20, 2));
    vec![trip, film]
}

fn same(from: &Path, to: &Path) {
    assert!(sha(&from.join("film.mkv")) == sha(&to.join("film.mkv")));
    let (from, to) = (from.join("Výlet 🏔"), to.join("Výlet 🏔"));
    assert!(sha(&from.join("den 1").join("a.jpg")) == sha(&to.join("den 1").join("a.jpg")));
    assert_eq!(std::fs::read(to.join("empty.bin")).unwrap(), b"");
    for n in 0..30 {
        let text = std::fs::read_to_string(to.join(format!("{n}.txt"))).unwrap();
        assert_eq!(text, n.to_string());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prism_sends_to_localsend() {
    for (https, shows) in SETUPS {
        let mut a = node("Pink Beam", |_| {}).await;
        let p = phone(https, shows).await;
        let dev = a
            .svc
            .add_device(&format!("127.0.0.1:{}", p.app.port()))
            .await
            .unwrap();
        assert_eq!(
            (dev.alias.as_str(), dev.prism, dev.https),
            ("Quick Pear", false, https)
        );
        let src = tempfile::tempdir().unwrap();
        let items: Vec<_> = trip(src.path()).into_iter().map(SendItem::Path).collect();
        let send = |a: &Node, items| {
            a.svc
                .send(std::slice::from_ref(&dev.id), items)
                .unwrap()
                .remove(0)
        };
        let id = send(&a, items);
        let t = a.transfer_over(&id).await;
        assert_eq!((t.state, t.error), (TransferState::Done, None));
        assert_eq!((t.file_count, t.done), (33, t.total));
        same(src.path(), &p.folder);
        assert_eq!((p.said("broken"), p.said("done")), (0, 1));

        let id = send(&a, vec![SendItem::Text("ahoj".into())]);
        assert_eq!(a.transfer_over(&id).await.state, TransferState::Done);
        assert_eq!(p.said("message"), 1);

        // It takes only some, none, or wants its PIN first.
        let ten = src.path().join("Ten");
        for n in 0..10 {
            write(&ten.join(format!("{n}.txt")), b"x");
        }
        p.app.answer(Answer::Some, Duration::ZERO);
        let id = send(&a, vec![SendItem::Path(ten.clone())]);
        let t = a.transfer_over(&id).await;
        let skipped = t
            .files
            .iter()
            .filter(|f| f.state == FileState::Skipped)
            .count();
        assert_eq!((t.state, t.done, skipped), (TransferState::Done, 5, 5));
        p.app.answer(Answer::No, Duration::ZERO);
        let id = send(&a, vec![SendItem::Path(ten.clone())]);
        assert_eq!(a.transfer_over(&id).await.state, TransferState::Declined);
        p.app.answer(Answer::Yes, Duration::ZERO);
        p.app.pin(Some("246810".into()));
        let id = send(&a, vec![SendItem::Path(ten)]);
        for (pin, wrong_before) in [("1", false), ("246810", true)] {
            let wrong = a
                .wait("the question for the PIN", |e| match e {
                    SendEvent::NeedPin { wrong, .. } => Some(*wrong),
                    _ => None,
                })
                .await;
            assert_eq!(wrong, wrong_before);
            a.svc.provide_pin(&id, Some(pin.into()));
        }
        let t = a.transfer_over(&id).await;
        assert_eq!((t.state, t.done), (TransferState::Done, 10));
        assert!(leftovers(&p.folder).is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn localsend_sends_to_prism() {
    for (https, shows) in SETUPS {
        let mut b = node("Blue Beam", |_| {}).await;
        let p = phone(https, shows).await;
        let to = format!("127.0.0.1:{}", b.port());
        let src = tempfile::tempdir().unwrap();
        let paths = trip(src.path());
        let send = |paths: Vec<PathBuf>, pin: Option<&'static str>| {
            let (app, to) = (p.app.clone(), to.clone());
            tokio::spawn(async move { app.send(&to, &paths, pin).await })
        };
        let sent = send(paths.clone(), None);
        let r = b.request().await;
        assert_eq!((r.device.alias.as_str(), r.file_count), ("Quick Pear", 33));
        // Proven only by the certificate it showed.
        assert_eq!(r.verified, https && shows);
        b.svc.respond(&r.id, true, None);
        let t = b.transfer_over(&r.id).await;
        assert_eq!((t.state, t.error), (TransferState::Done, None));
        assert_eq!(t.done, t.total);
        sent.await.unwrap().unwrap();
        same(src.path(), &b.folder);
        assert!(leftovers(&b.folder).is_empty());

        p.app.text(&to, "ahoj 👋", None).await.unwrap();
        assert_eq!(b.svc.history()[0].text.as_deref(), Some("ahoj 👋"));

        // Refused, and a PIN of this device.
        let one = src.path().join("one.txt");
        write(&one, b"1");
        let sent = send(vec![one.clone()], None);
        let r = b.request().await;
        b.svc.respond(&r.id, false, None);
        let how = sent.await.unwrap();
        assert!(!b.folder.join("one.txt").exists(), "{how:?}");
        let mut c = b.cfg.clone();
        c.pin = Some("1234".into());
        b.svc.set_config(c);
        let how = send(vec![one.clone()], None).await.unwrap();
        assert!(b.svc.pending_request().is_none(), "{how:?}");
        let sent = send(vec![one], Some("1234"));
        let r = b.request().await;
        b.svc.respond(&r.id, true, None);
        assert_eq!(b.transfer_over(&r.id).await.state, TransferState::Done);
        sent.await.unwrap().unwrap();
        assert_eq!(std::fs::read(b.folder.join("one.txt")).unwrap(), b"1");
    }
}
