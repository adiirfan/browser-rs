//! Repacks streamed video pieces (MPEG-TS, or bare AAC sound) into one MP4 file.
//! Some sites only send those, and iPhones refuse to open them from disk. The picture and
//! sound are copied as they are, so this is quick and loses no quality.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

const TS: usize = 188;
/// TS clock ticks per second; also used as the video and movie timescale
const HZ: i64 = 90_000;
const NO_TIME: i64 = i64::MIN;

type Res<T> = Result<T, String>;

fn io(e: std::io::Error) -> String {
    format!("file error: {e}")
}

/// What a downloaded file starts with
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ts,
    Adts,
    Other,
}

pub fn sniff(path: &Path) -> Kind {
    let mut head = Vec::new();
    let Ok(f) = File::open(path) else { return Kind::Other };
    if f.take(64 * 1024).read_to_end(&mut head).is_err() {
        return Kind::Other;
    }
    // A few stray bytes may come first
    let in_step = |at: usize| (0..4).all(|i| head.get(at + i * TS) == Some(&0x47));
    if (0..TS * 8).any(in_step) {
        return Kind::Ts;
    }
    let body = &head[id3_len(&head).min(head.len())..];
    if adts_header(body).is_some() { Kind::Adts } else { Kind::Other }
}

/// Joins the inputs (normally one file, or picture + sound) into `out`.
pub fn remux(inputs: &[&Path], out: &Path) -> Res<()> {
    let mut mux = Mux::create(out)?;
    let done = (|| {
        for path in inputs {
            match sniff(path) {
                Kind::Ts => read_ts(path, &mut mux)?,
                Kind::Adts => read_adts(path, &mut mux)?,
                Kind::Other => return Err("not a stream this can repack".into()),
            }
        }
        mux.finish()
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(out);
    }
    done
}

// ---- Reading ----

#[derive(Default)]
struct Pes {
    pid: u16,
    /// PMT stream type: 0x1b = H.264, 0x0f = AAC
    kind: u8,
    data: Vec<u8>,
    started: bool,
}

fn read_ts(path: &Path, mux: &mut Mux) -> Res<()> {
    let mut r = BufReader::with_capacity(TS * 4096, File::open(path).map_err(io)?);
    let mut pkt = [0u8; TS];
    let mut pmt_pid = None;
    let mut streams: Vec<Pes> = Vec::new();
    let mut other = None;
    let mut clock = Clock::default();
    let (mut video, mut audio) = (None, None);
    loop {
        match r.read_exact(&mut pkt) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(io(e)),
        }
        if pkt[0] != 0x47 {
            // Lost our place: move on to the next byte that starts a packet
            let Some(skip) = pkt.iter().position(|b| *b == 0x47) else { continue };
            pkt.copy_within(skip.., 0);
            if r.read_exact(&mut pkt[TS - skip..]).is_err() {
                break;
            }
        }
        let start = pkt[1] & 0x40 != 0;
        let pid = u16::from_be_bytes([pkt[1] & 0x1f, pkt[2]]);
        if pkt[3] & 0x10 == 0 {
            continue;
        }
        let at = if pkt[3] & 0x20 != 0 { 5 + pkt[4] as usize } else { 4 };
        if at >= TS {
            continue;
        }
        let body = &pkt[at..];
        if pid == 0 && start {
            pmt_pid = parse_pat(body).or(pmt_pid);
        } else if Some(pid) == pmt_pid && start {
            for (pid, kind) in parse_pmt(body) {
                match kind {
                    0x1b | 0x0f if !streams.iter().any(|s| s.pid == pid) => {
                        // One picture and one sound; a stream that changes its number keeps its track
                        streams.retain(|s| s.kind != kind || !s.data.is_empty());
                        streams.push(Pes { pid, kind, ..Default::default() });
                    }
                    0x24 => other = Some("H.265"),
                    0x03 | 0x04 => other = Some("MP3"),
                    _ => {}
                }
            }
        } else if let Some(i) = streams.iter().position(|s| s.pid == pid) {
            if start {
                flush_pes(&mut streams[i], mux, &mut clock, &mut video, &mut audio)?;
                streams[i].started = true;
            }
            if streams[i].started {
                streams[i].data.extend_from_slice(body);
            }
        }
    }
    for s in &mut streams {
        flush_pes(s, mux, &mut clock, &mut video, &mut audio)?;
    }
    // Better no file than one that quietly lost its picture or sound
    if let Some(name) = other {
        return Err(format!("this stream uses {name}, which can't be repacked"));
    }
    if video.is_none() && audio.is_none() {
        return Err("no picture or sound found".into());
    }
    Ok(())
}

fn parse_pat(b: &[u8]) -> Option<u16> {
    let t = b.get(1 + b[0] as usize..)?;
    if *t.first()? != 0 {
        return None;
    }
    let len = 3 + (usize::from(t.get(1)? & 0x0f) << 8 | usize::from(*t.get(2)?));
    t.get(8..len.min(t.len()).checked_sub(4)?)?
        .chunks_exact(4)
        .find(|p| p[0] != 0 || p[1] != 0)
        .map(|p| u16::from_be_bytes([p[2] & 0x1f, p[3]]))
}

fn parse_pmt(b: &[u8]) -> Vec<(u16, u8)> {
    let read = || -> Option<Vec<(u16, u8)>> {
        let t = b.get(1 + b[0] as usize..)?;
        if *t.first()? != 2 {
            return None;
        }
        let len = 3 + (usize::from(t.get(1)? & 0x0f) << 8 | usize::from(*t.get(2)?));
        let end = len.min(t.len()).checked_sub(4)?;
        let mut at = 12 + (usize::from(t.get(10)? & 0x0f) << 8 | usize::from(*t.get(11)?));
        let mut out = Vec::new();
        while at + 5 <= end {
            out.push((u16::from_be_bytes([t[at + 1] & 0x1f, t[at + 2]]), t[at]));
            at += 5 + (usize::from(t[at + 3] & 0x0f) << 8 | usize::from(t[at + 4]));
        }
        Some(out)
    };
    read().unwrap_or_default()
}

fn stamp(b: &[u8]) -> i64 {
    (i64::from(b[0] >> 1 & 7) << 30)
        | (i64::from(b[1]) << 22)
        | (i64::from(b[2] >> 1) << 15)
        | (i64::from(b[3]) << 7)
        | i64::from(b[4] >> 1)
}

fn flush_pes(s: &mut Pes, mux: &mut Mux, clock: &mut Clock, video: &mut Option<Lane>, audio: &mut Option<Lane>) -> Res<()> {
    let data = std::mem::take(&mut s.data);
    if data.len() < 9 || data[..3] != [0, 0, 1] {
        return Ok(());
    }
    let has_pts = data[7] & 0x80 != 0 && data.len() >= 14;
    let has_dts = data[7] & 0x40 != 0 && data.len() >= 19;
    let pts = if has_pts { stamp(&data[9..14]) } else { NO_TIME };
    let dts = if has_dts { stamp(&data[14..19]) } else { pts };
    let Some(body) = data.get(9 + data[8] as usize..) else { return Ok(()) };
    if s.kind == 0x1b {
        let lane = video.get_or_insert_with(Lane::default);
        if pts == NO_TIME {
            return Ok(());
        }
        // The picture order offset can wrap on its own when the clock does
        let mut ahead = pts - dts;
        if ahead < -(1 << 32) {
            ahead += 1 << 33;
        }
        let dts = clock.place(lane, dts);
        mux.video(body, dts, dts + ahead)
    } else {
        let lane = audio.get_or_insert_with(Lane::default);
        let at = if pts == NO_TIME { NO_TIME } else { clock.place(lane, pts) };
        lane.rest.extend_from_slice(body);
        let mut buf = std::mem::take(&mut lane.rest);
        let used = mux.adts(&buf, at)?;
        buf.drain(..used);
        lane.rest = buf;
        Ok(())
    }
}

/// Keeps time running forwards when a stream restarts its clock, as it does around adverts.
#[derive(Default)]
struct Clock {
    shift: i64,
}

#[derive(Default)]
struct Lane {
    shift: i64,
    last: Option<i64>,
    step: i64,
    rest: Vec<u8>,
}

impl Clock {
    fn place(&mut self, lane: &mut Lane, raw: i64) -> i64 {
        let ok = |t: i64, last: i64| t > last - HZ && t < last + 10 * HZ;
        let mut t = raw + lane.shift;
        if let Some(last) = lane.last {
            if !ok(t, last) {
                // The other track may already have crossed the same break
                if ok(raw + self.shift, last) {
                    lane.shift = self.shift;
                } else {
                    lane.shift = last + lane.step.max(1) - raw;
                    self.shift = lane.shift;
                }
                t = raw + lane.shift;
            } else if t > last && t - last < HZ {
                lane.step = t - last;
            }
        } else {
            lane.shift = self.shift;
            t = raw + lane.shift;
        }
        lane.last = Some(t);
        t
    }
}

fn id3_len(b: &[u8]) -> usize {
    if b.len() < 10 || &b[..3] != b"ID3" {
        return 0;
    }
    10 + b[6..10].iter().fold(0usize, |n, x| n << 7 | usize::from(x & 0x7f))
}

/// HLS puts the start time of a bare AAC piece in a private tag at the front.
fn id3_time(tag: &[u8]) -> i64 {
    const OWNER: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";
    tag.windows(OWNER.len())
        .position(|w| w == OWNER)
        .and_then(|i| tag.get(i + OWNER.len()..i + OWNER.len() + 8))
        .map_or(NO_TIME, |b| i64::from_be_bytes(b.try_into().unwrap()) & ((1 << 33) - 1))
}

fn read_adts(path: &Path, mux: &mut Mux) -> Res<()> {
    let data = std::fs::read(path).map_err(io)?;
    let (mut clock, mut lane) = (Clock::default(), Lane::default());
    let (mut at, mut time) = (0, NO_TIME);
    while at < data.len() {
        let tag = id3_len(&data[at..]);
        if tag > 0 {
            let end = (at + tag).min(data.len());
            time = id3_time(&data[at..end]);
            if time != NO_TIME {
                time = clock.place(&mut lane, time);
            }
            at = end;
            continue;
        }
        let used = mux.adts(&data[at..], time)?;
        time = NO_TIME;
        // Not at a frame: step forward until one is found
        at += used.max(1);
    }
    Ok(())
}

const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

struct Adts {
    head: usize,
    len: usize,
    config: [u8; 2],
    rate: u32,
    channels: u8,
}

fn adts_header(b: &[u8]) -> Option<Adts> {
    if b.len() < 7 || b[0] != 0xff || b[1] & 0xf6 != 0xf0 {
        return None;
    }
    let rate_idx = b[2] >> 2 & 0x0f;
    let rate = *RATES.get(rate_idx as usize)?;
    let channels = (b[2] & 1) << 2 | b[3] >> 6;
    let object = (b[2] >> 6) + 1;
    let len = usize::from(b[3] & 3) << 11 | usize::from(b[4]) << 3 | usize::from(b[5] >> 5);
    let head = if b[1] & 1 == 0 { 9 } else { 7 };
    if len <= head {
        return None;
    }
    let config = [object << 3 | rate_idx >> 1, rate_idx << 7 | channels << 3];
    Some(Adts { head, len, config, rate, channels })
}

// ---- Writing ----

struct Sample {
    size: u32,
    /// Video: decode time. Sound: sample count since its start.
    at: i64,
    ahead: i32,
    key: bool,
    desc: u32,
}

struct Chunk {
    offset: u64,
    first: usize,
    desc: u32,
}

#[derive(Default)]
struct Track {
    samples: Vec<Sample>,
    chunks: Vec<Chunk>,
    /// Setup data: SPS + PPS pairs for video, the AAC config for sound
    descs: Vec<(Vec<u8>, Vec<u8>)>,
    start: i64,
}

struct Mux {
    f: BufWriter<File>,
    pos: u64,
    mdat: u64,
    video: Track,
    audio: Track,
    /// Sound: samples per second and channels, from the first frame, and where the next frame goes
    rate: u32,
    channels: u8,
    next: i64,
    last_was_video: Option<bool>,
}

impl Mux {
    fn create(out: &Path) -> Res<Mux> {
        let mut f = BufWriter::with_capacity(1 << 20, File::create(out).map_err(io)?);
        let ftyp = atom(b"ftyp", &[b"isom\0\0\x02\0isomiso2avc1mp41"]);
        f.write_all(&ftyp).map_err(io)?;
        f.write_all(&[0, 0, 0, 1, b'm', b'd', b'a', b't', 0, 0, 0, 0, 0, 0, 0, 0]).map_err(io)?;
        let mdat = ftyp.len() as u64;
        Ok(Mux {
            f,
            pos: mdat + 16,
            mdat,
            video: Track::default(),
            audio: Track::default(),
            rate: 0,
            channels: 0,
            next: 0,
            last_was_video: None,
        })
    }

    fn put(&mut self, is_video: bool, sample: Sample, parts: &[&[u8]]) -> Res<()> {
        let track = if is_video { &mut self.video } else { &mut self.audio };
        let split = track.chunks.last().is_none_or(|c| c.desc != sample.desc);
        if split || self.last_was_video != Some(is_video) {
            track.chunks.push(Chunk { offset: self.pos, first: track.samples.len(), desc: sample.desc });
            self.last_was_video = Some(is_video);
        }
        self.pos += u64::from(sample.size);
        track.samples.push(sample);
        for p in parts {
            self.f.write_all(p).map_err(io)?;
        }
        Ok(())
    }

    /// One picture, as start-code separated units
    fn video(&mut self, body: &[u8], dts: i64, pts: i64) -> Res<()> {
        let (mut sps, mut pps, mut key) = (None, None, false);
        let mut data = Vec::with_capacity(body.len() + 16);
        for nal in nals(body) {
            match nal[0] & 0x1f {
                7 => sps = Some(nal),
                8 if pps.is_none() => pps = Some(nal),
                9 | 12 => {}
                kind => {
                    key |= kind == 5;
                    data.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    data.extend_from_slice(nal);
                }
            }
        }
        if let (Some(s), Some(p)) = (sps, pps) {
            if self.video.descs.last().is_none_or(|(a, b)| a != s || b != p) {
                self.video.descs.push((s.to_vec(), p.to_vec()));
            }
        }
        // Nothing can be shown before the first setup data
        if data.is_empty() || self.video.descs.is_empty() {
            return Ok(());
        }
        let at = match self.video.samples.last() {
            Some(last) => dts.max(last.at + 1),
            None => {
                self.video.start = pts;
                dts
            }
        };
        let ahead = (pts - at).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let desc = self.video.descs.len() as u32;
        self.put(true, Sample { size: data.len() as u32, at, ahead, key, desc }, &[&data])
    }

    /// Whole sound frames from `b`; `time` belongs to the first one. Returns how much was used.
    fn adts(&mut self, b: &[u8], mut time: i64) -> Res<usize> {
        let mut at = 0;
        while b.len() - at >= 7 {
            let Some(h) = adts_header(&b[at..]) else {
                if id3_len(&b[at..]) > 0 {
                    break;
                }
                at += 1;
                continue;
            };
            if at + h.len > b.len() {
                break;
            }
            if self.audio.descs.is_empty() {
                (self.rate, self.channels) = (h.rate, h.channels);
                self.audio.start = if time == NO_TIME { NO_TIME } else { time };
            }
            if self.audio.descs.last().is_none_or(|(c, _)| c[..] != h.config) {
                self.audio.descs.push((h.config.to_vec(), Vec::new()));
            }
            let mut n = self.next;
            if time != NO_TIME && self.audio.start != NO_TIME {
                // Follow the stream's own clock across gaps, but ignore rounding
                let want = (time - self.audio.start) * i64::from(self.rate) / HZ;
                if want - n > i64::from(self.rate) / 10 {
                    n = want;
                }
            }
            time = NO_TIME;
            self.next = n + 1024 * i64::from(self.rate) / i64::from(h.rate);
            let desc = self.audio.descs.len() as u32;
            let frame = &b[at + h.head..at + h.len];
            self.put(false, Sample { size: frame.len() as u32, at: n, ahead: 0, key: true, desc }, &[frame])?;
            at += h.len;
        }
        Ok(at)
    }

    fn finish(mut self) -> Res<()> {
        if self.video.samples.is_empty() && self.audio.samples.is_empty() {
            return Err("no picture or sound found".into());
        }
        if self.video.samples.iter().all(|s| !s.key) {
            // No clean starting points marked: treat the first picture as one
            if let Some(s) = self.video.samples.first_mut() {
                s.key = true;
            }
        }
        // The first shown picture may not be the first one stored
        if let Some(first) = self.video.samples.iter().take(32).map(|s| s.at + i64::from(s.ahead)).min() {
            self.video.start = first;
        }
        if self.audio.start == NO_TIME {
            self.audio.start = if self.video.samples.is_empty() { 0 } else { self.video.start };
        }
        let zero = match (self.video.samples.is_empty(), self.audio.samples.is_empty()) {
            (false, false) => self.video.start.min(self.audio.start),
            (false, true) => self.video.start,
            _ => self.audio.start,
        };
        let mut traks = Vec::new();
        let mut longest = 0;
        let mut id = 0;
        for is_video in [true, false] {
            let t = if is_video { &self.video } else { &self.audio };
            if t.samples.is_empty() {
                continue;
            }
            id += 1;
            let (trak, len) = self.trak(t, is_video, id, t.start - zero)?;
            longest = longest.max(len);
            traks.extend(trak);
        }
        let mut mvhd = be32(&[0, 0, 0, HZ as u32, clamp32(longest), 0x10000]);
        mvhd.extend([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        mvhd.extend(MATRIX);
        mvhd.extend([0; 24]);
        mvhd.extend(be32(&[id + 1]));
        let moov = atom(b"moov", &[&atom(b"mvhd", &[&mvhd]), &traks]);
        self.f.write_all(&moov).map_err(io)?;
        self.f.flush().map_err(io)?;
        let f = self.f.get_mut();
        f.seek(SeekFrom::Start(self.mdat + 8)).map_err(io)?;
        f.write_all(&(self.pos - self.mdat).to_be_bytes()).map_err(io)
    }

    fn trak(&self, t: &Track, is_video: bool, id: u32, delay: i64) -> Res<(Vec<u8>, i64)> {
        let scale = if is_video { HZ } else { i64::from(self.rate) };
        let first = t.samples[0].at;
        // How long each sample lasts: until the next one; the last repeats the one before
        let mut lens: Vec<u32> = t.samples.windows(2).map(|w| clamp32(w[1].at - w[0].at)).collect();
        lens.push(if is_video { lens.last().copied().unwrap_or(3000) } else { 1024 });
        let total: i64 = lens.iter().map(|n| i64::from(*n)).sum();
        // Skip to the first shown picture; wait if this track starts later than the other
        let lead = if is_video { t.start - first } else { 0 };
        let shown = total * HZ / scale;

        let mut edits = Vec::new();
        if delay > 0 {
            edits.extend(be32(&[clamp32(delay), u32::MAX, 0x10000]));
        }
        edits.extend(be32(&[clamp32(shown), clamp32(lead), 0x10000]));
        let elst = full(b"elst", 0, &[&be32(&[edits.len() as u32 / 12]), &edits]);

        let (w, h) = if is_video { picture_size(&t.descs[0].0).unwrap_or((1280, 720)) } else { (0, 0) };
        let mut tkhd = be32(&[0, 0, id, 0, clamp32(delay + shown), 0, 0, 0]);
        tkhd.extend(if is_video { [0, 0, 0, 0] } else { [1, 0, 0, 0] });
        tkhd.extend(MATRIX);
        tkhd.extend(be32(&[w << 16, h << 16]));

        let mdhd = full(b"mdhd", 0, &[&be32(&[0, 0, scale as u32, clamp32(total), 0x55c4_0000])]);
        let (kind, media): (&[u8], Vec<u8>) = if is_video {
            (b"vide", full(b"vmhd", 1, &[&[0; 8]]))
        } else {
            (b"soun", full(b"smhd", 0, &[&[0; 4]]))
        };
        let hdlr = full(b"hdlr", 0, &[&[0; 4], kind, &[0; 13]]);
        let dinf = atom(b"dinf", &[&full(b"dref", 0, &[&be32(&[1]), &full(b"url ", 1, &[])])]);

        let mut entries = Vec::new();
        for (a, b) in &t.descs {
            entries.extend(if is_video { avc1(a, b)? } else { mp4a(a, self.rate, self.channels) });
        }
        let stsd = full(b"stsd", 0, &[&be32(&[t.descs.len() as u32]), &entries]);
        let mut stbl = stsd;
        stbl.extend(table(b"stts", 0, &runs(lens.iter().copied())));
        if t.samples.iter().any(|s| s.ahead != 0) {
            stbl.extend(table(b"ctts", 1, &runs(t.samples.iter().map(|s| s.ahead as u32))));
        }
        if is_video {
            let keys: Vec<[u32; 1]> =
                t.samples.iter().enumerate().filter(|(_, s)| s.key).map(|(i, _)| [i as u32 + 1]).collect();
            stbl.extend(table(b"stss", 0, &keys));
        }
        let mut stsc: Vec<[u32; 3]> = Vec::new();
        for (i, c) in t.chunks.iter().enumerate() {
            let end = t.chunks.get(i + 1).map_or(t.samples.len(), |n| n.first);
            let n = (end - c.first) as u32;
            if stsc.last().is_none_or(|l| l[1] != n || l[2] != c.desc) {
                stsc.push([i as u32 + 1, n, c.desc]);
            }
        }
        stbl.extend(table(b"stsc", 0, &stsc));
        let sizes: Vec<u32> = t.samples.iter().map(|s| s.size).collect();
        stbl.extend(full(b"stsz", 0, &[&be32(&[0, sizes.len() as u32]), &be32(&sizes)]));
        if self.pos > u64::from(u32::MAX) {
            let at: Vec<[u32; 2]> = t.chunks.iter().map(|c| [(c.offset >> 32) as u32, c.offset as u32]).collect();
            stbl.extend(table(b"co64", 0, &at));
        } else {
            let at: Vec<[u32; 1]> = t.chunks.iter().map(|c| [c.offset as u32]).collect();
            stbl.extend(table(b"stco", 0, &at));
        }
        let minf = atom(b"minf", &[&media, &dinf, &atom(b"stbl", &[&stbl])]);
        let mdia = atom(b"mdia", &[&mdhd, &hdlr, &minf]);
        let trak = atom(b"trak", &[&full(b"tkhd", 3, &[&tkhd]), &atom(b"edts", &[&elst]), &mdia]);
        Ok((trak, delay + shown))
    }
}

const MATRIX: [u8; 36] = [
    0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x40, 0, 0, 0,
];

fn clamp32(n: i64) -> u32 {
    n.clamp(0, i64::from(u32::MAX) - 1) as u32
}

fn be32(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|n| n.to_be_bytes()).collect()
}

fn atom(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let len = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut out = Vec::with_capacity(len);
    out.extend((len as u32).to_be_bytes());
    out.extend(name);
    parts.iter().for_each(|p| out.extend_from_slice(p));
    out
}

fn full(name: &[u8; 4], flags: u32, parts: &[&[u8]]) -> Vec<u8> {
    let mut all: Vec<&[u8]> = Vec::with_capacity(parts.len() + 1);
    let flags = flags.to_be_bytes();
    all.push(&flags);
    all.extend(parts);
    atom(name, &all)
}

fn table<const N: usize>(name: &[u8; 4], version: u32, rows: &[[u32; N]]) -> Vec<u8> {
    full(name, version << 24, &[&be32(&[rows.len() as u32]), &be32(rows.as_flattened())])
}

fn runs(values: impl Iterator<Item = u32>) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some(r) if r[1] == v => r[0] += 1,
            _ => out.push([1, v]),
        }
    }
    out
}

fn avc1(sps: &[u8], pps: &[u8]) -> Res<Vec<u8>> {
    if sps.len() < 4 {
        return Err("broken video setup data".into());
    }
    let (w, h) = picture_size(sps).unwrap_or((1280, 720));
    let mut b = vec![0, 0, 0, 0, 0, 0, 0, 1];
    b.extend([0; 16]);
    b.extend([(w >> 8) as u8, w as u8, (h >> 8) as u8, h as u8]);
    b.extend(be32(&[0x48_0000, 0x48_0000, 0]));
    b.extend([0, 1]);
    b.extend([0; 32]);
    b.extend([0, 0x18, 0xff, 0xff]);
    let mut c = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
    c.extend((sps.len() as u16).to_be_bytes());
    c.extend(sps);
    c.push(1);
    c.extend((pps.len() as u16).to_be_bytes());
    c.extend(pps);
    if matches!(sps[1], 100 | 110 | 122 | 144) {
        let (chroma, depth) = sps_colour(sps).unwrap_or((1, 0));
        c.extend([0xfc | chroma, 0xf8 | depth, 0xf8 | depth, 0]);
    }
    b.extend(atom(b"avcC", &[&c]));
    Ok(atom(b"avc1", &[&b]))
}

fn mp4a(config: &[u8], rate: u32, channels: u8) -> Vec<u8> {
    let mut b = vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    b.extend([0, channels.clamp(1, 8), 0, 16, 0, 0, 0, 0]);
    b.extend(be32(&[rate << 16]));
    let mut dec = vec![0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, config.len() as u8];
    dec.extend(config);
    let mut es = vec![3, dec.len() as u8 + 8, 0, 1, 0, 4, dec.len() as u8];
    es.extend(dec);
    es.extend([6, 1, 2]);
    b.extend(full(b"esds", 0, &[&es]));
    atom(b"mp4a", &[&b])
}

/// Units between 00 00 01 markers, without the zeroes some encoders pad with
fn nals(b: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= b.len() {
        if b[i + 2] > 1 {
            i += 3;
        } else if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (n, s) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map_or(b.len(), |e| e - 3);
        while end > *s && b[end - 1] == 0 {
            end -= 1;
        }
        if end > *s {
            out.push(&b[*s..end]);
        }
    }
    out
}

struct Bits {
    data: Vec<u8>,
    at: usize,
}

impl Bits {
    fn new(nal: &[u8]) -> Bits {
        // Drop the 03 bytes inserted to avoid false markers
        let mut data = Vec::with_capacity(nal.len());
        let mut zeros = 0;
        for &b in &nal[1..] {
            if b == 3 && zeros >= 2 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            data.push(b);
        }
        Bits { data, at: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let b = *self.data.get(self.at / 8)?;
        let v = b >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(v.into())
    }

    fn take(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0, |v, _| Some(v << 1 | self.bit()?))
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1 << zeros) - 1 + self.take(zeros)?)
    }

    fn se(&mut self) -> Option<i32> {
        let n = self.ue()? as i32;
        Some(if n & 1 == 1 { (n + 1) / 2 } else { -(n / 2) })
    }
}

const HIGH: [u32; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];

/// Chroma format and extra bit depth
fn sps_colour(sps: &[u8]) -> Option<(u8, u8)> {
    let mut b = Bits::new(sps);
    let profile = b.take(8)?;
    b.take(16)?;
    b.ue()?;
    if !HIGH.contains(&profile) {
        return Some((1, 0));
    }
    let chroma = b.ue()?;
    if chroma == 3 {
        b.bit()?;
    }
    Some((chroma.min(3) as u8, b.ue()?.min(7) as u8))
}

fn picture_size(sps: &[u8]) -> Option<(u32, u32)> {
    let mut b = Bits::new(sps);
    let profile = b.take(8)?;
    b.take(16)?;
    b.ue()?;
    let mut chroma = 1;
    if HIGH.contains(&profile) {
        chroma = b.ue()?;
        if chroma == 3 {
            b.bit()?;
        }
        b.ue()?;
        b.ue()?;
        b.bit()?;
        if b.bit()? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if b.bit()? == 1 {
                    let (mut last, mut next) = (8, 8);
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + b.se()?) & 0xff;
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    b.ue()?;
    match b.ue()? {
        0 => {
            b.ue()?;
        }
        1 => {
            b.bit()?;
            b.se()?;
            b.se()?;
            for _ in 0..b.ue()?.min(255) {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?;
    b.bit()?;
    let w = (b.ue()? + 1) * 16;
    let rows = b.ue()? + 1;
    let frames_only = b.bit()?;
    if frames_only == 0 {
        b.bit()?;
    }
    let h = rows * 16 * (2 - frames_only);
    b.bit()?;
    let (mut cw, mut ch) = (0, 0);
    if b.bit()? == 1 {
        let (ux, uy) = (if matches!(chroma, 1 | 2) { 2 } else { 1 }, if chroma == 1 { 2 } else { 1 });
        cw = (b.ue()? + b.ue()?) * ux;
        ch = (b.ue()? + b.ue()?) * uy * (2 - frames_only);
    }
    Some((w.checked_sub(cw)?, h.checked_sub(ch)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Three seconds of moving picture and sound at 128x72: 30 pictures with some stored out of order
    const CLIP: &[u8] = include_bytes!("../tests/clip.ts");

    fn run(name: &str, input: &[u8]) -> Result<Vec<u8>, String> {
        let dir = std::env::temp_dir().join(format!("ts_mp4-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("in"), dir.join("out.mp4"));
        std::fs::write(&src, input).unwrap();
        let done = remux(&[&src], &out).map(|()| std::fs::read(&out).unwrap());
        assert_eq!(done.is_err(), !out.exists(), "a failed file must not stay behind");
        std::fs::remove_dir_all(&dir).unwrap();
        done
    }

    /// The payload of the nth box with this name
    fn find<'a>(mp4: &'a [u8], name: &[u8; 4], nth: usize) -> &'a [u8] {
        let moov = mp4.windows(4).rposition(|w| w == b"moov").unwrap();
        let at = moov + mp4[moov..].windows(4).enumerate().filter(|(_, w)| w == name).nth(nth).unwrap().0;
        let len = u32::from_be_bytes(mp4[at - 4..at].try_into().unwrap()) as usize;
        &mp4[at + 4..at - 4 + len]
    }

    fn n(b: &[u8], i: usize) -> u32 {
        u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn keeps_every_picture_and_the_sound() {
        let mp4 = run("whole", CLIP).unwrap();
        assert_eq!(n(find(&mp4, b"stsz", 0), 2), 30);
        assert!(n(find(&mp4, b"stsz", 1), 2) > 100);
        let tkhd = find(&mp4, b"tkhd", 0);
        assert_eq!((n(tkhd, 19) >> 16, n(tkhd, 20) >> 16), (128, 72));
        // Shown for three seconds, none cut off the end
        let elst = find(&mp4, b"elst", 0);
        let shown = n(elst, elst.len() / 4 - 3);
        assert!((269_000..=271_000).contains(&shown), "{shown}");
    }

    #[test]
    fn a_clock_that_starts_over_carries_on() {
        let mp4 = run("twice", &[CLIP, CLIP].concat()).unwrap();
        assert_eq!(n(find(&mp4, b"stsz", 0), 2), 60);
        let len = n(find(&mp4, b"mvhd", 0), 4);
        assert!((530_000..=560_000).contains(&len), "{len}");
    }

    #[test]
    fn stray_bytes_and_cut_ends_do_no_harm() {
        let messy = [&[1, 2, 3, 4, 5][..], CLIP, &CLIP[..100]].concat();
        assert_eq!(n(find(&run("messy", &messy).unwrap(), b"stsz", 0), 2), 30);
        for cut in (0..CLIP.len()).step_by(997) {
            let _ = run("cut", &CLIP[..cut]);
        }
    }

    #[test]
    fn broken_data_never_crashes() {
        let mut bad = CLIP.to_vec();
        let mut x = 12345u32;
        for _ in 0..200 {
            for _ in 0..40 {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let i = x as usize % bad.len();
                bad[i] = (x >> 16) as u8;
            }
            let _ = run("bad", &bad);
        }
    }

    #[test]
    fn other_files_are_refused() {
        assert!(run("text", b"<html>not a video</html>").is_err());
        assert!(run("empty", b"").is_err());
    }
}
