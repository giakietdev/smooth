//! What is playing, from whichever app plays it.
use crate::image::{self, Pixels};
use crate::Post;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::*;
use windows_future::{AsyncStatus, IAsyncOperation};

type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;

#[derive(Clone, Debug)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<Pixels>>,
    pub playing: bool,
    /// Seconds at the moment `at`.
    pub position: f64,
    pub duration: f64,
    pub at: Instant,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    /// Its place among all that offer something to play, and how many these are.
    pub source: Option<usize>,
    pub sources: usize,
}
impl Track {
    pub fn now(&self) -> f64 {
        let p = self.position + if self.playing { self.at.elapsed().as_secs_f64() } else { 0.0 };
        if self.duration > 0.0 {
            p.min(self.duration)
        } else {
            p
        }
    }
}
impl PartialEq for Track {
    fn eq(&self, o: &Self) -> bool {
        let same_cover = match (&self.cover, &o.cover) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        same_cover
            && (&self.app, &self.title, &self.artist, self.playing, self.duration, self.can_next, self.can_prev, self.can_seek)
                == (&o.app, &o.title, &o.artist, o.playing, o.duration, o.can_next, o.can_prev, o.can_seek)
            && (self.source, self.sources) == (o.source, o.sources)
            && (self.now() - o.now()).abs() < 1.5
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    /// Sessions came or went; look again.
    Sessions,
    /// Something about the current one changed.
    Changed,
    /// Title or cover changed.
    Song,
    Toggle,
    Next,
    Prev,
    Seek(f64),
    /// Follow the one in this place.
    Source(usize),
    Players,
    Preview(u64, Button),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Previous,
    Play,
    Pause,
    Next,
}

/// Window previews need only the transport state, even for players that are not current.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub key: u64,
    pub app: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

struct Transport {
    key: u64,
    app: String,
    session: Session,
    token: i64,
}
impl Transport {
    fn new(key: u64, session: Session, tx: &Sender<Cmd>) -> Result<Self> {
        let app = session.SourceAppUserModelId()?.to_string();
        let tx = tx.clone();
        let token = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Cmd::Players);
            Ok(())
        }))?;
        Ok(Self { key, app, session, token })
    }

    fn state(&self) -> Result<Player> {
        let info = self.session.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        Ok(Player {
            key: self.key,
            app: self.app.clone(),
            playing,
            can_play_pause: c.IsPlayPauseToggleEnabled()? || if playing { c.IsPauseEnabled()? } else { c.IsPlayEnabled()? },
            can_prev: c.IsPreviousEnabled()?,
            can_next: c.IsNextEnabled()?,
        })
    }

    fn press(&self, button: Button) -> Result<()> {
        let s = &self.session;
        let info = s.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        match button {
            Button::Previous if c.IsPreviousEnabled()? => {
                s.TrySkipPreviousAsync()?;
            }
            Button::Next if c.IsNextEnabled()? => {
                s.TrySkipNextAsync()?;
            }
            Button::Pause if playing && c.IsPauseEnabled()? => {
                s.TryPauseAsync()?;
            }
            Button::Play if !playing && c.IsPlayEnabled()? => {
                s.TryPlayAsync()?;
            }
            Button::Play | Button::Pause if playing == (button == Button::Pause) && c.IsPlayPauseToggleEnabled()? => {
                s.TryTogglePlayPauseAsync()?;
            }
            _ => {}
        }
        Ok(())
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        let _ = self.session.RemovePlaybackInfoChanged(self.token);
    }
}

/// What Windows announced since the last look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct News {
    sessions: bool,
    players: bool,
    song: bool,
}
/// Players announce every change several times over, and Windows does it on threads of its own that are still busy with the session
/// when the first word arrives. So let it finish before asking the same session about it.
const SETTLE: Duration = Duration::from_millis(40);

/// All the news of a moment, up to the first thing the user wants, which does not wait.
fn gather(first: Cmd, rx: &Receiver<Cmd>) -> (News, Option<Cmd>) {
    let (mut news, mut next, until) = (News::default(), first, Instant::now() + SETTLE);
    loop {
        match next {
            Cmd::Sessions => news.sessions = true,
            Cmd::Players => news.players = true,
            Cmd::Song => news.song = true,
            Cmd::Changed => {}
            wish => return (news, Some(wish)),
        }
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(c) => next = c,
            Err(_) => return (news, None),
        }
    }
}

/// The answer of a player or of Windows. One that hangs must not keep this thread for ever.
fn answer<T: RuntimeType + 'static>(asked: Result<IAsyncOperation<T>>) -> Result<T> {
    let (asked, until) = (asked?, Instant::now() + Duration::from_secs(3));
    while asked.Status()? == AsyncStatus::Started {
        if Instant::now() > until {
            let _ = asked.Cancel();
            return Err(Error::from_hresult(windows::Win32::Foundation::E_ABORT));
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    asked.GetResults()
}
/// Windows refuses while players come and go. Without another try there would be no music until the next start.
fn manager() -> Option<Manager> {
    [0, 1, 2, 5, 15, 60, 300].into_iter().find_map(|wait| {
        std::thread::sleep(Duration::from_secs(wait));
        answer(Manager::RequestAsync()).ok()
    })
}

const TICKS: f64 = 1e7;

fn cover(r: &IRandomAccessStreamReference) -> Option<Pixels> {
    let s = answer(r.OpenReadAsync()).ok()?;
    let rd = DataReader::CreateDataReader(&s.GetInputStreamAt(0).ok()?).ok()?;
    // Some players do not know the size beforehand, or hand it over in pieces.
    let mut b = vec![];
    loop {
        let (at, n) = (b.len(), answer::<u32>(rd.LoadAsync(1 << 16).and_then(|a| a.cast())).ok()? as usize);
        if n == 0 {
            return image::decode(&b, 400).ok();
        }
        if at + n > 20_000_000 {
            return None;
        }
        b.resize(at + n, 0);
        rd.ReadBytes(&mut b[at..]).ok()?;
    }
}

static QUIET: Mutex<Vec<String>> = Mutex::new(vec![]);
/// These players only come up when no other one plays. `Cmd::Sessions` makes it count at once.
pub fn quiet(players: &[String]) {
    *QUIET.lock().unwrap() = players.to_vec();
}
/// Snapshot of a watched session's playback and timeline state, used to detect track changes
/// even when a browser forgets or delays `MediaPropertiesChanged`.
#[derive(Clone, Copy, Debug)]
struct Playback {
    playing: bool,
    position: f64,
    duration: f64,
    at: Instant,
}
impl Playback {
    fn from_track(t: &Track) -> Self {
        Self { playing: t.playing, position: t.position, duration: t.duration, at: t.at }
    }
    fn position_at(&self, now: Instant) -> f64 {
        let elapsed = if self.playing { now.saturating_duration_since(self.at).as_secs_f64() } else { 0.0 };
        let p = self.position + elapsed;
        if self.duration > 0.0 {
            p.min(self.duration)
        } else {
            p
        }
    }
}

/// Whether a playback or timeline change on the same session looks like a new track or resumed
/// video whose metadata should be re-read even without `MediaPropertiesChanged`.
fn should_refresh_song(prev: Option<Playback>, cur: Playback, seeking: bool) -> bool {
    let Some(was) = prev else { return false };
    // Paused -> Playing: catches resuming a tab or switching from a paused tab to a playing one.
    if !was.playing && cur.playing {
        return true;
    }
    let elapsed = cur.at.saturating_duration_since(was.at).as_secs_f64();
    // Duration shrank, or jumped ahead faster than real-time livestream DVR growth.
    if cur.duration + 1.5 < was.duration || cur.duration > was.duration + elapsed + 2.0 {
        return true;
    }
    // Timeline jumped back near the start of a new video/track (ignore our own Seek command).
    if !seeking && cur.position < 3.0 && was.position_at(cur.at) > cur.position + 3.0 {
        return true;
    }
    false
}

/// Which player key to follow instead of `current`, if any (`None` keeps Windows' `current`).
/// If `current` is quiet, prefer a loud playing player or keep a loud `before`.
/// If `current` is loud but paused, follow a loud playing player (including another session of the same browser).
fn follow_key(current: (&str, Option<u64>, bool), before: (&str, Option<u64>), players: &[Player], quiet: &[String]) -> Option<u64> {
    let (cur_app, cur_key, cur_playing) = current;
    let (before_app, before_key) = before;
    let loud = |p: &&Player| !quiet.contains(&p.app);
    let is_before = |p: &&Player| match before_key {
        Some(k) => p.key == k,
        None => !before_app.is_empty() && p.app == before_app,
    };
    let is_current = |p: &&Player| cur_key.is_some_and(|k| p.key == k);
    let playing = || players.iter().filter(loud).find(|p| p.playing && is_before(p)).or_else(|| players.iter().filter(loud).find(|p| p.playing && !is_current(p)));

    if quiet.iter().any(|q| q == cur_app) {
        return playing().or_else(|| players.iter().filter(loud).find(is_before)).map(|p| p.key);
    }
    if cur_playing {
        return None;
    }
    playing().map(|p| p.key)
}

fn transport_key(transports: &[Transport], session: &Session, app: &str) -> Option<u64> {
    transports.iter().find(|t| t.session == *session).map(|t| t.key).or_else(|| {
        let mut same = transports.iter().filter(|t| t.app == app);
        same.next().filter(|_| same.next().is_none()).map(|t| t.key)
    })
}

/// Whether `chosen` refers to the same watched session, accounting for fresh WinRT wrappers
/// while still distinguishing multiple sessions of the same browser by transport key.
fn same_session(same_obj: bool, before: (Option<u64>, &str), chosen: (Option<u64>, &str), reselect: bool) -> bool {
    if same_obj {
        return true;
    }
    match (before.0, chosen.0) {
        (Some(a), Some(b)) => a == b,
        (None, None) => !reselect && !chosen.1.is_empty() && chosen.1 == before.1,
        _ => false,
    }
}

struct Watch {
    session: Session,
    tokens: [i64; 3],
}
impl Watch {
    fn new(session: Session, tx: &Sender<Cmd>) -> Result<Watch> {
        let send = |c: Cmd| {
            let tx = tx.clone();
            move || {
                let _ = tx.send(c);
                Ok(())
            }
        };
        let (a, b, c) = (send(Cmd::Song), send(Cmd::Changed), send(Cmd::Changed));
        let tokens = [
            session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| a()))?,
            session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| b()))?,
            session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| c()))?,
        ];
        Ok(Watch { session, tokens })
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.session.RemoveMediaPropertiesChanged(self.tokens[0]);
        let _ = self.session.RemovePlaybackInfoChanged(self.tokens[1]);
        let _ = self.session.RemoveTimelinePropertiesChanged(self.tokens[2]);
    }
}

fn name(s: &Session) -> String {
    s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default()
}
/// The place of a player among all of them. Windows may hand out another object for the same one; then its name tells, if it is
/// the only one of that name. A browser can have several.
fn place<T: PartialEq>(all: &[T], one: &T, app: &str, name: impl Fn(&T) -> String) -> Option<usize> {
    all.iter().position(|x| x == one).or_else(|| {
        let mut same = (0..all.len()).filter(|i| name(&all[*i]) == app);
        same.next().filter(|_| same.next().is_none())
    })
}

fn read(s: &Session, song: &(String, String, Option<Arc<Pixels>>), all: &[Session]) -> Result<(Track, f64)> {
    let i = s.GetPlaybackInfo()?;
    let c = i.Controls()?;
    let t = s.GetTimelineProperties()?;
    let playing = i.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let start = (t.StartTime()?.Duration as f64 / TICKS).max(0.0);
    let end = t.EndTime()?.Duration as f64 / TICKS - start;
    // The position is as old as its timestamp says.
    let stamp = t.LastUpdatedTime()?.UniversalTime as f64 / TICKS - 11_644_473_600.0;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let age = if playing && stamp > 1e9 { (now - stamp).clamp(0.0, 6.0 * 3600.0) } else { 0.0 };
    Ok((
        Track {
            app: name(s),
            title: song.0.clone(),
            artist: song.1.clone(),
            cover: song.2.clone(),
            playing,
            position: (t.Position()?.Duration as f64 / TICKS - start + age).max(0.0),
            duration: end.max(0.0),
            at: Instant::now(),
            can_next: c.IsNextEnabled()?,
            can_prev: c.IsPreviousEnabled()?,
            can_seek: c.IsPlaybackPositionEnabled()? && end > 0.0,
            source: place(all, s, &name(s), name),
            sources: all.len(),
        },
        start,
    ))
}

pub fn start(post: Post<Option<Track>>, post_players: Post<Vec<Player>>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("media", move || {
        let Some(m) = manager() else { return };
        let send = own.clone();
        let _ = m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = send.send(Cmd::Sessions);
            Ok(())
        }));
        let send = own.clone();
        let _ = m.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = send.send(Cmd::Sessions);
            Ok(())
        }));
        let mut watch: Option<Watch> = None;
        let mut picked: Option<(Session, String)> = None;
        let mut song = (String::new(), String::new(), None);
        // Has a missing title or cover been asked for a second time?
        let mut again = false;
        let mut prev_playback: Option<Playback> = None;
        let mut sought_at: Option<Instant> = None;
        let mut last: Option<Track> = None;
        let mut start = 0.0f64;
        let (mut news, mut wish) = (News { sessions: true, ..Default::default() }, None);
        let mut transports = Vec::new();
        let mut players = Vec::new();
        let mut sequence = 0;
        let mut all: Vec<Session> = vec![];
        loop {
            if news.sessions {
                all = m.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
                // Windows also says so when only the current player changes: a session that is still there keeps its key
                // and its subscription. A stale preview click must never control a replacement session.
                let mut old = std::mem::take(&mut transports);
                transports = all
                    .iter()
                    .filter_map(|s| match old.iter().position(|t: &Transport| t.session == *s) {
                        Some(i) => Some(old.swap_remove(i)),
                        None => {
                            sequence += 1;
                            Transport::new(sequence, s.clone(), &own).ok()
                        }
                    })
                    .collect();
            }
            if let Some(Cmd::Preview(key, button)) = wish {
                if let Some(p) = transports.iter().find(|p| p.key == key) {
                    let _ = p.press(button);
                }
            }
            if news.sessions || news.players {
                let next: Vec<_> = transports.iter().filter_map(|p| p.state().ok()).collect();
                if players != next {
                    players = next;
                    post_players(players.clone());
                }
            }
            let other = match wish {
                Some(Cmd::Source(i)) => all.get(i).map(|s| (s.clone(), name(s))),
                _ => None,
            };
            let turn = other.is_some();
            picked = other.or(picked);
            let quiet = QUIET.lock().unwrap().clone();
            if news.sessions || turn || watch.is_none() || news.players {
                let before = watch.as_ref().map(|w| name(&w.session)).unwrap_or_default();
                let before_key = watch.as_ref().and_then(|w| transport_key(&transports, &w.session, &before));
                let chosen: Option<(Session, Option<u64>)> = picked
                    .as_ref()
                    .and_then(|(s, app)| {
                        let s = all[place(&all, s, app, name)?].clone();
                        let k = transport_key(&transports, &s, app);
                        Some((s, k))
                    })
                    .or_else(|| {
                        if let Ok(current) = m.GetCurrentSession() {
                            let id = name(&current);
                            let cur_key = transport_key(&transports, &current, &id);
                            let cur_playing = current
                                .GetPlaybackInfo()
                                .and_then(|i| i.PlaybackStatus())
                                .map(|s| s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                                .unwrap_or_else(|_| cur_key.and_then(|k| players.iter().find(|p| p.key == k)).is_some_and(|p| p.playing));
                            if let Some(key) = follow_key((&id, cur_key, cur_playing), (&before, before_key), &players, &quiet) {
                                if let Some(t) = transports.iter().find(|t| t.key == key) {
                                    return Some((t.session.clone(), Some(key)));
                                }
                            }
                            Some((current, cur_key))
                        } else {
                            let loud = |p: &&Player| !quiet.contains(&p.app);
                            let key = players.iter().filter(loud).find(|p| p.playing).map(|p| p.key)?;
                            let t = transports.iter().find(|t| t.key == key)?;
                            Some((t.session.clone(), Some(key)))
                        }
                    });
                // Without news of sessions they are the ones they were, whatever object Windows hands out for them.
                let same = match (&watch, &chosen) {
                    (None, None) => true,
                    (Some(w), Some((c, chosen_key))) => same_session(w.session == *c, (before_key, &before), (*chosen_key, &name(c)), news.sessions || turn),
                    _ => false,
                };
                if !same {
                    watch = chosen.and_then(|(c, _)| Watch::new(c, &own).ok());
                    song = Default::default();
                    prev_playback = None;
                    again = false;
                    sought_at = None;
                    news.song = true;
                }
            }
            let mut got = None;
            if let Some(w) = &watch {
                let s = &w.session;
                if matches!(wish, Some(Cmd::Seek(_))) {
                    sought_at = Some(Instant::now());
                }
                let _ = match wish {
                    Some(Cmd::Toggle) => s.TryTogglePlayPauseAsync().map(|_| ()),
                    Some(Cmd::Next) => s.TrySkipNextAsync().map(|_| ()),
                    Some(Cmd::Prev) => s.TrySkipPreviousAsync().map(|_| ()),
                    Some(Cmd::Seek(t)) => s.TryChangePlaybackPositionAsync(((t.max(0.0) + start) * TICKS) as i64).map(|_| ()),
                    _ => Ok(()),
                };
                // Read synchronous playback/timeline first so we can spot track changes even when
                // a browser forgets or delays `MediaPropertiesChanged`.
                got = read(s, &song, &all).ok();
                if let Some((t, _)) = &got {
                    let cur = Playback::from_track(t);
                    let seeking = sought_at.is_some_and(|at| at.elapsed() < Duration::from_secs(2));
                    if !news.song && should_refresh_song(prev_playback, cur, seeking) {
                        news.song = true;
                    }
                    prev_playback = Some(cur);
                }
                if !(news.song || again) && (song.0.is_empty() || song.2.is_none()) {
                    (news.song, again) = (true, true);
                }
                if news.song {
                    if let Ok(p) = answer(s.TryGetMediaPropertiesAsync()) {
                        let title = p.Title().map(|t| t.to_string()).unwrap_or_default();
                        let artist = p.Artist().map(|t| t.to_string()).unwrap_or_default();
                        let new = p.Thumbnail().ok().and_then(|t| cover(&t));
                        // Keep the same picture object when nothing changed, so nothing is redrawn.
                        let keep = song.0 == title && song.1 == artist && song.2.as_deref() == new.as_ref();
                        if !keep {
                            again &= song.0 == title && song.1 == artist;
                            song = (title, artist, new.map(Arc::new));
                        }
                    }
                    if let Some((t, _)) = &mut got {
                        t.title = song.0.clone();
                        t.artist = song.1.clone();
                        t.cover = song.2.clone();
                    }
                }
            } else {
                song = Default::default();
                prev_playback = None;
                again = false;
                sought_at = None;
            }
            let got = got.filter(|(t, _)| !t.title.is_empty());
            start = got.as_ref().map_or(0.0, |(_, s)| *s);
            let now = got.map(|(t, _)| t);
            if now != last {
                last = now.clone();
                post(now);
            }
            (news, wish) = match rx.recv() {
                Ok(c) => gather(c, &rx),
                Err(_) => break,
            };
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_quiet_player_leaves_the_place_to_another() {
        let player = |key, app: &str, playing| Player { key, app: app.into(), playing, can_play_pause: true, can_prev: true, can_next: true };
        let quiet = ["video".to_string()];
        let both = [player(1, "video", true), player(2, "songs", true)];
        assert_eq!(follow_key(("video", Some(1), true), ("", None), &both, &[]), None);
        assert_eq!(follow_key(("video", Some(1), true), ("", None), &both, &quiet), Some(2));
        assert_eq!(follow_key(("songs", Some(2), true), ("", None), &both, &quiet), None);
        // Paused, it stays until something else plays.
        let paused = [player(1, "video", true), player(2, "songs", false), player(3, "radio", false)];
        assert_eq!(follow_key(("video", Some(1), true), ("songs", Some(2)), &paused, &quiet), Some(2));
        assert_eq!(follow_key(("video", Some(1), true), ("", None), &paused, &quiet), None);
    }
    #[test]
    fn paused_current_follows_playing_session_and_respects_quiet_and_same_app() {
        let player = |key, app: &str, playing| Player { key, app: app.into(), playing, can_play_pause: true, can_prev: true, can_next: true };
        // Default quiet = []: paused current switches to another playing session.
        let mixed = [player(1, "coccoc", false), player(2, "spotify", true)];
        assert_eq!(follow_key(("coccoc", Some(1), false), ("coccoc", Some(1)), &mixed, &[]), Some(2));
        // Quiet player that is playing must NOT steal focus from paused loud current.
        assert_eq!(follow_key(("coccoc", Some(1), false), ("coccoc", Some(1)), &mixed, &["spotify".into()]), None);
        // Two sessions of the same browser: paused session #1 yields to playing session #2.
        let same_browser = [player(1, "coccoc", false), player(2, "coccoc", true)];
        assert_eq!(follow_key(("coccoc", Some(1), false), ("coccoc", Some(1)), &same_browser, &[]), Some(2));
        assert!(!same_session(false, (Some(1), "coccoc"), (Some(2), "coccoc"), false));
        assert!(same_session(false, (Some(2), "coccoc"), (Some(2), "coccoc"), false));
        // When multiple loud players are playing and current pauses, prefer the previously watched one.
        let multi = [player(1, "coccoc", false), player(2, "edge", true), player(3, "music", true)];
        assert_eq!(follow_key(("coccoc", Some(1), false), ("music", Some(3)), &multi, &[]), Some(3));
        // When every player is paused, stay on Windows' current session.
        let idle = [player(1, "coccoc", false), player(2, "spotify", false)];
        assert_eq!(follow_key(("coccoc", Some(1), false), ("coccoc", Some(1)), &idle, &[]), None);
    }
    #[test]
    fn refresh_song_detects_track_change_without_spamming_normal_or_live_playback() {
        let t0 = Instant::now();
        let pb = |playing, position, duration, dt_ms| Playback { playing, position, duration, at: t0 + Duration::from_millis(dt_ms) };
        let playing_a = pb(true, 40.0, 180.0, 0);
        // First observation on a session is already fetched by news.song.
        assert!(!should_refresh_song(None, playing_a, false));
        // Normal playback ticks and pausing do not re-read metadata.
        assert!(!should_refresh_song(Some(playing_a), pb(true, 45.0, 180.0, 5_000), false));
        assert!(!should_refresh_song(Some(playing_a), pb(false, 45.0, 180.0, 5_000), false));
        // Livestream DVR window growing at 1x speed does not spam async metadata reads.
        assert!(!should_refresh_song(Some(pb(true, 118.0, 120.0, 0)), pb(true, 123.0, 125.0, 5_000), false));
        // Paused -> Playing refreshes metadata (catches switching from a paused tab to a playing one).
        assert!(should_refresh_song(Some(pb(false, 40.0, 180.0, 0)), pb(true, 40.0, 180.0, 500), false));
        // Abrupt duration shrink or jump detects a new video even while continuously playing.
        assert!(should_refresh_song(Some(playing_a), pb(true, 1.0, 15.0, 500), false));
        assert!(should_refresh_song(Some(pb(true, 8.0, 15.0, 0)), pb(true, 1.0, 300.0, 500), false));
        // Timeline reset to start detects auto-next even when the next video has the exact same duration.
        assert!(should_refresh_song(Some(pb(true, 14.0, 15.0, 0)), pb(true, 0.2, 15.0, 1_000), false));
        // User's own Seek back to 0:00 on the same track does not trigger a spurious refresh.
        assert!(!should_refresh_song(Some(playing_a), pb(true, 0.0, 180.0, 500), true));
    }
    #[test]
    fn a_player_is_found_by_its_name_only_if_that_is_its_own() {
        let name = |s: &(i32, &str)| s.1.to_string();
        let all = [(1, "browser"), (2, "browser"), (3, "songs")];
        assert_eq!(place(&all, &(2, "browser"), "browser", name), Some(1));
        assert_eq!(place(&all, &(7, "songs"), "songs", name), Some(2));
        assert_eq!(place(&all, &(7, "browser"), "browser", name), None);
        assert_eq!(place(&all, &(7, "radio"), "radio", name), None);
    }
    #[test]
    fn news_come_together_and_wishes_at_once() {
        let (tx, rx) = channel();
        [Cmd::Players, Cmd::Changed, Cmd::Song, Cmd::Changed].iter().for_each(|c| tx.send(*c).unwrap());
        assert_eq!(gather(Cmd::Changed, &rx), (News { players: true, song: true, sessions: false }, None));
        [Cmd::Toggle, Cmd::Changed].iter().for_each(|c| tx.send(*c).unwrap());
        assert_eq!(gather(Cmd::Sessions, &rx), (News { sessions: true, ..Default::default() }, Some(Cmd::Toggle)));
        assert_eq!(rx.try_recv(), Ok(Cmd::Changed), "what came later is still there");
    }
}
