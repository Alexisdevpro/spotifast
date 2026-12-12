//! A private, path-based library. Paths never become Spotify URIs.
use crate::{model::Loadable, player::RepeatMode, settings::Settings, sink::FileOutput};
use rand::seq::SliceRandom;
use std::{
    collections::HashSet,
    fs,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use symphonia::core::{
    io::MediaSourceStream,
    meta::{Metadata, StandardTagKey},
    probe::Hint,
};

#[derive(Clone, Debug)]
pub enum Request {
    Pick,
    Remove(usize),
    Refresh,
    Start(usize),
    Toggle,
    Favorite,
    Jump(usize),
    Shuffle(bool),
    Repeat(RepeatMode),
    Step(isize),
    Seek(u32),
    Volume(u8),
    Stop,
}

#[derive(Debug, Default)]
pub struct Song {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub ms: u32,
    search: String,
}
impl Song {
    pub(crate) fn media_id(&self) -> String {
        format!("local:{:016x}", egui::Id::unique(&self.path).value())
    }
    fn tags(&mut self, mut meta: Metadata<'_>) {
        if let Some(rev) = meta.skip_to_latest() {
            for tag in rev.tags() {
                let dest = match tag.std_key {
                    Some(StandardTagKey::TrackTitle) => &mut self.title,
                    Some(StandardTagKey::Artist) => &mut self.artist,
                    Some(StandardTagKey::Album) => &mut self.album,
                    _ => continue,
                };
                let text = tag.value.to_string();
                if !text.trim().is_empty() {
                    *dest = text;
                }
            }
        }
    }
    fn read(path: PathBuf) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "mp3" | "flac" | "wav" | "ogg" | "oga" | "m4a" | "aac"
        ) {
            return None;
        }
        let stream =
            MediaSourceStream::new(Box::new(fs::File::open(&path).ok()?), Default::default());
        let mut hint = Hint::new();
        hint.with_extension(&ext);
        let mut p = symphonia::default::get_probe()
            .format(&hint, stream, &Default::default(), &Default::default())
            .ok()?;
        let track = p.format.default_track()?;
        let params = &track.codec_params;
        symphonia::default::get_codecs().get_codec(params.codec)?;
        let ms = match (params.time_base, params.n_frames) {
            (Some(base), Some(frames)) => {
                let t = base.calc_time(frames);
                ((t.seconds as f64 + t.frac) * 1000.) as u32
            }
            _ => 0,
        };
        let mut song = Song {
            title: path.file_stem()?.to_string_lossy().into_owned(),
            path,
            ms,
            ..Default::default()
        };
        if let Some(m) = p.metadata.get() {
            song.tags(m);
        }
        song.tags(p.format.metadata());
        song.search = format!(
            "{} {} {} {}",
            song.title,
            song.artist,
            song.album,
            song.path.file_name()?.to_string_lossy()
        )
        .to_lowercase();
        Some(song)
    }
}

type Songs = Vec<Arc<Song>>;
struct Batch {
    songs: Songs,
    errors: usize,
    done: bool,
}
fn collect(roots: Vec<String>, tx: mpsc::Sender<Batch>) {
    let mut pending: Vec<_> = roots.into_iter().map(PathBuf::from).collect();
    let mut visited = HashSet::new();
    let mut songs = vec![];
    let mut errors = 0;
    let mut last = std::time::Instant::now();
    while let Some(dir) = pending.pop() {
        if last.elapsed() > Duration::from_millis(350) {
            if tx
                .send(Batch {
                    songs: std::mem::take(&mut songs),
                    errors,
                    done: false,
                })
                .is_err()
            {
                return;
            }
            last = std::time::Instant::now();
        }
        let Ok(real) = dir.canonicalize() else {
            errors += 1;
            continue;
        };
        if !visited.insert(real) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            errors += 1;
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file()
                && let Some(song) = Song::read(entry.path())
            {
                songs.push(Arc::new(song));
            }
        }
    }
    let _ = tx.send(Batch {
        songs,
        errors,
        done: true,
    });
}
fn sort(songs: &mut Songs) {
    songs.sort_by_cached_key(|s| {
        (
            s.title.to_lowercase(),
            s.artist.to_lowercase(),
            s.path.clone(),
        )
    });
}

struct Order {
    indices: Vec<usize>,
    slot: usize,
    repeat: RepeatMode,
}
impl Order {
    fn new(count: usize, slot: usize, repeat: RepeatMode) -> Self {
        Self {
            indices: (0..count).collect(),
            slot,
            repeat,
        }
    }
    fn shuffle(&mut self, enabled: bool) {
        let current = self.indices[self.slot];
        self.indices.sort_unstable();
        self.slot = current;
        if enabled {
            self.indices.swap(0, current);
            self.indices[1..].shuffle(&mut rand::rng());
            self.slot = 0;
        }
    }
    fn step(&mut self, delta: isize, automatic: bool) {
        if automatic && self.repeat == RepeatMode::Track {
            return;
        }
        self.slot = if self.repeat == RepeatMode::Context {
            (self.slot as isize + delta).rem_euclid(self.indices.len() as isize) as usize
        } else {
            self.slot.saturating_add_signed(delta)
        };
    }
}
enum Update {
    Queue(Songs),
    Track(Option<crate::lyrics::Lyrics>),
    Progress(Arc<Song>, u32, bool),
    Failed(String),
}
struct Player {
    tx: mpsc::Sender<Request>,
    rx: mpsc::Receiver<Update>,
}
struct Playback {
    list: Songs,
    order: Order,
    volume: u8,
    device: Option<String>,
    buffer: u32,
    tap: Option<Arc<crate::vis::AudioTap>>,
}
fn play(playback: Playback, rx: mpsc::Receiver<Request>, tx: mpsc::Sender<Update>) {
    let Playback {
        list,
        mut order,
        mut volume,
        device,
        buffer,
        tap,
    } = playback;
    let publish = |order: &Order| {
        tx.send(Update::Queue(
            order.indices.iter().map(|&i| list[i].clone()).collect(),
        ))
    };
    if publish(&order).is_err() {
        return;
    }
    'tracks: while let Some(&i) = order.indices.get(order.slot) {
        let song = &list[i];
        if tx
            .send(Update::Track(crate::local_tags::lyrics(&song.path)))
            .is_err()
        {
            return;
        }
        let out = match FileOutput::open(&song.path, device.as_deref(), buffer, volume, tap.clone())
        {
            Ok(o) => o,
            Err(e) => {
                let _ = tx.send(Update::Failed(format!("{} · {e}", song.title)));
                return;
            }
        };
        let sink = out.sink();
        loop {
            if out.failed() {
                let _ = tx.send(Update::Failed("Sortie audio indisponible".into()));
                return;
            }
            if sink.empty() {
                order.step(1, true);
                continue 'tracks;
            }
            if tx
                .send(Update::Progress(
                    song.clone(),
                    sink.get_pos().as_millis() as u32,
                    sink.is_paused(),
                ))
                .is_err()
            {
                return;
            }
            match rx.recv_timeout(Duration::from_millis(180)) {
                Ok(Request::Toggle) => {
                    if sink.is_paused() {
                        sink.play()
                    } else {
                        sink.pause()
                    }
                }
                Ok(Request::Step(delta)) => {
                    order.step(delta, false);
                    continue 'tracks;
                }
                Ok(Request::Shuffle(enabled)) => {
                    order.shuffle(enabled);
                    if publish(&order).is_err() {
                        return;
                    }
                }
                Ok(Request::Repeat(mode)) => order.repeat = mode,
                Ok(Request::Jump(slot)) if slot < list.len() => {
                    order.slot = slot;
                    continue 'tracks;
                }
                Ok(Request::Seek(ms)) => {
                    let _ = sink.try_seek(Duration::from_millis(ms.into()));
                }
                Ok(Request::Volume(v)) => {
                    volume = v;
                    sink.set_volume((f32::from(v) / 100.).powi(2));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                _ => return,
            }
        }
    }
}

#[derive(Default)]
pub struct Library {
    songs: Songs,
    pub shown: Songs,
    pub query: String,
    pub errors: usize,
    pub current: Option<Arc<Song>>,
    pub queue: Songs,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub lyrics: Loadable<Option<crate::lyrics::Lyrics>>,
    pub tap: Option<Arc<crate::vis::AudioTap>>,
    pub position: u32,
    pub paused: bool,
    pub volume: u8,
    pub error: Option<String>,
    previous: u8,
    initialized: bool,
    scan_rx: Option<mpsc::Receiver<Batch>>,
    scanned: Option<Vec<String>>,
    pick_rx: Option<mpsc::Receiver<Option<PathBuf>>>,
    player: Option<Player>,
}
impl Library {
    pub fn scanning(&self) -> bool {
        self.scan_rx.is_some()
    }
    pub fn pick(&mut self) {
        if self.pick_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pick_rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(
                rfd::FileDialog::new()
                    .set_title("Titres locaux")
                    .pick_folder(),
            );
        });
    }
    pub fn ensure_loaded(&mut self, folders: &[String]) {
        if self.scanned.as_deref() != Some(folders) {
            self.scan(folders);
        }
    }
    pub fn scan(&mut self, folders: &[String]) {
        self.scanned = Some(folders.to_vec());
        self.songs.clear();
        self.shown.clear();
        self.errors = 0;
        let (tx, rx) = mpsc::channel();
        self.scan_rx = Some(rx);
        self.error = None;
        let folders = folders.to_owned();
        thread::spawn(move || {
            collect(folders, tx);
        });
    }
    pub fn filter(&mut self) {
        let key = self.query.trim().to_lowercase();
        self.shown = self
            .songs
            .iter()
            .filter(|s| s.search.contains(&key))
            .cloned()
            .collect();
    }
    pub fn send(&self, r: Request) {
        if let Some(p) = &self.player {
            let _ = p.tx.send(r);
        }
    }
    pub fn volume(&mut self, v: u8) {
        self.volume = v.min(100);
        self.send(Request::Volume(self.volume));
    }
    pub fn mute(&mut self) {
        if self.volume == 0 {
            self.volume(self.previous.max(1))
        } else {
            self.previous = self.volume;
            self.volume(0)
        }
    }
    pub fn stop(&mut self) {
        self.send(Request::Stop);
        self.player = None;
        self.current = None;
        self.queue.clear();
        self.lyrics = Loadable::NotLoaded;
        self.position = 0;
        self.paused = false;
    }
    pub fn start(&mut self, i: usize, settings: &Settings) {
        if i >= self.shown.len() {
            return;
        }
        self.stop();
        self.error = None;
        if !self.initialized {
            self.volume = crate::app::volume_to_percent(settings.volume);
            self.initialized = true;
        }
        let list = self.shown.clone();
        self.current = Some(list[i].clone());
        let (tx, input) = mpsc::channel();
        let (output, rx) = mpsc::channel();
        let (volume, device, buffer) = (
            self.volume,
            settings.audio_device.clone(),
            settings.audio_buffer_ms,
        );
        self.player = Some(Player { tx, rx });
        let mut order = Order::new(list.len(), i, self.repeat);
        if self.shuffle {
            order.shuffle(true);
        }
        self.lyrics = Loadable::Loading;
        let playback = Playback {
            list,
            order,
            volume,
            device,
            buffer,
            tap: self.tap.clone(),
        };
        thread::spawn(move || play(playback, input, output));
    }
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<String> {
        if self.scan_rx.is_some() || self.pick_rx.is_some() || self.player.is_some() {
            ctx.request_repaint_after(Duration::from_millis(180));
        }
        if let Some(rx) = &self.scan_rx {
            match rx.try_recv() {
                Ok(batch) => {
                    self.songs.extend(batch.songs);
                    self.errors = batch.errors;
                    if batch.done {
                        sort(&mut self.songs);
                        self.scan_rx = None;
                    }
                    self.filter();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.scan_rx = None;
                    self.errors = 1;
                }
                _ => {}
            }
        }
        while let Some(p) = &self.player {
            match p.rx.try_recv() {
                Ok(Update::Queue(songs)) => self.queue = songs,
                Ok(Update::Track(words)) => self.lyrics = Loadable::Loaded(words),
                Ok(Update::Progress(song, ms, paused)) => {
                    self.current = Some(song);
                    self.position = ms;
                    self.paused = paused;
                }
                Ok(Update::Failed(e)) => {
                    self.error = Some(e);
                    self.stop();
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => self.stop(),
            }
        }
        if let Some(rx) = &self.pick_rx {
            match rx.try_recv() {
                Ok(path) => {
                    self.pick_rx = None;
                    return path.map(|p| p.to_string_lossy().into_owned());
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pick_rx = None,
                _ => {}
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shuffle_keeps_track_and_repeat_wraps() {
        let mut order = Order::new(4, 2, RepeatMode::Off);
        order.shuffle(true);
        assert_eq!(order.indices[order.slot], 2);
        order.shuffle(false);
        assert_eq!(order.slot, 2);
        order.repeat = RepeatMode::Track;
        order.step(1, true);
        assert_eq!(order.slot, 2);
        order.step(1, false);
        assert_eq!(order.slot, 3);
        order.repeat = RepeatMode::Context;
        order.step(1, true);
        assert_eq!(order.slot, 0);
        order.step(-1, false);
        assert_eq!(order.slot, 3);
    }
}
