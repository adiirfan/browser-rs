//! The service as the iOS app uses it: commands in, events out.

use std::{
    path::Path,
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use jellytorrent::{
    Config, Engine,
    service::{Event, Service},
};

fn config(folder: &Path, state: &Path) -> Config {
    Config { dht: false, trackers: false, ..Config::new(folder.to_path_buf(), state.to_path_buf()) }
}

fn service(folder: &Path, state: &Path) -> (Service, Receiver<Event>) {
    let (tx, rx) = channel();
    let s = Service::new(config(folder, state), Duration::from_millis(300), move |e| {
        let _ = tx.send(e);
    });
    (s, rx)
}

/// A tracker that tells everyone the only person is on [peer]. Answers with its magnet part.
fn tracker(peer: u16) -> String {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let _ = c.read(&mut [0u8; 4096]);
            let mut body = b"d8:intervali1800e5:peers6:\x7f\0\0\x01".to_vec();
            body.extend_from_slice(&peer.to_be_bytes());
            body.push(b'e');
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = c.write_all(&body);
        }
    });
    format!("&tr=http%3A%2F%2F127.0.0.1%3A{port}%2Fannounce")
}

fn until<T>(rx: &Receiver<Event>, what: &str, mut f: impl FnMut(&Event) -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let Ok(e) = rx.recv_timeout(left) else { break };
        if let Some(v) = f(&e) {
            return v;
        }
    }
    panic!("never happened: {what}");
}

fn list(e: &Event) -> Option<Vec<serde_json::Value>> {
    match e {
        Event::Stats { json, .. } => serde_json::from_str(json).ok(),
        _ => None,
    }
}

/// A .torrent on disk nobody has: it stays unfinished.
fn lonely_torrent(dir: &Path) -> String {
    let file = dir.join("source.bin");
    std::fs::write(&file, vec![7u8; 1_000_000]).unwrap();
    let path = dir.join("source.torrent");
    std::fs::write(&path, jellytorrent::create_torrent_for(&file).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn service_adds_pauses_resumes_and_removes() {
    let tmp = tempfile::tempdir().unwrap();
    let (s, rx) = service(&tmp.path().join("down"), &tmp.path().join("state"));
    s.add(lonely_torrent(tmp.path()));
    until(&rx, "added", |e| matches!(e, Event::Message(m) if m == "Torrent added: source.bin").then_some(()));
    let state = |want: &'static str| {
        move |e: &Event| list(e).filter(|l| l.len() == 1 && l[0]["state"] == want).map(|_| ())
    };
    until(&rx, "live", state("live"));
    s.pause(0);
    until(&rx, "paused", state("paused"));
    s.resume(0);
    until(&rx, "live again", state("live"));
    s.remove(0, false);
    until(&rx, "removed", |e| list(e).filter(|l| l.is_empty()).map(|_| ()));
}

#[test]
fn service_stops_in_the_background_and_carries_on_after() {
    let tmp = tempfile::tempdir().unwrap();
    let (s, rx) = service(&tmp.path().join("down"), &tmp.path().join("state"));
    s.add(lonely_torrent(tmp.path()));
    until(&rx, "live", |e| list(e).filter(|l| l.len() == 1 && l[0]["state"] == "live").map(|_| ()));
    s.background();
    until(&rx, "suspended", |e| matches!(e, Event::Suspended).then_some(()));
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_err(), "still running in the background");
    s.foreground();
    // Not left paused by the stop
    until(&rx, "live again", |e| list(e).filter(|l| l.len() == 1 && l[0]["state"] == "live").map(|_| ()));
}

#[test]
fn service_asks_again_for_a_magnet_cut_off_by_the_background() {
    let tmp = tempfile::tempdir().unwrap();
    let (tx, rx) = channel();
    let cfg = Config { trackers: true, ..config(&tmp.path().join("down"), &tmp.path().join("state")) };
    let s = Service::new(cfg, Duration::from_millis(300), move |e| {
        let _ = tx.send(e);
    });
    // Someone who can answer it, only started later
    let share = tmp.path().join("share");
    std::fs::create_dir_all(&share).unwrap();
    std::fs::write(share.join("late.bin"), vec![3u8; 600_000]).unwrap();
    let torrent = jellytorrent::create_torrent_for(&share.join("late.bin")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let seeder = Config { port, ..config(&share, &tmp.path().join("seed")) };
    let e = Engine::start(seeder.clone()).unwrap();
    let hash = e.add_bytes(&torrent).unwrap().info_hash;
    e.stop();

    s.add(format!("magnet:?xt=urn:btih:{hash}{}", tracker(port)));
    std::thread::sleep(Duration::from_secs(1));
    s.background();
    until(&rx, "suspended", |e| matches!(e, Event::Suspended).then_some(()));
    let _seeder = Engine::start(seeder).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    s.foreground();
    until(&rx, "added", |e| match e {
        Event::Message(m) if m == "Torrent added: late.bin" => Some(()),
        Event::Message(m) => panic!("{m}"),
        _ => None,
    });
}

#[test]
fn service_starts_by_itself_only_with_an_unfinished_download() {
    let tmp = tempfile::tempdir().unwrap();
    let (down, state) = (tmp.path().join("down"), tmp.path().join("state"));
    let (_idle, rx) = service(&down, &state);
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_err(), "started with nothing to do");

    let (s, rx) = service(&down, &state);
    s.add(lonely_torrent(tmp.path()));
    until(&rx, "live", |e| list(e).filter(|l| l.len() == 1 && l[0]["state"] == "live").map(|_| ()));
    s.background();
    until(&rx, "suspended", |e| matches!(e, Event::Suspended).then_some(()));

    let (s2, rx2) = service(&down, &state);
    until(&rx2, "carried on by itself", |e| list(e).filter(|l| l.len() == 1).map(|_| ()));
    s2.pause(0);
    until(&rx2, "paused", |e| list(e).filter(|l| l[0]["state"] == "paused").map(|_| ()));
    s2.background();
    until(&rx2, "suspended", |e| matches!(e, Event::Suspended).then_some(()));
    let (_s3, rx3) = service(&down, &state);
    assert!(rx3.recv_timeout(Duration::from_secs(2)).is_err(), "started for a paused download");
}

#[test]
fn service_answers_background_when_it_never_ran() {
    let tmp = tempfile::tempdir().unwrap();
    let (s, rx) = service(&tmp.path().join("down"), &tmp.path().join("state"));
    s.background();
    until(&rx, "suspended", |e| matches!(e, Event::Suspended).then_some(()));
}
