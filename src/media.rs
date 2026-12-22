//! Lo que está sonando (Spotify, navegador, Reproductor multimedia...) a través de los
//! controles multimedia del sistema (`GlobalSystemMediaTransportControlsSessionManager`).
//!
//! Un hilo propio escucha los eventos del sistema; solo trabaja cuando algo cambia (y cada 5 s
//! para corregir la posición). La carátula se lee una vez por canción.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, IStream};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_MEDIA: u32 = 0x8000 + 3; // WM_APP + 3

#[derive(Clone, Debug, Default)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Identificador de la app que suena (`Spotify.exe`, `Chrome`, un AUMID...).
    pub source: String,
    pub playing: bool,
    /// Posición en segundos en el instante `at`.
    pub position: f64,
    pub duration: f64,
    pub at: Option<Instant>,
    /// Carátula codificada (PNG/JPEG); `thumb_id` cambia con cada carátula nueva.
    pub thumb: Option<Arc<Vec<u8>>>,
    pub thumb_id: u64,
}

impl Media {
    /// Posición estimada ahora mismo.
    pub fn position_now(&self) -> f64 {
        let mut p = self.position;
        if self.playing {
            if let Some(at) = self.at {
                p += at.elapsed().as_secs_f64();
            }
        }
        if self.duration > 0.0 { p.min(self.duration) } else { p }
    }

    /// Nombre corto de la app de origen.
    pub fn source_name(&self) -> String {
        let s = self.source.trim_end_matches(".exe").trim_end_matches(".EXE");
        let s = s.rsplit('!').next().unwrap_or(s);
        let s = s.split('_').next().unwrap_or(s);
        let s = s.rsplit('.').next().unwrap_or(s);
        match s.to_lowercase().as_str() {
            "spotify" => "Spotify".into(),
            "chrome" => "Google Chrome".into(),
            "msedge" => "Microsoft Edge".into(),
            "firefox" => "Firefox".into(),
            "zunemusic" | "mediaplayer" => "Reproductor multimedia".into(),
            _ => s.to_string(),
        }
    }
}

pub type Shared = Arc<Mutex<Option<Media>>>;

pub enum Cmd {
    PlayPause,
    Next,
    Prev,
}

enum Msg {
    Refresh,
    Cmd(Cmd),
}

static TX: OnceLock<Sender<Msg>> = OnceLock::new();

pub fn command(c: Cmd) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Msg::Cmd(c));
    }
}

fn now_ticks() -> i64 {
    let ft: FILETIME = unsafe { GetSystemTimeAsFileTime() };
    ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64
}

fn read_thumb(session: &Session) -> Option<Vec<u8>> {
    let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let r = props.Thumbnail().ok()?;
    let ras = r.OpenReadAsync().ok()?.join().ok()?;
    let size = ras.Size().ok()? as usize;
    if size == 0 || size > 8 * 1024 * 1024 {
        return None;
    }
    unsafe {
        let stream: IStream = CreateStreamOverRandomAccessStream(&ras).ok()?;
        let mut buf = vec![0u8; size];
        let mut total = 0usize;
        while total < size {
            let mut got = 0u32;
            let hr = stream.Read(buf[total..].as_mut_ptr() as _, (size - total) as u32, Some(&mut got));
            if hr.is_err() || got == 0 {
                break;
            }
            total += got as usize;
        }
        buf.truncate(total);
        (total > 0).then_some(buf)
    }
}

struct Worker {
    hwnd: isize,
    shared: Shared,
    tx: Sender<Msg>,
    manager: Manager,
    session: Option<Session>,
    tokens: Vec<i64>,
    last_track: String,
    thumb_seq: u64,
}

impl Worker {
    fn hook_session(&mut self) {
        if let Some(old) = self.session.take() {
            for (i, t) in self.tokens.drain(..).enumerate() {
                let _ = match i {
                    0 => old.RemoveMediaPropertiesChanged(t),
                    1 => old.RemovePlaybackInfoChanged(t),
                    _ => old.RemoveTimelinePropertiesChanged(t),
                };
            }
        }
        let Ok(s) = self.manager.GetCurrentSession() else { return };
        macro_rules! handler {
            () => {{
                let tx = self.tx.clone();
                TypedEventHandler::new(move |_, _| {
                    let _ = tx.send(Msg::Refresh);
                    Ok(())
                })
            }};
        }
        let t1 = s.MediaPropertiesChanged(&handler!()).unwrap_or(0);
        let t2 = s.PlaybackInfoChanged(&handler!()).unwrap_or(0);
        let t3 = s.TimelinePropertiesChanged(&handler!()).unwrap_or(0);
        self.tokens = vec![t1, t2, t3];
        self.session = Some(s);
    }

    fn snapshot(&mut self) -> Option<Media> {
        let s = self.session.as_ref()?;
        let props = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let title = props.Title().map(|h| h.to_string()).unwrap_or_default();
        let artist = props.Artist().map(|h| h.to_string()).unwrap_or_default();
        let album = props.AlbumTitle().map(|h| h.to_string()).unwrap_or_default();
        if title.is_empty() && artist.is_empty() {
            return None;
        }
        let playing = s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).map(|st| st == Status::Playing).unwrap_or(false);
        let (mut position, mut duration) = (0.0, 0.0);
        if let Ok(tl) = s.GetTimelineProperties() {
            let pos = tl.Position().map(|t| t.Duration).unwrap_or(0) as f64 / 1e7;
            let end = tl.EndTime().map(|t| t.Duration).unwrap_or(0) as f64 / 1e7;
            let start = tl.StartTime().map(|t| t.Duration).unwrap_or(0) as f64 / 1e7;
            duration = (end - start).max(0.0);
            position = (pos - start).max(0.0);
            if playing {
                if let Ok(upd) = tl.LastUpdatedTime() {
                    let ago = (now_ticks() - upd.UniversalTime) as f64 / 1e7;
                    if (0.0..3600.0).contains(&ago) {
                        position += ago;
                    }
                }
            }
        }
        let source = s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
        let track = format!("{source}|{title}|{artist}|{album}");
        let prev = self.shared.lock().ok().and_then(|g| g.clone());
        let (thumb, thumb_id) = match prev {
            Some(p) if track == self.last_track && p.thumb.is_some() => (p.thumb, p.thumb_id),
            _ => {
                // Algunas apps publican la carátula un instante después del título.
                let t = read_thumb(s).map(Arc::new);
                self.thumb_seq += 1;
                (t, self.thumb_seq)
            }
        };
        self.last_track = track;
        Some(Media { title, artist, album, source, playing, position, duration, at: Some(Instant::now()), thumb, thumb_id })
    }

    fn publish(&mut self) {
        let m = self.snapshot();
        if let Ok(mut g) = self.shared.lock() {
            *g = m;
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_MEDIA, WPARAM(0), LPARAM(0));
        }
    }

    /// Los cambios llegan por avisos; cada medio minuto se repasa por si se escapó alguno.
    fn run(&mut self, rx: Receiver<Msg>) {
        self.hook_session();
        self.publish();
        loop {
            match rx.recv_timeout(Duration::from_secs(30)) {
                Ok(Msg::Refresh) => {
                    // Agrupar ráfagas de eventos.
                    std::thread::sleep(Duration::from_millis(60));
                    while rx.try_recv().is_ok() {}
                    if self.manager.GetCurrentSession().ok() != self.session {
                        self.hook_session();
                    }
                    self.publish();
                }
                Ok(Msg::Cmd(c)) => {
                    if let Some(s) = &self.session {
                        let op = match c {
                            Cmd::PlayPause => s.TryTogglePlayPauseAsync(),
                            Cmd::Next => s.TrySkipNextAsync(),
                            Cmd::Prev => s.TrySkipPreviousAsync(),
                        };
                        if let Ok(op) = op {
                            let _ = op.join();
                        }
                    }
                    std::thread::sleep(Duration::from_millis(150));
                    self.publish();
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.manager.GetCurrentSession().ok() != self.session {
                        self.hook_session();
                        self.publish();
                    } else if self.session.is_some() {
                        // Solo corrige la posición si suena algo.
                        let playing = self.shared.lock().ok().and_then(|g| g.as_ref().map(|m| m.playing)).unwrap_or(false);
                        if playing {
                            self.publish();
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

pub fn spawn(hwnd: HWND, shared: Shared) {
    let raw = hwnd.0 as isize;
    let (tx, rx) = mpsc::channel();
    let _ = TX.set(tx.clone());
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(manager) = Manager::RequestAsync().and_then(|op| op.join()) else { return };
        let t = tx.clone();
        let _ = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = t.send(Msg::Refresh);
            Ok(())
        }));
        let t = tx.clone();
        let _ = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = t.send(Msg::Refresh);
            Ok(())
        }));
        let mut w = Worker { hwnd: raw, shared, tx, manager, session: None, tokens: Vec::new(), last_track: String::new(), thumb_seq: 0 };
        w.run(rx);
    });
}

pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
