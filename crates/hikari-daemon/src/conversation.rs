//! Turning what was said into what Hikari does and says.
//!
//! Each utterance is routed into one or more commands. Confident matches run;
//! a command marked `confirm` asks first; a so-so match asks "Did you mean …?";
//! anything else gets an honest "I'm not sure". A question waits for yes, no,
//! cancel or skip, which work without the wake word for a few seconds.

use crate::state::Daemon;
use crate::voice::VoiceLink;
use hikari_audio::{Event, Sound};
use hikari_commands::schedule::{Item, Kind, Schedule};
use hikari_commands::{Commands, Context, Effect, Response};
use hikari_core::ipc::{Answer, Caption, CaptionKind, CommandInfo, Live, Speaker, VoicePhase, VoiceState};
use hikari_intents::normalize::{strip_wake, tokens};
use hikari_intents::{Level, Match, Part, Router};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

/// Said when nothing matches and there is no Claude to ask.
pub const NOT_SURE: &str = "I'm not sure how to do that on my own. If you add a Claude API key, I can ask Claude.";

/// How long a typed question stays open.
const TYPED_ANSWER_WINDOW: Duration = Duration::from_secs(120);
/// How long suggestions stay on screen after speech ends.
const SUGGESTIONS_LINGER: Duration = Duration::from_secs(8);
/// How long an alarm rings before giving up.
const RING_FOR: Duration = Duration::from_secs(60);

/// Where an utterance came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Voice,
    /// Heard while the HUD listens openly, without the wake word: it may not
    /// have been meant for Hikari, so only clear commands get a reply.
    Overheard,
    Typed {
        speak: bool,
    },
}

impl Source {
    /// Said aloud rather than typed.
    fn spoken(self) -> bool {
        matches!(self, Source::Voice | Source::Overheard)
    }

    fn speaks(self) -> bool {
        matches!(self, Source::Voice | Source::Overheard | Source::Typed { speak: true })
    }
}

/// An answer to a yes/no question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Yes,
    No,
    Cancel,
    Skip,
    /// Not an answer: a new request.
    Other,
}

/// Classify a short reply. Only the reply words and fillers may appear.
pub fn classify(text: &str) -> Reply {
    let all = tokens(text);
    let words: Vec<&str> = strip_wake(&all).iter().map(String::as_str).filter(|w| !matches!(*w, "|")).collect();
    let content: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| {
            !matches!(*w, "um" | "uh" | "erm" | "er" | "hmm" | "well" | "so" | "just" | "please" | "thank" | "you")
        })
        .collect();
    let joined = content.join(" ");
    const YES: &[&str] = &[
        "yes",
        "yeah",
        "yep",
        "yup",
        "yea",
        "sure",
        "ok",
        "okay",
        "go",
        "ahead",
        "do",
        "it",
        "affirmative",
        "correct",
        "right",
        "that",
        "is",
        "confirm",
        "confirmed",
        "absolutely",
        "of",
        "course",
        "definitely",
        "alright",
        "all",
        "proceed",
        "thing",
        "thanks",
    ];
    const STRONG_YES: &[&str] = &[
        "yes",
        "yeah",
        "yep",
        "yup",
        "yea",
        "sure",
        "ok",
        "okay",
        "affirmative",
        "correct",
        "confirm",
        "confirmed",
        "absolutely",
        "definitely",
        "alright",
        "proceed",
    ];
    const YES_PHRASES: &[&str] = &["do it", "go ahead", "go", "of course", "that is right", "all right"];
    const NO: &[&str] = &["no", "nope", "nah", "negative", "not", "do", "it", "way", "now", "that", "thanks"];
    const STRONG_NO: &[&str] = &["no", "nope", "nah", "negative"];
    const NO_PHRASES: &[&str] = &["do not", "do not do it", "not now"];
    const CANCEL: &[&str] =
        &["cancel", "stop", "never mind", "nevermind", "forget it", "abort", "cancel that", "cancel all"];
    const SKIP: &[&str] = &["skip", "skip it", "skip that", "next", "skip this one", "pass"];
    if joined.is_empty() {
        // "please" alone reads as yes after a question.
        return if words.contains(&"please") { Reply::Yes } else { Reply::Other };
    }
    let all_in = |set: &[&str]| content.iter().all(|w| set.contains(w));
    let any_in = |set: &[&str]| content.iter().any(|w| set.contains(w));
    if CANCEL.contains(&joined.as_str()) {
        Reply::Cancel
    } else if SKIP.contains(&joined.as_str()) {
        Reply::Skip
    } else if NO_PHRASES.contains(&joined.as_str()) || (all_in(NO) && any_in(STRONG_NO)) {
        Reply::No
    } else if YES_PHRASES.contains(&joined.as_str()) || (all_in(YES) && any_in(STRONG_YES)) {
        Reply::Yes
    } else {
        Reply::Other
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Confirm,
    DidYouMean,
}

struct Pending {
    ask: Ask,
    command: String,
    m: Match,
    /// The rest of a several-command utterance, run after the answer.
    rest: Vec<Part>,
    asked: Instant,
    typed: bool,
}

struct Talk {
    pending: Option<Pending>,
    /// The last thing said, for "say that again".
    last: Option<Answer>,
    /// The speech id of an open question, to start listening once it is asked.
    question_id: Option<u64>,
    /// A song to play once this turn's reply is spoken.
    then_play: Option<String>,
    /// The speech id to wait for, and the song to play after it.
    after_speech: Option<(u64, String)>,
}

/// The conversation: routing, questions, and what to say.
pub struct Conversation {
    router: RwLock<Arc<Router>>,
    spec_errors: Mutex<Vec<String>>,
    pub commands: Arc<Commands>,
    talk: Mutex<Talk>,
    turn: tokio::sync::Mutex<()>,
    pub voice: VoiceLink,
    ringing: Arc<AtomicBool>,
    /// Bumped whenever the live words change, so a lingering set of
    /// suggestions is only cleared if nothing newer replaced it.
    live_gen: Arc<std::sync::atomic::AtomicU64>,
    /// Command examples, for suggestions while the user speaks.
    examples: RwLock<Vec<crate::suggest::Example>>,
}

/// Collects one turn's output.
#[derive(Default)]
struct Out {
    say: Vec<String>,
    detail: Vec<String>,
    question: bool,
    ok: bool,
    failed: bool,
    repeat: bool,
}

impl Out {
    fn push(&mut self, r: Response) {
        if !r.say.is_empty() {
            self.say.push(r.say);
        }
        self.detail.extend(r.detail);
        if !r.ok {
            self.failed = true;
        }
    }

    fn answer(self) -> Answer {
        Answer { say: self.say.join(" "), detail: self.detail, question: self.question, ok: self.ok && !self.failed }
    }
}

impl Conversation {
    pub fn new(commands_dir: &std::path::Path, schedule: Arc<Schedule>, ctx: Context) -> Self {
        let (router, errors) = load_router(commands_dir);
        let me = Self {
            router: RwLock::new(Arc::new(router)),
            spec_errors: Mutex::new(errors),
            commands: Arc::new(Commands::new(schedule, ctx)),
            talk: Mutex::new(Talk {
                pending: None,
                last: None,
                question_id: None,
                then_play: None,
                after_speech: None,
            }),
            turn: tokio::sync::Mutex::new(()),
            voice: VoiceLink::default(),
            ringing: Arc::new(AtomicBool::new(false)),
            live_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            examples: RwLock::new(Vec::new()),
        };
        me.refresh_examples();
        me
    }

    fn refresh_examples(&self) {
        *self.examples.write().unwrap_or_else(std::sync::PoisonError::into_inner) =
            crate::suggest::examples(&self.list(None));
    }

    /// Commands that what is being said may be heading for.
    pub fn suggest(&self, partial: &str) -> Vec<hikari_core::ipc::Suggestion> {
        crate::suggest::suggest(&self.examples.read().unwrap_or_else(std::sync::PoisonError::into_inner), partial, 5)
    }

    fn talk(&self) -> MutexGuard<'_, Talk> {
        self.talk.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn router(&self) -> Arc<Router> {
        self.router.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Re-read the user's command files.
    pub fn reload_commands(&self, dir: &std::path::Path) {
        let (router, errors) = load_router(dir);
        for e in &errors {
            tracing::warn!("{e}");
        }
        *self.router.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(router);
        *self.spec_errors.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = errors;
        self.refresh_examples();
    }

    pub fn warnings(&self) -> Vec<String> {
        self.spec_errors.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn command_count(&self) -> usize {
        self.router().commands().count()
    }

    /// Commands for `hikari commands`, filtered by `query` (id, category, summary or example).
    pub fn list(&self, query: Option<&str>) -> Vec<CommandInfo> {
        let q = query.map(str::to_lowercase);
        let mut v: Vec<CommandInfo> = self
            .router()
            .commands()
            .filter(|c| {
                q.as_deref().is_none_or(|q| {
                    c.id.contains(q)
                        || c.category.to_lowercase().contains(q)
                        || c.summary.to_lowercase().contains(q)
                        || c.examples.iter().any(|e| e.to_lowercase().contains(q))
                })
            })
            .map(|c| CommandInfo {
                id: c.id.clone(),
                category: c.category.clone(),
                summary: c.summary.clone(),
                examples: c.examples.clone(),
                confirm: c.confirm,
            })
            .collect();
        v.sort_by(|a, b| (&a.category, &a.id).cmp(&(&b.category, &b.id)));
        v
    }

    fn context(daemon: &Daemon) -> Context {
        crate::layout::context(&daemon.lock())
    }

    /// Tell the commands about monitors, dashboards and themes after a change.
    pub fn refresh_context(&self, daemon: &Daemon) {
        self.commands.set_context(Self::context(daemon));
    }

    /// Work out and carry out a reply to `text`.
    pub async fn respond(&self, daemon: &Arc<Daemon>, text: &str, source: Source) -> Answer {
        let _turn = self.turn.lock().await;
        self.commands.set_context(Self::context(daemon));
        let router = self.router();
        let mut out = Out { ok: true, ..Default::default() };

        let pending = self.talk().pending.take().filter(|p| !p.typed || p.asked.elapsed() < TYPED_ANSWER_WINDOW);
        let mut answered = pending.is_some();
        let parts = match pending {
            Some(p) => match classify(text) {
                Reply::Yes => {
                    if let Some(spec) = router.command(&p.command).cloned() {
                        let r = self.commands.run(&router, &spec, &p.m).await;
                        self.apply(daemon, &r.effects, &mut out);
                        out.push(r);
                    }
                    p.rest
                }
                Reply::No | Reply::Skip => {
                    if p.rest.is_empty() {
                        out.say.push(if p.ask == Ask::DidYouMean { "Okay." } else { "Okay, I won't." }.into());
                    }
                    p.rest
                }
                Reply::Cancel => {
                    out.say.push("Okay, cancelled.".into());
                    Vec::new()
                }
                Reply::Other => {
                    answered = false;
                    self.route(&router, text)
                }
            },
            None => self.route(&router, text),
        };

        let all = tokens(text);
        let bare_wake = strip_wake(&all).iter().all(|w| w == "|");
        let parts = if bare_wake && !answered { Vec::new() } else { parts };
        if parts.is_empty() && !answered && source != Source::Overheard {
            // Just "Hikari": invite the request.
            out.say.push("Yes?".into());
            out.question = true;
        }
        self.run_parts(daemon, &router, parts, &mut out, source).await;
        let repeat = out.repeat;
        let answer = out.answer();
        if !answer.say.is_empty() && !repeat {
            self.talk().last = Some(answer.clone());
        }
        answer
    }

    fn route(&self, router: &Router, text: &str) -> Vec<Part> {
        router.route(text, &self.commands.lexicon()).parts
    }

    async fn run_parts(&self, daemon: &Arc<Daemon>, router: &Router, parts: Vec<Part>, out: &mut Out, source: Source) {
        let mut said_not_sure = false;
        let mut parts = parts.into_iter();
        while let Some(part) = parts.next() {
            let level = part.level(&router.thresholds);
            let quiet = source == Source::Overheard && level != Level::High;
            if quiet {
                // Probably not meant for Hikari; the transcript shows what was heard.
                tracing::debug!("overheard, not acting: {:?}", part.best().map(|b| &b.phrase));
                continue;
            }
            let Some(best) = part.best().cloned() else {
                if !said_not_sure {
                    out.say.push(NOT_SURE.into());
                    out.failed = true;
                    said_not_sure = true;
                }
                continue;
            };
            let Some(spec) = router.command(&best.command).cloned() else { continue };
            match level {
                Level::High if !spec.confirm => {
                    let r = self.commands.run(router, &spec, &best).await;
                    if r.ok && (starts_music(&spec.id) || spec.id == "media.pause") {
                        // Count it as music now, not once it is heard: Hikari
                        // shouldn't go back to listening openly meanwhile.
                        daemon.expect_music(spec.id != "media.pause");
                    }
                    self.apply(daemon, &r.effects, out);
                    if r.effects.contains(&Effect::Repeat) {
                        out.repeat = true;
                    }
                    out.push(r);
                }
                Level::High | Level::Medium => {
                    let ask = if level == Level::High { Ask::Confirm } else { Ask::DidYouMean };
                    let question = match ask {
                        Ask::Confirm => self.commands.confirm_prompt(&spec, &best),
                        Ask::DidYouMean => format!("Did you mean: {}?", best.phrase),
                    };
                    out.say.push(question);
                    out.question = true;
                    self.talk().pending = Some(Pending {
                        ask,
                        command: spec.id.clone(),
                        m: best,
                        rest: parts.collect(),
                        asked: Instant::now(),
                        typed: !source.spoken(),
                    });
                    return;
                }
                Level::Low => {
                    if !said_not_sure {
                        out.say.push(NOT_SURE.into());
                        out.failed = true;
                        said_not_sure = true;
                    }
                }
            }
        }
    }

    fn apply(&self, daemon: &Arc<Daemon>, effects: &[Effect], out: &mut Out) {
        for e in effects {
            match e {
                Effect::ShowHud => daemon.set_visible(true),
                Effect::HideHud => daemon.set_visible(false),
                Effect::MoveHud(target) => {
                    if let Err(e) = daemon.move_hud(*target) {
                        out.say.push(e);
                        out.failed = true;
                    }
                }
                Effect::Monitors(action) => match daemon.monitors_spoken(action.clone()) {
                    Ok(said) => out.say.push(said),
                    Err(e) => {
                        out.say.push(e);
                        out.failed = true;
                    }
                },
                Effect::SetTheme(id) => {
                    if let hikari_core::ipc::Reply::Failed(f) =
                        daemon.handle_now(hikari_core::ipc::Request::SetTheme { id: id.clone(), persist: true })
                    {
                        out.say.push(format!("I couldn't change the theme: {f}"));
                        out.failed = true;
                    }
                }
                Effect::Stop => self.stop_everything(),
                Effect::PlayAfterSpeaking(song) => self.talk().then_play = Some(song.clone()),
                Effect::Repeat => {
                    let last = self.talk().last.clone();
                    match last {
                        Some(a) => {
                            out.say.push(a.say);
                            out.detail.extend(a.detail);
                        }
                        None => out.say.push("I haven't said anything yet.".into()),
                    }
                }
            }
        }
    }

    /// Stop talking, silence alarms and drop any question.
    pub fn stop_everything(&self) {
        self.voice.send(hikari_audio::Request::Hush);
        self.ringing.store(false, Ordering::SeqCst);
        let mut talk = self.talk();
        talk.pending = None;
        talk.question_id = None;
        talk.then_play = None;
        talk.after_speech = None;
    }

    /// Speech ended: the words move to the transcript, but the suggestions
    /// stay on screen for a while, so there is time to read them.
    fn linger_live(&self, daemon: &Arc<Daemon>) {
        let generation = self.live_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let suggestions = daemon.lock().live.as_ref().map(|l| l.suggestions.clone()).unwrap_or_default();
        if suggestions.is_empty() {
            daemon.set_live(None);
            return;
        }
        daemon.set_live(Some(Live { text: String::new(), suggestions }));
        let (gen_now, daemon) = (self.live_gen.clone(), daemon.clone());
        tokio::spawn(async move {
            tokio::time::sleep(SUGGESTIONS_LINGER).await;
            if gen_now.load(Ordering::SeqCst) == generation {
                daemon.set_live(None);
            }
        });
    }

    /// Play `song` on Spotify in the background, saying only if it fails.
    fn play_song(self: &Arc<Self>, daemon: &Arc<Daemon>, song: String) {
        let (me, daemon) = (self.clone(), daemon.clone());
        tokio::spawn(async move {
            match me.commands.play_song(&song, hikari_commands::spotify::Want::Any).await {
                Ok(said) => {
                    tracing::info!("{said}");
                    daemon.set_caption(Some(Caption { text: said, kind: CaptionKind::Said, speaker: Speaker::Hikari }));
                }
                Err(e) => {
                    let say = format!("I couldn't start the music: {}.", e.trim_end_matches('.'));
                    let answer = Answer { say, detail: Vec::new(), question: false, ok: false };
                    me.deliver(&daemon, &answer, Source::Typed { speak: true });
                }
            }
        });
    }

    /// Show and speak an answer.
    pub fn deliver(self: &Arc<Self>, daemon: &Arc<Daemon>, answer: &Answer, source: Source) {
        let then = self.talk().then_play.take();
        if answer.say.is_empty() || !source.speaks() {
            daemon.unduck_soon();
        }
        if answer.say.is_empty() {
            daemon.set_voice(daemon.rest_voice());
            if let Some(song) = then {
                self.play_song(daemon, song);
            }
            return;
        }
        if source.spoken() {
            daemon.push_transcript(false, Speaker::Hikari, &answer.say);
        }
        daemon.set_caption(Some(Caption {
            text: answer.say.clone(),
            kind: CaptionKind::Said,
            speaker: Speaker::Hikari,
        }));
        let id = if source.speaks() { self.voice.speak(&answer.say) } else { None };
        if let Some(song) = then {
            match id {
                // Music would drown the reply: wait for it to finish.
                Some(id) => self.talk().after_speech = Some((id, song)),
                None => self.play_song(daemon, song),
            }
        }
        match id {
            Some(id) if answer.question => self.talk().question_id = Some(id),
            Some(_) => {}
            None => daemon.set_voice(daemon.rest_voice()),
        }
    }

    /// Two claps: with the HUD hidden, the same as saying "Hikari"; with it
    /// showing, the request set in `voice.double_clap_visible`.
    async fn on_claps(self: &Arc<Self>, daemon: &Arc<Daemon>) {
        let (visible, locked, booting, phase, voice) = {
            let i = daemon.lock();
            (i.visible, i.locked, i.boot.scene.is_some(), i.voice.phase, i.config.voice.clone())
        };
        if locked || booting || matches!(phase, VoicePhase::Thinking | VoicePhase::Speaking) {
            tracing::debug!("two claps ignored: Hikari is busy or the screen is locked");
            return;
        }
        if visible {
            let request = voice.double_clap_visible.trim().to_string();
            if request.is_empty() {
                return;
            }
            tracing::info!("two claps: {request}");
            // Words half-heard from the claps themselves go.
            self.live_gen.fetch_add(1, Ordering::SeqCst);
            daemon.set_live(None);
            daemon.push_transcript(true, Speaker::Hikari, "Two claps");
            let answer = self.respond(daemon, &request, Source::Voice).await;
            self.deliver(daemon, &answer, Source::Voice);
        } else if voice.double_clap {
            tracing::info!("two claps: listening");
            let seconds = voice.max_request_s.min(8.0);
            if self.voice.send(hikari_audio::Request::Listen { seconds }) {
                self.ringing.store(false, Ordering::SeqCst);
                daemon.duck();
                daemon.set_visible(true);
                daemon.set_caption(None);
                daemon.set_voice(VoiceState { phase: VoicePhase::Listening, ..Default::default() });
            }
        }
    }

    /// A timer, alarm or reminder fell due.
    pub async fn fire(self: &Arc<Self>, daemon: &Arc<Daemon>, item: Item) {
        let message = self.commands.fired_message(&item);
        tracing::info!("{message}");
        daemon.log_day(hikari_core::today::DayKind::Rang, &message);
        let rings = matches!(item.kind, Kind::Timer | Kind::Alarm);
        if let Err(e) = self.commands.notify(&message, "", rings).await {
            tracing::debug!("no desktop notification: {e}");
        }
        daemon.set_visible(true);
        daemon.set_caption(Some(Caption { text: message.clone(), kind: CaptionKind::Said, speaker: Speaker::Hikari }));
        self.talk().last = Some(Answer { say: message.clone(), detail: Vec::new(), question: false, ok: true });
        if !self.voice.is_running() {
            return;
        }
        if !rings {
            self.voice.send(hikari_audio::Request::Chime { sound: Sound::Done });
            self.voice.speak(&message);
            return;
        }
        self.ringing.store(true, Ordering::SeqCst);
        self.voice.send(hikari_audio::Request::Chime { sound: Sound::Alarm });
        self.voice.speak(&message);
        let me = self.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            while me.ringing.load(Ordering::SeqCst) && started.elapsed() < RING_FOR {
                tokio::time::sleep(Duration::from_secs(4)).await;
                if me.ringing.load(Ordering::SeqCst) {
                    me.voice.send(hikari_audio::Request::Chime { sound: Sound::Alarm });
                }
            }
            me.ringing.store(false, Ordering::SeqCst);
        });
    }

    pub fn is_ringing(&self) -> bool {
        self.ringing.load(Ordering::SeqCst)
    }

    /// Handle an event from the speech worker.
    pub async fn on_voice_event(self: &Arc<Self>, daemon: &Arc<Daemon>, event: Event) {
        let phase = daemon.lock().voice.phase;
        match event {
            Event::Ready { microphone, speaker, wake, stt, tts } => {
                let s = format!(
                    "running: microphone {microphone}, speaker {speaker}, wake word {}, recognition {}, voice {}",
                    if wake { "on" } else { "off" },
                    stt.as_deref().unwrap_or("none"),
                    tts.as_deref().unwrap_or("none")
                );
                tracing::info!("voice {s}");
                self.voice.set_status(s);
                daemon.sync_music();
                daemon.sync_attention();
            }
            Event::Playback { level, bands, heard, own_voice } => daemon.on_playback(level, bands, heard, own_voice),
            Event::Clap => self.on_claps(daemon).await,
            Event::Wake => {
                // Reacting to an alarm with "Hikari…" silences it.
                self.ringing.store(false, Ordering::SeqCst);
                daemon.duck();
                daemon.set_visible(true);
                daemon.set_caption(None);
                daemon.set_voice(VoiceState { phase: VoicePhase::Listening, ..Default::default() });
            }
            Event::Stopped { word } => {
                // "Stop" said over Hikari with the HUD shown: speech has
                // stopped; also silence alarms and drop any question.
                tracing::info!("stopped by \"{word}\"");
                self.stop_everything();
                daemon.set_live(None);
                daemon.push_transcript(true, Speaker::Hikari, &capitalise(&word));
                daemon.set_caption(None);
                daemon.set_voice(daemon.rest_voice());
            }
            Event::Listening => {
                daemon.duck();
                daemon.set_voice(VoiceState { phase: VoicePhase::Listening, ..Default::default() });
            }
            Event::SpeechStarted => {}
            Event::Level { level } => {
                if matches!(phase, VoicePhase::Listening | VoicePhase::Speaking) {
                    daemon.set_voice(VoiceState { phase, level, ..Default::default() });
                }
            }
            Event::Thinking => daemon.set_voice(VoiceState { phase: VoicePhase::Thinking, ..Default::default() }),
            // Lyrics heard while listening openly: not shown.
            Event::Partial { open: true, .. } if daemon.music_on_speakers() => {}
            Event::Partial { text, .. } => {
                let mut suggestions = self.suggest(&text);
                // A half-heard word can match nothing for a moment: keep the
                // last suggestions rather than flicker them away.
                if suggestions.is_empty() {
                    suggestions = daemon.lock().live.as_ref().map(|l| l.suggestions.clone()).unwrap_or_default();
                }
                self.live_gen.fetch_add(1, Ordering::SeqCst);
                daemon.set_live(Some(Live { text, suggestions }));
            }
            // During the boot sequence, "skip" ends it; anything else said
            // without the wake word is not a request.
            Event::Heard { text, overheard, answer: false }
                if daemon.lock().boot.scene.is_some() && (overheard || crate::boot::is_skip(&text)) =>
            {
                self.linger_live(daemon);
                if crate::boot::is_skip(&text) {
                    crate::boot::skip(daemon);
                }
                daemon.set_voice(daemon.rest_voice());
            }
            Event::Heard { text, overheard: true, answer: false } if daemon.music_on_speakers() => {
                // With music on the speakers only "Hikari …" counts: this is
                // most likely the music, and is left out of the transcript.
                tracing::debug!("ignored while music plays: {text}");
                self.linger_live(daemon);
                daemon.set_voice(daemon.rest_voice());
            }
            Event::Heard { text, answer: _, overheard } => {
                tracing::info!("heard: {text}");
                self.linger_live(daemon);
                daemon.push_transcript(true, Speaker::Hikari, &text);
                daemon.set_caption(Some(Caption {
                    text: text.clone(),
                    kind: CaptionKind::Heard,
                    speaker: Speaker::Hikari,
                }));
                let source = if overheard { Source::Overheard } else { Source::Voice };
                let answer = self.respond(daemon, &text, source).await;
                self.deliver(daemon, &answer, source);
            }
            Event::NothingHeard { answer } => {
                daemon.unduck_soon();
                if answer {
                    // The window for a spoken yes or no closed: leave it undone.
                    // A typed question stays open for a typed answer.
                    let mut t = self.talk();
                    if t.pending.as_ref().is_some_and(|p| !p.typed) {
                        t.pending = None;
                    }
                }
                self.linger_live(daemon);
                daemon.set_voice(daemon.rest_voice());
                if phase == VoicePhase::Listening {
                    daemon.set_caption(None);
                }
            }
            Event::Speaking { .. } => {
                daemon.duck_for_speech();
                daemon.set_voice(VoiceState { phase: VoicePhase::Speaking, ..Default::default() });
            }
            Event::Spoke { id, interrupted } => {
                daemon.set_voice(daemon.rest_voice());
                let song = {
                    let mut t = self.talk();
                    match t.after_speech.take() {
                        Some((at, song)) if at == id => (!interrupted).then_some(song),
                        other => {
                            t.after_speech = other;
                            None
                        }
                    }
                };
                if let Some(song) = song {
                    self.play_song(daemon, song);
                }
                let ask = {
                    let mut t = self.talk();
                    let ask = t.question_id == Some(id) && !interrupted;
                    if t.question_id == Some(id) {
                        t.question_id = None;
                    }
                    ask
                };
                if ask {
                    let seconds = daemon.lock().config.voice.answer_window_s;
                    self.voice.send(hikari_audio::Request::Listen { seconds });
                } else {
                    daemon.unduck_soon();
                }
            }
            Event::Warning { message } => {
                tracing::warn!("voice: {message}");
                self.voice.warn(message);
            }
        }
    }
}

/// Commands that set music playing.
fn starts_music(command: &str) -> bool {
    matches!(command, "media.play" | "media.next" | "media.previous" | "spotify.play" | "spotify.liked")
}

fn load_router(dir: &std::path::Path) -> (Router, Vec<String>) {
    let (specs, mut errors) = hikari_commands::builtin::load(dir);
    let (router, more) = Router::new(specs);
    errors.extend(more);
    (router, errors.into_iter().map(|e| e.to_string()).collect())
}

/// "never mind" → "Never mind".
fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies() {
        for (t, r) in [
            ("yes", Reply::Yes),
            ("Yes please.", Reply::Yes),
            ("yeah go ahead", Reply::Yes),
            ("yes do it", Reply::Yes),
            ("no don't do it", Reply::No),
            ("not now", Reply::No),
            ("go ahead", Reply::Yes),
            ("Hikari, yes", Reply::Yes),
            ("okay", Reply::Yes),
            ("please", Reply::Yes),
            ("no", Reply::No),
            ("No, thanks.", Reply::No),
            ("don't", Reply::No),
            ("cancel", Reply::Cancel),
            ("never mind", Reply::Cancel),
            ("skip", Reply::Skip),
            ("skip that one", Reply::Other),
            ("set a timer for 5 minutes", Reply::Other),
            ("", Reply::Other),
        ] {
            assert_eq!(classify(t), r, "{t:?}");
        }
    }
}
