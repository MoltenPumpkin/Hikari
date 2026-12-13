//! Music, kept out of what Hikari hears.
//!
//! - Knowing when music plays: media players say so over MPRIS, and while the
//!   HUD is shown the speech worker also listens to the speakers' output, which
//!   catches anything else.
//! - While any music plays, open listening stops and requests need "Hikari"
//!   again. Where the sound goes isn't trusted: a headphone socket can as
//!   easily have speakers in it.
//! - The wake word gets stricter while music plays.
//! - When Hikari listens the music is turned down, while it speaks it comes up
//!   a little, and as soon as it has finished it goes back to where it was.
//! - The now-playing panel and its levels go to the shell.

use crate::sound_server;
use crate::state::Daemon;
use hikari_core::ipc::{Media, MediaLevels, MusicGuard, ToShell};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How loud (0 to 1, as from `engine::level`) the speakers must be to count as playing.
const LOUD: f32 = 0.3;
/// How long they must stay that loud.
const SUSTAIN: Duration = Duration::from_millis(1500);
/// How long music counts as playing after it goes quiet (pauses between songs).
const HANGOVER: Duration = Duration::from_secs(4);
/// How long after Hikari finishes before the music comes back up: hardly at
/// all, only so a turn that follows straight on keeps it down.
const UNDUCK_AFTER: Duration = Duration::from_millis(150);
/// How long music counts as playing after a command starts it, before any
/// player reports it.
const EXPECTED: Duration = Duration::from_secs(6);
/// The longest the music stays down, whatever happens.
const DUCK_AT_MOST: Duration = Duration::from_secs(60);

/// Sound from the speakers, as heard through their monitor.
#[derive(Debug, Default, Clone)]
pub struct Loudness {
    loud_since: Option<Instant>,
    sustained: bool,
    last_loud: Option<Instant>,
}

impl Loudness {
    /// A level reading. Hikari's own voice doesn't count as music.
    pub fn feed(&mut self, level: f32, own_voice: bool, now: Instant) {
        if own_voice {
            self.loud_since = None;
            return;
        }
        if level >= LOUD {
            let since = *self.loud_since.get_or_insert(now);
            self.last_loud = Some(now);
            if now.duration_since(since) >= SUSTAIN {
                self.sustained = true;
            }
        } else {
            self.loud_since = None;
        }
    }

    pub fn playing(&self, now: Instant) -> bool {
        self.sustained && self.last_loud.is_some_and(|t| now.duration_since(t) < HANGOVER)
    }

    /// Count it as still loud now (it was only turned down).
    pub fn touch(&mut self, now: Instant) {
        if self.sustained {
            self.last_loud = Some(now);
        }
    }

    /// Whether it has been loud long enough to count as music, however
    /// quiet it is right now (it may only have been turned down).
    pub fn heard_music(&self) -> bool {
        self.sustained
    }

    /// Forget it (the monitor stopped being listened to, or the player
    /// that was playing stopped).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// How to guard against music, given what is known.
pub fn guard(music: bool) -> MusicGuard {
    if music { MusicGuard::WakeWordOnly } else { MusicGuard::Off }
}

/// A stream Hikari turned down.
#[derive(Debug, Clone, PartialEq)]
pub struct Turned {
    pub index: u32,
    /// The app playing it (`Stream::key`), to find the stream that replaces it.
    pub app: String,
    /// Its volume before.
    pub before: Vec<u32>,
    /// What Hikari last set.
    pub set: Vec<u32>,
    /// The lowest Hikari set.
    pub low: Vec<u32>,
    /// The levels Hikari held it at (for listening, for speaking).
    pub rests: Vec<Vec<u32>>,
}

/// An app whose music Hikari brought back up, watched a while longer: a
/// player can put back a level Hikari had it at, because it remembers its
/// own volume (Spotify does, at its next song) or because the sound server
/// starts its next stream at the volume it remembers for the app.
#[derive(Debug, Clone, PartialEq)]
pub struct Owed {
    pub app: String,
    pub before: Vec<u32>,
    pub low: Vec<u32>,
    pub rests: Vec<Vec<u32>>,
    /// Until then, anywhere between the lowest level and where it was counts.
    pub any_until: Instant,
    /// Until then, one of the levels Hikari held it at counts.
    pub until: Instant,
}

/// How long anywhere in the range counts as left down: long enough for a
/// player's late echo of a fade.
const SETTLE: Duration = Duration::from_secs(6);
/// How long one of the levels Hikari held counts.
const OWED_FOR: Duration = Duration::from_secs(15 * 60);
/// When to look again after bringing the music back up.
const FOLLOW_UP_MS: [u64; 4] = [400, 1200, 2500, 5000];
/// How close to a level Hikari held counts as that level (2.5% of full).
const NEAR: u32 = 1638;

fn peak(v: &[u32]) -> u32 {
    v.iter().copied().max().unwrap_or(0)
}

fn percent(v: &[u32]) -> u32 {
    (peak(v) as f32 / 655.36).round() as u32
}

/// Whether a stream of an app Hikari brought back up is down where Hikari
/// had it: anywhere in the range shortly after, and later only at one of the
/// levels Hikari held it at, so a volume you choose yourself is left alone.
pub fn left_down(now: &[u32], o: &Owed, at: Instant) -> bool {
    let n = peak(now);
    if n + 1311 >= peak(&o.before) {
        return false;
    }
    (at < o.any_until && in_band(now, &o.before, &o.low)) || o.rests.iter().any(|r| peak(r).abs_diff(n) <= NEAR)
}

/// What was turned down, to put back.
#[derive(Debug, Clone, PartialEq)]
pub enum Ducked {
    /// Streams turned down.
    Volumes(Vec<Turned>),
    /// Players paused (by bus name), to resume.
    Paused(Vec<String>),
}

/// A volume `share` of `v` (raw, 65536 is 100%).
pub fn scaled(v: &[u32], share: f32) -> Vec<u32> {
    v.iter().map(|x| (*x as f32 * share).round() as u32).collect()
}

/// Whether a stream's volume is still what Hikari set (the user didn't
/// change it meanwhile), allowing for rounding.
pub fn untouched(now: &[u32], set: &[u32]) -> bool {
    now.len() == set.len() && now.iter().zip(set).all(|(a, b)| a.abs_diff(*b) <= 1311)
}

/// The music side of the daemon's state.
#[derive(Debug, Default)]
pub struct MusicState {
    pub media: Option<Media>,
    /// A player says it is playing.
    pub players_playing: bool,
    /// A command just started music: it counts as playing until then.
    pub expected_until: Option<Instant>,
    pub speakers: Loudness,
    pub guard: MusicGuard,
    pub ducked: Option<Ducked>,
    /// Apps to put right if a new stream of theirs starts low.
    pub owed: Vec<Owed>,
    /// Set while the music is meant to be down (from the moment it is asked).
    pub duck_since: Option<Instant>,
    /// The share of its volume the music is meant to be at while down.
    pub duck_share: f32,
    /// Down because Hikari listens (the gate is open), not because it speaks.
    pub duck_listening: bool,
    /// Bumped on every duck, so a late "bring it back up" from an earlier
    /// turn does nothing.
    pub duck_gen: u64,
    /// The wake-word sensitivity last sent to the worker.
    pub wake_sent: Option<f32>,
    /// The playback request last sent to the worker: (on, bands).
    pub playback_sent: Option<(bool, bool)>,
}

impl MusicState {
    pub fn music(&self, now: Instant) -> bool {
        // Turned down by Hikari, it is still playing: paused by Hikari, or
        // quieter on the speakers than it was. Once the player itself stops,
        // it isn't.
        let ducked = match &self.ducked {
            Some(Ducked::Paused(_)) => true,
            Some(Ducked::Volumes(_)) => self.speakers.heard_music(),
            None => false,
        };
        let expected = self.expected_until.is_some_and(|t| now < t);
        self.players_playing || self.speakers.playing(now) || ducked || expected
    }

    /// What the players say now. A player that was playing and stopped ends
    /// the music at once, rather than after the pause allowed between songs.
    pub fn set_players_playing(&mut self, playing: bool) {
        if self.players_playing && !playing && !matches!(self.ducked, Some(Ducked::Paused(_))) {
            self.speakers.reset();
        }
        self.players_playing = playing;
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Daemon {
    /// Music plays where the microphone can hear it: only requests that
    /// start with "Hikari" count.
    pub fn music_on_speakers(&self) -> bool {
        self.lock().music.guard == MusicGuard::WakeWordOnly
    }

    /// A command started music (`on`): treat it as playing straight away; or
    /// paused it: stop doing that.
    pub fn expect_music(self: &Arc<Self>, on: bool) {
        self.lock().music.expected_until = on.then(|| Instant::now() + EXPECTED);
        self.sync_music();
    }

    /// Once a second: what the players are doing, and act on it.
    pub async fn music_tick(self: &Arc<Self>) {
        let enabled = self.lock().config.voice.enabled;
        if !enabled {
            self.unduck_over(Duration::ZERO).await;
            return;
        }
        let snapshot = self.talk.commands.media_snapshot().await;
        // Any player playing counts, not only the one shown.
        let any_playing = self.talk.commands.any_playing().await;
        {
            let mut inner = self.lock();
            let m = &mut inner.music;
            m.set_players_playing(any_playing || snapshot.as_ref().is_some_and(|(p, _)| p.status == "Playing"));
            let ducked = m.duck_since.is_some() && m.duck_listening;
            let guard = m.guard;
            let media = snapshot.and_then(|(p, d)| {
                Some(Media {
                    player: p.identity.clone(),
                    title: d.title?,
                    artist: d.artist,
                    album: d.album,
                    playing: p.status == "Playing",
                    position_ms: d.position_us.map(|us| us / 1000),
                    read_at_ms: now_ms(),
                    length_ms: d.length_us.map(|us| us / 1000).filter(|ms| *ms > 0),
                    guard,
                    ducked,
                })
            });
            self.set_media(&mut inner, media);
        }
        self.sync_music();
        self.settle_owed().await;
    }

    /// Send the now-playing panel if it changed (ignoring the steady march of
    /// the position, which the UI moves on by itself).
    fn set_media(&self, inner: &mut crate::state::Inner, media: Option<Media>) {
        let same = match (&inner.music.media, &media) {
            (Some(a), Some(b)) => {
                let expected =
                    a.position_ms.map(|p| p + if a.playing { b.read_at_ms.saturating_sub(a.read_at_ms) } else { 0 });
                let drift = match (expected, b.position_ms) {
                    (Some(e), Some(p)) => e.abs_diff(p) > 2500,
                    (None, None) => false,
                    _ => true,
                };
                Media { position_ms: None, read_at_ms: 0, ..a.clone() }
                    == Media { position_ms: None, read_at_ms: 0, ..b.clone() }
                    && !drift
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            // A new song starting goes in the day's log.
            let new_song = media
                .as_ref()
                .filter(|m| m.playing && !m.title.is_empty())
                .filter(|m| inner.music.media.as_ref().is_none_or(|a| (&a.title, &a.artist) != (&m.title, &m.artist)));
            if let Some(m) = new_song {
                let text = match &m.artist {
                    Some(a) if !a.is_empty() => format!("{} — {a}", m.title),
                    _ => m.title.clone(),
                };
                self.log_into(inner, hikari_core::today::DayKind::Played, &text);
            }
            inner.music.media = media.clone();
            self.broadcast(ToShell::Media(media));
        }
    }

    /// Work out the guard and tell the worker what follows from it: whether
    /// to listen openly, how strict the wake word is, and whether to listen
    /// to the speakers.
    pub fn sync_music(self: &Arc<Self>) {
        let now = Instant::now();
        let (changed, wake, playback) = {
            let mut inner = self.lock();
            let visible = inner.visible;
            let (normal, strict) = (inner.config.voice.wake_sensitivity, inner.config.voice.music_wake_sensitivity);
            let m = &mut inner.music;
            let music = m.music(now);
            let new = guard(music);
            let changed = new != m.guard;
            m.guard = new;
            let want_wake = if new == MusicGuard::WakeWordOnly { strict } else { normal };
            let wake = (m.wake_sent != Some(want_wake)).then(|| {
                m.wake_sent = Some(want_wake);
                want_wake
            });
            // Listen to the speakers while the HUD shows (to notice music any
            // player doesn't report, and to draw it); bands only with music.
            let want_playback = (visible, visible && music);
            let playback = (m.playback_sent != Some(want_playback)).then(|| {
                m.playback_sent = Some(want_playback);
                want_playback
            });
            if !visible {
                m.speakers.reset();
            }
            if changed && let Some(media) = m.media.as_mut() {
                media.guard = new;
                let media = media.clone();
                self.broadcast(ToShell::Media(Some(media)));
            }
            (changed.then_some(new), wake, playback)
        };
        if let Some(value) = wake {
            self.talk.voice.send(hikari_audio::Request::WakeSensitivity { value });
        }
        if let Some((on, bands)) = playback {
            self.talk.voice.send(hikari_audio::Request::Playback { on, bands });
        }
        if let Some(g) = changed {
            tracing::info!("music: {}", describe(g));
            self.sync_attention();
        }
    }

    /// The worker heard the speakers.
    pub fn on_playback(self: &Arc<Self>, level: f32, bands: Vec<f32>, heard: f32, own_voice: bool) {
        let was = {
            let mut inner = self.lock();
            let now = Instant::now();
            let was = inner.music.music(now);
            inner.music.speakers.feed(level, own_voice, now);
            let is = inner.music.music(now);
            if inner.visible && !bands.is_empty() {
                self.broadcast(ToShell::MediaLevels(MediaLevels { bands, level, heard }));
            }
            (was, is)
        };
        if was.0 != was.1 {
            self.sync_music();
        }
    }

    /// Turn the music down while Hikari listens.
    pub fn duck(self: &Arc<Self>) {
        let share = self.lock().config.voice.duck_music;
        self.duck_to(share, true);
    }

    /// While Hikari speaks the music comes up a little from where it was
    /// while it listened (or goes down that far, if it wasn't down).
    pub fn duck_for_speech(self: &Arc<Self>) {
        let share = self.lock().config.voice.duck_music_speaking;
        self.duck_to(share, false);
    }

    fn duck_to(self: &Arc<Self>, share: f32, listening: bool) {
        let r#gen = {
            let mut inner = self.lock();
            if inner.music.guard != MusicGuard::WakeWordOnly {
                return;
            }
            let m = &mut inner.music;
            m.duck_gen += 1;
            m.duck_share = share;
            m.duck_listening = listening;
            m.duck_since.get_or_insert_with(Instant::now);
            let r#gen = m.duck_gen;
            self.show_gate(&mut inner, listening);
            r#gen
        };
        let wanted = WANTED.fetch_add(1, Ordering::SeqCst) + 1;
        let me = self.clone();
        tokio::spawn(async move {
            me.apply_duck(wanted).await;
            // Never leave it down for long.
            tokio::time::sleep(DUCK_AT_MOST).await;
            if me.lock().music.duck_gen == r#gen {
                me.unduck_now().await;
            }
        });
    }

    /// The gate on the now-playing panel: open while Hikari listens.
    fn show_gate(&self, inner: &mut crate::state::Inner, open: bool) {
        if let Some(m) = inner.music.media.as_mut().filter(|m| m.ducked != open) {
            m.ducked = open;
            let m = m.clone();
            self.broadcast(ToShell::Media(Some(m)));
        }
    }

    /// Bring the music to the share asked for: turn the streams down (or
    /// pause the players) the first time, after that only change how far.
    async fn apply_duck(self: &Arc<Self>, wanted: u64) {
        let _one = DUCKING.lock().await;
        let (share, ducked, over, owed) = {
            let inner = self.lock();
            if inner.music.duck_since.is_none() {
                // Brought back up meanwhile.
                return;
            }
            let over = Duration::from_millis(u64::from(inner.config.voice.duck_fade_ms));
            (inner.music.duck_share, inner.music.ducked.clone(), over, inner.music.owed.clone())
        };
        let ducked = match ducked {
            None if share >= 0.99 => return,
            None => match if share <= 0.01 { None } else { duck_streams(share, over, wanted, &owed).await } {
                Some(d) => {
                    // Volumes still owed from last time are part of this one now.
                    if let Ducked::Volumes(list) = &d {
                        self.lock().music.owed.retain(|o| list.iter().all(|t| t.app != o.app));
                    }
                    d
                }
                // No mixer to turn down (or asked to pause): pause the players.
                None => Ducked::Paused(self.talk.commands.pause_players().await),
            },
            Some(Ducked::Volumes(list)) => Ducked::Volumes(restep(list, share, over, wanted).await),
            Some(paused) => paused,
        };
        tracing::debug!("music down: {ducked:?}");
        self.lock().music.ducked = Some(ducked);
    }

    /// Bring the music back up shortly, unless Hikari is busy again by then.
    pub fn unduck_soon(self: &Arc<Self>) {
        let r#gen = {
            let inner = self.lock();
            if inner.music.ducked.is_none() && inner.music.duck_since.is_none() {
                return;
            }
            inner.music.duck_gen
        };
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(UNDUCK_AFTER).await;
            let busy = {
                let inner = me.lock();
                inner.music.duck_gen != r#gen
                    || matches!(
                        inner.voice.phase,
                        hikari_core::ipc::VoicePhase::Thinking | hikari_core::ipc::VoicePhase::Speaking
                    )
            };
            if busy {
                tracing::debug!("music stays down: Hikari is busy again");
            } else {
                me.unduck_now().await;
            }
        });
    }

    /// Put the music back as it was, fading it up.
    pub async fn unduck_now(self: &Arc<Self>) {
        let over = Duration::from_millis(u64::from(self.lock().config.voice.duck_fade_ms));
        self.unduck_over(over).await;
    }

    /// Put the music back as it was, taking `over` to do it. If Hikari wants
    /// it down again meanwhile, the fade stops where it got to.
    ///
    /// A player can replace its stream while it is turned down (Spotify does
    /// at each new song), and the sound server starts the new one at the
    /// volume it remembers for that app: the low one. So any stream of the
    /// same app that is still down in the range Hikari put it in comes back
    /// up too, and an app with no stream right now is put right when its next
    /// one starts.
    pub async fn unduck_over(self: &Arc<Self>, over: Duration) {
        {
            let inner = self.lock();
            if inner.music.ducked.is_none() && inner.music.duck_since.is_none() {
                return;
            }
        }
        let wanted = WANTED.fetch_add(1, Ordering::SeqCst) + 1;
        let _one = DUCKING.lock().await;
        let ducked = {
            let mut inner = self.lock();
            inner.music.duck_since = None;
            inner.music.speakers.touch(Instant::now());
            self.show_gate(&mut inner, false);
            inner.music.ducked.take()
        };
        tracing::debug!("music back up: {ducked:?}");
        match ducked {
            Some(Ducked::Volumes(list)) => {
                let now = sound_server::streams().await.unwrap_or_default();
                let found = still_down(&list, &now);
                for (t, s) in &found {
                    tracing::info!(
                        "music back up: {} (stream {}) {}% to {}%",
                        t.app,
                        s.index,
                        percent(&s.volume),
                        percent(&t.before)
                    );
                }
                let moves: Vec<_> =
                    found.iter().map(|(t, s)| (s.index, s.volume.clone(), fit(&t.before, s.volume.len()))).collect();
                let (reached, cut_short) = fade(&moves, over, wanted).await;
                if cut_short {
                    // Wanted down again: it carries on from where it got to.
                    let left: Vec<Turned> = found
                        .iter()
                        .zip(reached)
                        .filter_map(|((t, s), at)| {
                            let before = fit(&t.before, s.volume.len());
                            at.filter(|at| *at != before).map(|set| Turned {
                                index: s.index,
                                app: t.app.clone(),
                                low: fit(&t.low, s.volume.len()),
                                rests: t.rests.clone(),
                                before,
                                set,
                            })
                        })
                        .collect();
                    if !left.is_empty() {
                        self.lock().music.ducked = Some(Ducked::Volumes(left));
                    }
                    return;
                }
                // Keep an eye out for the music going back down afterwards.
                let at = Instant::now();
                {
                    let mut inner = self.lock();
                    for t in &list {
                        inner.music.owed.retain(|o| o.app != t.app);
                        inner.music.owed.push(Owed {
                            app: t.app.clone(),
                            before: t.before.clone(),
                            low: t.low.clone(),
                            rests: t.rests.clone(),
                            any_until: at + SETTLE,
                            until: at + OWED_FOR,
                        });
                    }
                }
                let me = self.clone();
                tokio::spawn(async move {
                    let start = tokio::time::Instant::now();
                    for ms in FOLLOW_UP_MS {
                        tokio::time::sleep_until(start + Duration::from_millis(ms)).await;
                        me.settle_owed().await;
                    }
                });
            }
            Some(Ducked::Paused(names)) => self.talk.commands.resume_players(&names).await,
            None => {}
        }
    }

    /// Put right a stream of an app Hikari brought back up that is down
    /// where Hikari had it again, while nothing is turned down.
    pub async fn settle_owed(self: &Arc<Self>) {
        let at = Instant::now();
        let owed = {
            let mut inner = self.lock();
            inner.music.owed.retain(|o| o.until > at);
            if inner.music.owed.is_empty() || inner.music.ducked.is_some() || inner.music.duck_since.is_some() {
                return;
            }
            inner.music.owed.clone()
        };
        // Not while the music is being moved.
        let Ok(_one) = DUCKING.try_lock() else { return };
        let Ok(now) = sound_server::streams().await else { return };
        for o in &owed {
            for s in now.iter().filter(|s| s.key() == o.app && left_down(&s.volume, o, at)) {
                let to = fit(&o.before, s.volume.len());
                tracing::info!(
                    "{} (stream {}) went back to {}%, where Hikari had it: putting it back to {}%",
                    o.app,
                    s.index,
                    percent(&s.volume),
                    percent(&to)
                );
                if let Err(e) = sound_server::set_volume(s.index, &to).await {
                    tracing::debug!("couldn't put {} back up: {e}", o.app);
                }
            }
        }
    }
}

/// One change to the music's volume at a time.
static DUCKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Bumped by every request to move the music: a fade under way for an older
/// one stops where it is, and the newer one carries on from there.
static WANTED: AtomicU64 = AtomicU64::new(0);

/// How often a fade sets the volume: smooth to the ear, without keeping the
/// sound server busy.
const FADE_STEP: Duration = Duration::from_millis(30);

/// A volume part of the way (`t`, 0 to 1) from `from` to `to`, eased at both
/// ends and even to the ear: the mixer's value is followed on a log scale,
/// except to or from silence.
pub fn between(from: &[u32], to: &[u32], t: f32) -> Vec<u32> {
    let t = t.clamp(0.0, 1.0);
    let e = t * t * (3.0 - 2.0 * t);
    from.iter()
        .zip(to)
        .map(|(&a, &b)| {
            if a == b || e >= 1.0 {
                return b;
            }
            let (fa, fb) = (a as f32, b as f32);
            let v = if a < 64 || b < 64 { fa + (fb - fa) * e } else { fa * (fb / fa).powf(e) };
            v.round() as u32
        })
        .collect()
}

/// Fade streams together, each `(index, from, to)`, over `over`. Returns
/// where each got to (`None` if it couldn't be set: it has gone), and whether
/// a newer request than `wanted` cut the fade short.
async fn fade(moves: &[(u32, Vec<u32>, Vec<u32>)], over: Duration, wanted: u64) -> (Vec<Option<Vec<u32>>>, bool) {
    let mut at: Vec<Option<Vec<u32>>> = moves.iter().map(|(_, from, _)| Some(from.clone())).collect();
    let steps = (over.as_millis() / FADE_STEP.as_millis()).max(1) as u32;
    let start = tokio::time::Instant::now();
    for k in 1..=steps {
        if WANTED.load(Ordering::SeqCst) != wanted {
            return (at, true);
        }
        let t = k as f32 / steps as f32;
        for ((index, from, to), at) in moves.iter().zip(at.iter_mut()) {
            if at.is_none() {
                continue;
            }
            let v = between(from, to, t);
            match sound_server::set_volume(*index, &v).await {
                Ok(()) => *at = Some(v),
                Err(e) => {
                    tracing::debug!("couldn't set stream {index}: {e}");
                    *at = None;
                }
            }
        }
        if k < steps {
            tokio::time::sleep_until(start + FADE_STEP * k).await;
        }
    }
    (at, false)
}

/// Move streams already turned down to `share` of their volume before,
/// leaving any whose volume someone else changed meanwhile.
/// Move streams already turned down to `share` of their volume before,
/// leaving any whose volume someone else changed meanwhile.
async fn restep(list: Vec<Turned>, share: f32, over: Duration, wanted: u64) -> Vec<Turned> {
    let now = sound_server::streams().await.unwrap_or_default();
    let moving: Vec<bool> = list
        .iter()
        .map(|t| {
            scaled(&t.before, share) != t.set
                && now.iter().any(|s| {
                    s.index == t.index
                        && s.key() == t.app
                        && (untouched(&s.volume, &t.set) || in_band(&s.volume, &t.before, &t.low))
                })
        })
        .collect();
    let moves: Vec<_> = list
        .iter()
        .zip(&moving)
        .filter(|(_, m)| **m)
        .map(|(t, _)| (t.index, t.set.clone(), scaled(&t.before, share)))
        .collect();
    let (mut reached, _) = fade(&moves, over, wanted).await;
    reached.reverse();
    list.into_iter()
        .zip(moving)
        .map(|(t, moved)| {
            let want = scaled(&t.before, share);
            let low = t.low.iter().zip(&want).map(|(a, b)| (*a).min(*b)).collect();
            let set = if moved { reached.pop().flatten().unwrap_or(t.set) } else { t.set };
            let mut rests = t.rests;
            if !rests.contains(&want) {
                rests.push(want);
            }
            Turned { set, low, rests, ..t }
        })
        .collect()
}

/// Turn every playing stream down to `share`, fading; `None` if there is
/// nothing to turn down this way. A stream still owed its volume from last
/// time goes back to that afterwards, not to the low one it has now.
async fn duck_streams(share: f32, over: Duration, wanted: u64, owed: &[Owed]) -> Option<Ducked> {
    let streams = match sound_server::streams().await {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!("can't list streams to turn down: {e}");
            return None;
        }
    };
    let at = Instant::now();
    let turned: Vec<Turned> = streams
        .into_iter()
        .filter(|s| !s.corked && !s.volume.is_empty())
        .map(|s| {
            let app = s.key();
            let before = owed
                .iter()
                .find(|o| o.app == app && left_down(&s.volume, o, at))
                .map_or_else(|| s.volume.clone(), |o| fit(&o.before, s.volume.len()));
            let to = scaled(&before, share);
            tracing::info!(
                "music down: {app} (stream {}) {}% to {}% (it was {}%)",
                s.index,
                percent(&s.volume),
                percent(&to),
                percent(&before)
            );
            Turned { index: s.index, app, low: to.clone(), rests: vec![to], before, set: s.volume }
        })
        .collect();
    let moves: Vec<_> = turned.iter().map(|t| (t.index, t.set.clone(), t.low.clone())).collect();
    let (reached, _) = fade(&moves, over, wanted).await;
    // A stream that went while it was being turned down is kept: the one that
    // replaces it is found by its app when the music comes back up.
    let done: Vec<Turned> = turned
        .into_iter()
        .zip(reached)
        .map(|(t, at)| {
            let set = at.unwrap_or_else(|| t.low.clone());
            Turned { set, ..t }
        })
        .collect();
    (!done.is_empty()).then_some(Ducked::Volumes(done))
}

/// Each stream Hikari turned down that is still down: its own, or another of
/// the same app that replaced it, at a volume in the range Hikari left it in.
pub fn still_down<'a>(
    list: &'a [Turned],
    now: &'a [sound_server::Stream],
) -> Vec<(&'a Turned, &'a sound_server::Stream)> {
    let mut out: Vec<(&Turned, &sound_server::Stream)> = Vec::new();
    for t in list {
        for s in now {
            let own = s.index == t.index;
            // Another turned-down stream's own stream is that one's to put back.
            let replacement = !list.iter().any(|o| o.index == s.index);
            if s.key() == t.app
                && (own || replacement)
                && !out.iter().any(|(_, o)| o.index == s.index)
                && (untouched(&s.volume, &t.set) || in_band(&s.volume, &t.before, &t.low))
            {
                out.push((t, s));
            }
        }
    }
    out
}

/// Whether a volume is in the range Hikari leaves a stream in while turned
/// down: under where it was, and no lower than the lowest Hikari set (the
/// sound server and the player may round it on the way).
pub fn in_band(now: &[u32], before: &[u32], low: &[u32]) -> bool {
    let peak = |v: &[u32]| v.iter().copied().max().unwrap_or(0);
    let (n, b, l) = (peak(now), peak(before), peak(low));
    n + 1311 < b && n as f32 + 1311.0 >= l as f32 * 0.85
}

/// `v` for a stream with `channels` channels (a new stream may have a
/// different number from the one it replaced).
pub fn fit(v: &[u32], channels: usize) -> Vec<u32> {
    if v.len() == channels { v.to_vec() } else { vec![v.iter().copied().max().unwrap_or(0); channels.max(1)] }
}

pub fn describe(g: MusicGuard) -> &'static str {
    match g {
        MusicGuard::Off => "nothing playing on the speakers",
        MusicGuard::WakeWordOnly => "playing on the speakers; say \"Hikari\" first",
    }
}

/// One line for `hikari status`.
pub fn status(m: &MusicState) -> String {
    match &m.media {
        Some(media) if media.playing && !media.title.is_empty() => {
            let by = media.artist.as_ref().map(|a| format!(" by {a}")).unwrap_or_default();
            format!("\"{}\"{by}, {}", media.title, describe(m.guard))
        }
        _ => describe(m.guard).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_must_last_to_count_and_lingers_between_songs() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut l = Loudness::default();
        // A short loud sound (a notification) is not music.
        l.feed(0.6, false, at(0));
        l.feed(0.6, false, at(500));
        l.feed(0.0, false, at(700));
        assert!(!l.playing(at(800)));
        // Loud for two seconds is.
        for ms in (1000..=3000).step_by(250) {
            l.feed(0.5, false, at(ms));
        }
        assert!(l.playing(at(3000)));
        // A gap between songs keeps it on; a long silence ends it.
        l.feed(0.0, false, at(4000));
        assert!(l.playing(at(5000)));
        assert!(!l.playing(at(8000)));
        // Hikari's own voice never counts.
        let mut l = Loudness::default();
        for ms in (0..=3000).step_by(250) {
            l.feed(0.9, true, at(ms));
        }
        assert!(!l.playing(at(3000)));
    }

    #[test]
    fn music_ends_when_the_player_stops() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut m = MusicState::default();
        m.set_players_playing(true);
        for ms in (0..=3000).step_by(250) {
            m.speakers.feed(0.6, false, at(ms));
        }
        assert!(m.music(at(3000)));
        // Turned down while Hikari speaks: still music.
        m.ducked = Some(Ducked::Volumes(Vec::new()));
        m.speakers.feed(0.1, false, at(3500));
        assert!(m.music(at(3600)));
        // Paused: over straight away, not four seconds later.
        m.set_players_playing(false);
        m.speakers.feed(0.0, false, at(3700));
        assert!(!m.music(at(3800)));
        // Music no player reports still lingers between songs.
        let mut m = MusicState::default();
        for ms in (0..=3000).step_by(250) {
            m.speakers.feed(0.6, false, at(ms));
        }
        m.speakers.feed(0.0, false, at(3200));
        assert!(m.music(at(5000)));
    }

    #[test]
    fn music_counts_as_soon_as_a_command_starts_it() {
        let t0 = Instant::now();
        let mut m = MusicState::default();
        assert!(!m.music(t0));
        m.expected_until = Some(t0 + EXPECTED);
        assert!(m.music(t0 + Duration::from_secs(1)), "before any player says so");
        assert!(!m.music(t0 + EXPECTED + Duration::from_millis(1)), "unless nothing ever played");
    }

    #[test]
    fn louder_while_speaking_than_listening() {
        let v = hikari_core::config::VoiceConfig::default();
        assert!(v.duck_music < v.duck_music_speaking && v.duck_music_speaking < 1.0);
        // Turned down, but still clearly heard (no more than 25 dB down).
        assert!(60.0 * v.duck_music.log10() > -25.0);
    }

    #[test]
    fn fades_are_smooth_and_land_exactly() {
        let (up, down) = (vec![65536, 65536], vec![26214, 26214]);
        assert_eq!(between(&up, &down, 0.0), up);
        assert_eq!(between(&up, &down, 1.0), down);
        // Every step moves the same way, by no more than a few dB.
        let steps: Vec<u32> = (0..=13).map(|k| between(&up, &down, k as f32 / 13.0)[0]).collect();
        for w in steps.windows(2) {
            assert!(w[1] <= w[0]);
            let db = 60.0 * (w[0] as f32 / w[1] as f32).log10();
            assert!(db < 4.0, "{db} dB in one step");
        }
        // Halfway on the ear's scale, not the mixer's.
        let mid = between(&up, &down, 0.5)[0] as f32 / 65536.0;
        assert!((mid - (0.4f32).sqrt()).abs() < 0.01, "{mid}");
        // To and from silence too.
        assert_eq!(between(&[0], &[30000], 1.0), vec![30000]);
        assert_eq!(between(&[30000], &[0], 0.5), vec![15000]);
    }

    fn stream(index: u32, app: &str, volume: &[u32]) -> sound_server::Stream {
        sound_server::Stream { index, app: app.into(), binary: String::new(), corked: false, volume: volume.to_vec() }
    }

    #[test]
    fn what_counts_as_still_turned_down() {
        let (before, low) = ([65536, 65536], [26214, 26214]);
        assert!(in_band(&[26214, 26214], &before, &low), "where Hikari left it");
        assert!(in_band(&[39322, 39322], &before, &low), "partway, as a fade left it");
        assert!(in_band(&[25000, 25000], &before, &low), "rounded a little by the player");
        assert!(!in_band(&[65536, 65536], &before, &low), "already back up");
        assert!(!in_band(&[64880, 64880], &before, &low), "as good as back up");
        assert!(!in_band(&[6554, 6554], &before, &low), "turned right down by someone else");
        assert!(!in_band(&[70000, 70000], &before, &low), "turned up by someone else");
    }

    #[test]
    fn a_stream_that_replaced_one_comes_back_up_too() {
        let t = |index, app: &str| Turned {
            index,
            app: app.into(),
            before: vec![65536, 65536],
            set: vec![26214, 26214],
            low: vec![26214, 26214],
            rests: vec![vec![26214, 26214]],
        };
        let list = [t(10, "spotify"), t(11, "firefox")];
        let now = [
            // Spotify's next song: a new stream, started at the low volume
            // (its name spelled differently makes no difference).
            stream(14, "Spotify", &[26214, 26214]),
            // Firefox's own stream, which someone turned right up meanwhile.
            stream(11, "Firefox", &[65536, 65536]),
            // Something else that was never turned down.
            stream(15, "mpv", &[30000, 30000]),
        ];
        let found: Vec<(u32, u32)> = still_down(&list, &now).iter().map(|(t, s)| (t.index, s.index)).collect();
        assert_eq!(found, [(10, 14)]);
        assert_eq!(fit(&[30000, 40000], 1), vec![40000]);
        assert_eq!(fit(&[30000], 2), vec![30000, 30000]);
    }

    #[test]
    fn what_counts_as_left_down_later() {
        let t0 = Instant::now();
        let o = Owed {
            app: "spotify".into(),
            before: vec![65536, 65536],
            low: vec![26214, 26214],
            rests: vec![vec![26214, 26214], vec![39322, 39322]],
            any_until: t0 + SETTLE,
            until: t0 + OWED_FOR,
        };
        let soon = t0 + Duration::from_secs(2);
        let later = t0 + Duration::from_secs(120);
        // Just after: anywhere in the range (a player's late echo of the fade).
        assert!(left_down(&[50000, 50000], &o, soon));
        assert!(left_down(&[26214, 26214], &o, soon));
        // Later: only where Hikari held it, give or take a little.
        assert!(left_down(&[26800, 26800], &o, later), "listening level, as Spotify put it back");
        assert!(left_down(&[39000, 39000], &o, later), "speaking level");
        assert!(!left_down(&[50000, 50000], &o, later), "a volume you chose yourself");
        assert!(!left_down(&[65536, 65536], &o, soon), "already up");
        assert!(!left_down(&[10000, 10000], &o, soon), "turned right down by you");
    }

    #[test]
    fn guards() {
        assert_eq!(guard(false), MusicGuard::Off);
        assert_eq!(guard(true), MusicGuard::WakeWordOnly);
    }

    #[test]
    fn volumes() {
        assert_eq!(scaled(&[65536, 32768], 0.2), vec![13107, 6554]);
        assert_eq!(scaled(&[65536], 0.1), vec![6554]);
        assert!(untouched(&[13107, 6554], &[13107, 6554]));
        assert!(untouched(&[13300, 6554], &[13107, 6554]));
        assert!(!untouched(&[40000, 6554], &[13107, 6554]));
        assert!(!untouched(&[13107], &[13107, 6554]));
    }
}
