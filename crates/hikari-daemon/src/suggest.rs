//! Commands that match what is being said, shown while the user speaks.

use hikari_core::ipc::{CommandInfo, Suggestion};
use hikari_intents::normalize::{is_filler, is_light, strip_wake, tokens};

/// An example phrase, ready to compare.
#[derive(Debug, Clone)]
pub struct Example {
    command: String,
    summary: String,
    phrase: String,
    words: Vec<String>,
}

/// Every example of every command.
pub fn examples(commands: &[CommandInfo]) -> Vec<Example> {
    commands
        .iter()
        .flat_map(|c| {
            c.examples.iter().map(|e| Example {
                command: c.id.clone(),
                summary: c.summary.clone(),
                phrase: e.clone(),
                words: tokens(e),
            })
        })
        .collect()
}

/// Up to `limit` commands that `partial` may be heading for, best first:
/// examples it is the start of, then examples sharing its words.
pub fn suggest(examples: &[Example], partial: &str, limit: usize) -> Vec<Suggestion> {
    let all = tokens(partial);
    // "um" and "uh" are not part of any command.
    let said: Vec<&str> = strip_wake(&all).iter().map(String::as_str).filter(|w| !is_filler(w)).collect();
    let content: Vec<&str> = said.iter().copied().filter(|w| !is_light(w)).collect();
    if said.is_empty() {
        return Vec::new();
    }
    let mut best: Vec<(i64, usize, &Example)> = Vec::new();
    for e in examples {
        let Some((score, matched)) = score(&said, &content, &e.words) else { continue };
        match best.iter_mut().find(|(_, _, b)| b.command == e.command) {
            Some(slot) if slot.0 >= score => {}
            Some(slot) => *slot = (score, matched, e),
            None => best.push((score, matched, e)),
        }
    }
    best.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.phrase.len().cmp(&b.2.phrase.len())));
    best.into_iter()
        .take(limit)
        .map(|(_, matched, e)| Suggestion { phrase: e.phrase.clone(), matched, summary: e.summary.clone() })
        .collect()
}

/// How well `example` fits what was said, and how many of its leading words
/// were said; `None` for no real match.
fn score(said: &[&str], content: &[&str], example: &[String]) -> Option<(i64, usize)> {
    // The last word may be half spoken.
    let fits = |i: usize, w: &str| {
        example.get(i).is_some_and(|e| e == w || (i + 1 == said.len() && w.len() >= 2 && e.starts_with(w)))
    };
    let prefix = said.iter().enumerate().take_while(|&(i, w)| fits(i, w)).count();
    if prefix == said.len() {
        let rest = (example.len() - prefix) as i64;
        return Some((1000 + 10 * prefix as i64 - rest, prefix));
    }
    if content.is_empty() {
        return None;
    }
    let shared = content.iter().filter(|w| example.iter().any(|e| e == *w)).count();
    if shared == 0 {
        return None;
    }
    // Most of the meaningful words must appear in the example.
    let share = shared as f64 / content.len() as f64;
    if share < 0.5 {
        return None;
    }
    Some(((500.0 * share) as i64 + 20 * prefix as i64 - example.len() as i64, prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands() -> Vec<CommandInfo> {
        let c = |id: &str, summary: &str, examples: &[&str]| CommandInfo {
            id: id.into(),
            category: "x".into(),
            summary: summary.into(),
            examples: examples.iter().map(std::string::ToString::to_string).collect(),
            confirm: false,
        };
        vec![
            c("time.now", "Tell the time", &["what time is it"]),
            c("date.today", "Tell the date", &["what day is it", "what's the date"]),
            c("timer.set", "Start a timer", &["set a timer for 5 minutes", "timer for 10 minutes"]),
            c("volume.set", "Set the volume", &["set the volume to 40", "turn the volume down"]),
            c("weather.now", "Current weather", &["what's the weather"]),
        ]
    }

    fn phrases(partial: &str) -> Vec<String> {
        suggest(&examples(&commands()), partial, 4).into_iter().map(|s| s.phrase).collect()
    }

    #[test]
    fn starts_of_phrases_come_first() {
        assert_eq!(phrases("what")[..2], ["what day is it", "what time is it"]);
        assert_eq!(phrases("what ti")[0], "what time is it");
        assert_eq!(phrases("um what ti")[0], "what time is it");
        let s = suggest(&examples(&commands()), "Hikari, set a ti", 4);
        assert_eq!(s[0].phrase, "set a timer for 5 minutes");
        assert_eq!(s[0].matched, 3);
        assert_eq!(s[0].summary, "Start a timer");
    }

    #[test]
    fn shared_words_match_too() {
        assert_eq!(phrases("turn down the volume")[0], "turn the volume down");
        assert_eq!(phrases("timer please")[0], "timer for 10 minutes");
    }

    #[test]
    fn nothing_for_filler_or_unrelated_words() {
        assert!(phrases("um the").is_empty());
        assert!(phrases("Hikari").is_empty());
        assert!(phrases("open my spreadsheet").is_empty());
        assert!(phrases("").is_empty());
        assert!(phrases("the").is_empty());
    }

    #[test]
    fn one_suggestion_per_command() {
        let p = phrases("set the");
        assert_eq!(p.iter().filter(|p| p.contains("timer")).count(), 1);
    }
}
