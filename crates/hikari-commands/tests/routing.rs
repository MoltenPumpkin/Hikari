//! Every example in every command file must route to its own command with
//! high confidence, clearly ahead of any other command.

use hikari_commands::builtin;
use hikari_intents::{Level, Lexicon, Router};

struct Names;

impl Lexicon for Names {
    fn find(&self, kind: &str, words: &str) -> Option<(String, f32)> {
        let list: &[&str] = match kind {
            "app" => &["firefox", "terminal", "spotify", "calculator", "steam", "files", "text editor"],
            "theme" => &["hikari", "crimson forge", "arctic", "phosphor"],
            "dashboard" => &["minimal clock", "periodic table", "earth", "today", "system", "main hud"],
            "profile" => &["desk", "presenting", "laptop"],
            "monitor" => &[
                "left screen",
                "right screen",
                "monitor 2",
                "laptop screen",
                "big screen",
                "left monitor",
                "screen 2",
                "right monitor",
                "monitor 1",
                "laptop",
                "left",
                "right",
            ],
            _ => &[],
        };
        list.iter().find(|n| **n == words).map(|n| (n.to_string(), 1.0))
    }
}

#[test]
fn every_example_routes_to_its_command() {
    let (router, errors) = Router::new(builtin::specs());
    assert!(errors.is_empty(), "{errors:?}");
    let mut failures = Vec::new();
    let mut count = 0;
    for spec in router.commands() {
        assert!(spec.examples.len() >= 3 || spec.phrases.len() >= 3, "{} needs more phrasings", spec.id);
        for ex in &spec.examples {
            count += 1;
            let r = router.route(ex, &Names);
            let ok = r.parts.len() == 1
                && r.parts[0].best().is_some_and(|m| m.command == spec.id)
                && r.parts[0].level(&router.thresholds) == Level::High;
            if !ok {
                let got: Vec<String> = r
                    .parts
                    .iter()
                    .map(|p| {
                        p.matches
                            .iter()
                            .map(|m| format!("{} {:.2}", m.command, m.confidence))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .collect();
                failures.push(format!("{:<18} \"{ex}\" → [{}]", spec.id, got.join(" | ")));
            }
        }
    }
    assert!(failures.is_empty(), "{} of {count} examples failed:\n{}", failures.len(), failures.join("\n"));
}

/// "A" and "the" are interchangeable, and can be left out: every example
/// still routes to its command with "the" for "a", "a" for "the", or neither.
#[test]
fn articles_change_nothing() {
    let (router, _) = Router::new(builtin::specs());
    let mut failures = Vec::new();
    for spec in router.commands() {
        for ex in &spec.examples {
            let words: Vec<&str> = ex.split_whitespace().collect();
            // "an hour", "half a minute", "to the power of": there the article
            // is a number or part of a set phrase.
            let counted = words.windows(2).any(|w| {
                matches!(w[0], "a" | "an" | "the")
                    && matches!(w[1], "hour" | "half" | "minute" | "second" | "day" | "week" | "power" | "quarter")
            });
            if counted || !words.iter().any(|w| matches!(*w, "a" | "an" | "the")) {
                continue;
            }
            let swapped: Vec<&str> = words
                .iter()
                .map(|w| match *w {
                    "the" => "a",
                    "a" | "an" => "the",
                    w => w,
                })
                .collect();
            let without: Vec<&str> = words.iter().copied().filter(|w| !matches!(*w, "a" | "an" | "the")).collect();
            for variant in [swapped.join(" "), without.join(" ")] {
                let r = router.route(&variant, &Names);
                let ok = r.parts.len() == 1
                    && r.parts[0].best().is_some_and(|m| m.command == spec.id)
                    && r.parts[0].level(&router.thresholds) == Level::High;
                if !ok {
                    let got =
                        r.parts.iter().filter_map(|p| p.best()).map(|m| format!("{} {:.2}", m.command, m.confidence));
                    failures.push(format!("{:<18} \"{variant}\" → {}", spec.id, got.collect::<Vec<_>>().join(" | ")));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} variants failed:\n{}", failures.len(), failures.join("\n"));
}

fn route(text: &str) -> Vec<(String, Level)> {
    let (router, _) = Router::new(builtin::specs());
    router
        .route(text, &Names)
        .parts
        .iter()
        .map(|p| (p.best().map(|m| m.command.clone()).unwrap_or_default(), p.level(&router.thresholds)))
        .collect()
}

fn ids(text: &str) -> Vec<String> {
    route(text).into_iter().map(|(id, _)| id).collect()
}

#[test]
fn several_commands_in_one_sentence() {
    assert_eq!(ids("Hikari, set a timer for 5 minutes and turn the volume up"), ["timer.set", "volume.up"]);
    assert_eq!(
        ids("set a timer for ten minutes then dim the screen, and tell me a joke"),
        ["timer.set", "brightness.down", "fun.joke"]
    );
    assert_eq!(ids("what's 5 plus 3 and what time is it"), ["calc.eval", "time.now"]);
    assert_eq!(ids("pause the music and then lock the screen"), ["media.pause", "power.lock"]);
    assert_eq!(ids("open firefox, then set the volume to 40 percent"), ["app.open", "volume.set"]);
    for (_, level) in route("set a timer for 5 minutes and turn the volume up") {
        assert_eq!(level, Level::High);
    }
}

#[test]
fn joining_words_inside_a_command_do_not_split_it() {
    assert_eq!(ids("pick a random number between 3 and 5"), ["fun.random"]);
    assert_eq!(ids("remind me to buy milk and eggs in an hour"), ["reminder.in"]);
    assert_eq!(ids("set a timer for an hour and a half"), ["timer.set"]);
    assert_eq!(ids("convert 5 miles to kilometres"), ["calc.convert"]);
    let (router, _) = Router::new(builtin::specs());
    let r = router.route("remind me to buy milk and eggs in an hour", &Names);
    assert_eq!(r.parts[0].best().unwrap().slot("text"), Some(&hikari_intents::Value::Text("buy milk and eggs".into())));
}

#[test]
fn unknown_requests_are_not_run() {
    for text in ["what is the meaning of life", "make me a sandwich", "book a flight to paris", "who won the football"]
    {
        for (id, level) in route(text) {
            assert_ne!(level, Level::High, "\"{text}\" routed confidently to {id}");
        }
    }
}

#[test]
fn slots_are_parsed() {
    use hikari_intents::Value;
    let (router, _) = Router::new(builtin::specs());
    let best = |t: &str| router.route(t, &Names).parts[0].best().cloned().unwrap();
    assert_eq!(best("set a timer for an hour and a half").slot("duration"), Some(&Value::Duration(5400)));
    assert_eq!(best("set a 10 minute timer for the pasta").slot("label"), Some(&Value::Text("the pasta".into())));
    assert_eq!(best("volume 30").slot("level"), Some(&Value::Percent(30.0)));
    assert_eq!(best("open firefox").slot("app"), Some(&Value::Name("firefox".into())));
    assert!(
        matches!(best("what time is it in tokyo").slot("place"), Some(Value::Place { zone, .. }) if zone == "Asia/Tokyo")
    );
    assert!(matches!(best("what's 12 times 12").slot("expr"), Some(Value::Expr { value, .. }) if *value == 144.0));
    let m = best("set an alarm for 7 am");
    assert_eq!(m.phrase, "set an alarm for 7 am");
}

#[test]
fn hud_phrases_leave_neighbours_alone() {
    let one = |text: &str| {
        let r = route(text);
        assert_eq!(r.len(), 1, "{text}: {r:?}");
        (r[0].0.clone(), r[0].1)
    };
    for (text, id) in [
        ("minimize", "hud.hide"),
        ("Hikari, minimize yourself", "hud.hide"),
        ("switch monitors", "hud.move"),
        ("move to the other monitor", "hud.move"),
        ("move to monitor 2", "hud.move_to"),
        ("move to the laptop screen", "hud.move_laptop"),
        ("come here", "hud.move_here"),
        ("close firefox", "app.close"),
        ("switch to firefox", "app.focus"),
        ("set the screen brightness to 50 percent", "brightness.set"),
        ("go to sleep", "power.sleep"),
        ("lock the screen", "power.lock"),
        ("put the hud on screen 2", "hud.move_to"),
        ("put the minimal clock on the left screen", "dashboard.assign"),
        ("switch to the desk profile", "profile.use"),
        ("switch to the arctic theme", "theme.set"),
        ("save this layout as presenting", "profile.save"),
        ("clear the left screen", "dashboard.clear"),
        ("identify monitors", "monitors.identify"),
        ("what's on my screens", "monitors.list"),
    ] {
        assert_eq!(one(text), (id.to_string(), Level::High), "{text}");
    }
}

#[test]
fn spotify_leaves_the_media_keys_alone() {
    let one = |text: &str| {
        let r = route(text);
        assert_eq!(r.len(), 1, "{text}: {r:?}");
        (r[0].0.clone(), r[0].1)
    };
    for (text, id) in [
        ("play", "media.play"),
        ("play some music", "media.play"),
        ("play music", "media.play"),
        ("resume the music", "media.play"),
        ("play the next song", "media.next"),
        ("play the previous song", "media.previous"),
        ("pause the music", "media.pause"),
        ("open spotify", "app.open"),
        ("play back in black by ac dc on spotify", "spotify.play"),
        ("put on some daft punk", "spotify.play"),
        ("play the album thriller by michael jackson", "spotify.play"),
        ("play my liked songs", "spotify.liked"),
        ("queue mr brightside", "spotify.queue"),
        ("like this song", "spotify.like"),
        ("turn on shuffle", "spotify.shuffle_on"),
        ("stop shuffling", "spotify.shuffle_off"),
        // What two claps ask for with the HUD showing.
        ("play Should I Stay or Should I Go - Remastered by The Clash", "spotify.play"),
        ("wake up, daddy's home", "fun.welcome_home"),
        ("Hikari wake up daddy's home", "fun.welcome_home"),
    ] {
        assert_eq!(one(text), (id.to_string(), Level::High), "{text}");
    }
}

#[test]
fn misheard_words_still_route() {
    // What speech recognition writes for words that start softly, or that
    // sound like others.
    for (text, id) in [
        ("moot", "volume.mute"),
        ("mood the sound", "volume.mute"),
        ("newt the speakers", "volume.mute"),
        ("mike off", "mic.mute"),
        ("mute the mike", "mic.mute"),
        ("minimise", "hud.hide"),
        ("switch monitors", "hud.move"),
        ("move to the other monitors", "hud.move"),
        ("pause the musik", "media.pause"),
    ] {
        let r = route(text);
        assert_eq!(r.len(), 1, "{text}: {r:?}");
        assert_eq!(r[0].0, id, "{text}");
        assert_ne!(r[0].1, Level::Low, "{text}");
    }
}

/// The phrases the README's tutorial tells people to say.
#[test]
fn the_readme_tutorial_works() {
    for (text, want) in [
        ("what time is it", "time.now"),
        ("set a timer for 10 seconds", "timer.set"),
        ("what's 15 percent of 80", "calc.eval"),
        ("show me the periodic table", "dashboard.show"),
        ("go back", "dashboard.back"),
        ("minimize", "hud.hide"),
        ("play Back in Black by AC/DC", "spotify.play"),
        ("play my workout playlist", "spotify.play"),
        ("identify monitors", "monitors.identify"),
        ("add the earth dashboard to the left screen", "dashboard.assign"),
        ("save this layout as desk", "profile.save"),
    ] {
        assert_eq!(route(text), [(want.to_string(), Level::High)], "{text}");
    }
}
