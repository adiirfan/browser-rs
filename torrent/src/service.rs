//! Runs the engine for an app that the system freezes in the background (iOS).
//!
//! One thread owns the engine. The app sends it commands that never block, and
//! gets lists and messages back through a callback. A frozen app loses its
//! connections, so the engine is stopped shortly after the app leaves the
//! screen and started again when it returns.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{Config, Engine, Stat};

pub enum Event {
    /// The torrent list as JSON, sent about once a second while the engine runs.
    Stats { json: String, downloading: bool },
    Message(String),
    /// The engine is stopped after [Service::background]: the app may be frozen now.
    Suspended,
}

enum Cmd {
    Start,
    Add(String),
    Added(String, Result<String, String>),
    Pause(usize),
    Resume(usize),
    Remove(usize, bool),
    Background,
    Foreground,
}

pub struct Service {
    tx: Sender<Cmd>,
}

/// Present in the state folder while something is still downloading.
const UNFINISHED: &str = "unfinished";

impl Service {
    /// [grace]: how long the engine keeps going once the app is off the screen.
    /// Starts the engine right away only when a download was left unfinished.
    pub fn new(cfg: Config, grace: Duration, on_event: impl Fn(Event) + Send + 'static) -> Service {
        let (tx, rx) = channel();
        let mut w = Worker {
            tx: tx.clone(),
            on_event: Box::new(on_event),
            marker: cfg.state_dir.join(UNFINISHED),
            cfg,
            grace,
            engine: None,
            adding: Vec::new(),
            background_since: None,
            suspended: false,
        };
        let _ = thread::Builder::new().name("torrent-service".into()).spawn(move || {
            if w.marker.exists() {
                w.ensure();
            }
            w.run(rx)
        });
        Service { tx }
    }

    /// Starts the engine if it isn't running.
    pub fn start(&self) {
        let _ = self.tx.send(Cmd::Start);
    }

    /// A magnet link, the web address of a .torrent file, or the path of one (starting with "/").
    pub fn add(&self, source: String) {
        let _ = self.tx.send(Cmd::Add(source));
    }

    pub fn pause(&self, id: usize) {
        let _ = self.tx.send(Cmd::Pause(id));
    }

    pub fn resume(&self, id: usize) {
        let _ = self.tx.send(Cmd::Resume(id));
    }

    pub fn remove(&self, id: usize, delete_files: bool) {
        let _ = self.tx.send(Cmd::Remove(id, delete_files));
    }

    /// The app left the screen. Always answered by [Event::Suspended], unless it returns first.
    pub fn background(&self) {
        let _ = self.tx.send(Cmd::Background);
    }

    pub fn foreground(&self) {
        let _ = self.tx.send(Cmd::Foreground);
    }
}

struct Worker {
    tx: Sender<Cmd>,
    on_event: Box<dyn Fn(Event) + Send>,
    marker: PathBuf,
    cfg: Config,
    grace: Duration,
    engine: Option<Arc<Engine>>,
    /// Being looked up: asked for again if the engine stops before they are in.
    adding: Vec<String>,
    background_since: Option<Instant>,
    suspended: bool,
}

impl Worker {
    fn run(&mut self, rx: Receiver<Cmd>) {
        loop {
            let cmd = if self.engine.is_some() {
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };
            if let Some(c) = cmd {
                self.handle(c);
            }
            if self.background_since.is_some_and(|t| t.elapsed() >= self.grace) {
                self.suspend();
            }
            self.report();
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Start => {
                self.ensure();
            }
            Cmd::Add(source) => {
                if !self.adding.contains(&source) {
                    self.adding.push(source.clone());
                    if self.ensure() {
                        self.look_up(source);
                    } else {
                        self.adding.retain(|s| *s != source);
                    }
                }
            }
            Cmd::Added(source, result) => {
                // One cut off by the engine stopping is asked for again on return
                if self.engine.is_none() {
                    return;
                }
                self.adding.retain(|s| *s != source);
                self.say(match result {
                    Ok(name) => format!("Torrent added: {name}"),
                    Err(e) => format!("Torrent: {e}"),
                });
            }
            Cmd::Pause(id) => self.on_engine(|e| e.pause(id)),
            Cmd::Resume(id) => self.on_engine(|e| e.resume(id)),
            Cmd::Remove(id, files) => self.on_engine(|e| e.remove(id, files)),
            Cmd::Background => {
                if self.engine.is_some() {
                    self.background_since = Some(Instant::now());
                } else {
                    (self.on_event)(Event::Suspended);
                }
            }
            Cmd::Foreground => {
                self.background_since = None;
                if std::mem::take(&mut self.suspended) && self.ensure() {
                    for source in self.adding.clone() {
                        self.look_up(source);
                    }
                }
            }
        }
    }

    fn say(&self, text: String) {
        (self.on_event)(Event::Message(text));
    }

    fn on_engine(&self, f: impl FnOnce(&Engine) -> anyhow::Result<()>) {
        if let Some(Err(e)) = self.engine.as_deref().map(f) {
            self.say(format!("Torrent: {e:#}"));
        }
    }

    fn ensure(&mut self) -> bool {
        if self.engine.is_none() {
            match Engine::start(self.cfg.clone()) {
                Ok(e) => self.engine = Some(Arc::new(e)),
                Err(e) => self.say(format!("Torrent error: {e:#}")),
            }
        }
        self.engine.is_some()
    }

    /// Finding a magnet's details can take minutes, so each gets its own thread.
    fn look_up(&self, source: String) {
        let Some(engine) = self.engine.clone() else { return };
        let tx = self.tx.clone();
        let _ = thread::Builder::new().name("torrent-add".into()).spawn(move || {
            let r = if source.starts_with('/') {
                std::fs::read(&source).map_err(Into::into).and_then(|b| engine.add_bytes(&b))
            } else if source.starts_with("magnet:") {
                engine.add_magnet(&source)
            } else {
                engine.add_url(&source)
            };
            drop(engine);
            let _ = tx.send(Cmd::Added(source, r.map(|a| a.name).map_err(|e| format!("{e:#}"))));
        });
    }

    fn suspend(&mut self) {
        self.background_since = None;
        if let Some(e) = self.engine.take() {
            self.suspended = true;
            // Ends any lookup still running; wait for those to let go of the engine, so the
            // next one never shares the saved-state folder with this one
            e.halt();
            for _ in 0..30 {
                if Arc::strong_count(&e) == 1 {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            if let Ok(e) = Arc::try_unwrap(e) {
                e.stop();
            }
        }
        (self.on_event)(Event::Suspended);
    }

    fn report(&self) {
        let Some(e) = &self.engine else { return };
        let stats = e.stats();
        let unfinished = |s: &Stat| !s.finished && (s.state == "live" || s.state == "initializing");
        let downloading = stats.iter().any(unfinished);
        if downloading != self.marker.exists() {
            let _ = if downloading { std::fs::write(&self.marker, b"") } else { std::fs::remove_file(&self.marker) };
        }
        if let Ok(json) = serde_json::to_string(&stats) {
            (self.on_event)(Event::Stats { json, downloading });
        }
    }
}
