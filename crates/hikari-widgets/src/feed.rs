//! Wikipedia's daily feed: what is in the news, what happened on this day
//! in history, and what people are reading.
//!
//! The feed is fetched by the daemon; this module only builds the address
//! and reads the answer. Fields that are missing are left empty, so a change
//! in the feed degrades the dashboard instead of breaking it.

use serde_json::Value;

pub use hikari_core::today::{Event, Feed, Read};

/// Where to fetch the feed for `year-month-day`, in order of preference.
pub fn urls(language: &str, year: i32, month: u32, day: u32) -> [String; 2] {
    let lang: String = language.chars().take_while(char::is_ascii_alphabetic).collect();
    let lang = if lang.is_empty() { "en".to_string() } else { lang.to_ascii_lowercase() };
    [
        format!("https://{lang}.wikipedia.org/api/rest_v1/feed/featured/{year:04}/{month:02}/{day:02}"),
        format!("https://api.wikimedia.org/feed/v1/wikipedia/{lang}/featured/{year:04}/{month:02}/{day:02}"),
    ]
}

/// Read the feed's JSON.
pub fn parse(json: &str, date: &str) -> Result<Feed, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("the feed is not valid JSON: {e}"))?;
    if !v.is_object() {
        return Err("the feed is not a JSON object".into());
    }
    let text = |x: &Value| x.as_str().map(plain).unwrap_or_default();
    let news =
        v["news"].as_array().into_iter().flatten().map(|n| text(&n["story"])).filter(|s| !s.is_empty()).collect();
    let mut on_this_day: Vec<Event> = v["onthisday"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let year = e["year"].as_i64()?;
            let t = text(&e["text"]);
            (!t.is_empty()).then_some(Event { year: year as i32, text: t })
        })
        .collect();
    on_this_day.sort_by_key(|e| std::cmp::Reverse(e.year));
    let most_read = v["mostread"]["articles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let title = a["titles"]["normalized"].as_str().or_else(|| a["normalizedtitle"].as_str())?.to_string();
            if title.contains(':') && (title.starts_with("Special:") || title.starts_with("Wikipedia:")) {
                return None;
            }
            Some(Read { title, description: text(&a["description"]), views: a["views"].as_u64().unwrap_or(0) })
        })
        .collect();
    let feed = Feed { date: date.to_string(), news, on_this_day, most_read };
    if feed.news.is_empty() && feed.on_this_day.is_empty() && feed.most_read.is_empty() {
        return Err("the feed had nothing in it".into());
    }
    Ok(feed)
}

/// Text from a snippet of HTML: tags and comments removed, entities decoded,
/// spaces collapsed.
pub fn plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end =
            if rest.starts_with("<!--") { rest.find("-->").map(|e| e + 3) } else { rest.find('>').map(|e| e + 1) };
        match end {
            Some(e) => rest = &rest[e..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    let decoded = decode_entities(&out);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            n if n.starts_with("#x") => u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32),
            n if n.starts_with('#') => n[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape of the feed, with invented content.
    const SAMPLE: &str = r#"{
      "tfa": {"title": "Something"},
      "mostread": {"date": "2026-12-12Z", "articles": [
        {"views": 912345, "rank": 3, "title": "Example_Comet", "normalizedtitle": "Example Comet",
         "titles": {"canonical": "Example_Comet", "normalized": "Example Comet"}, "description": "A made-up comet"},
        {"views": 5, "titles": {"normalized": "Special:Search"}}
      ]},
      "news": [
        {"links": [], "story": "<!--Dec 12--> The <b><a href=\"./X\">Example Space Agency</a></b> launches a probe to &quot;Moon&nbsp;X&quot;."}
      ],
      "onthisday": [
        {"text": "An invented treaty is signed.", "year": 1901, "pages": []},
        {"text": "A made-up bridge &amp; tunnel open.", "year": 1987, "pages": []},
        {"text": "", "year": 1500}
      ]
    }"#;

    #[test]
    fn reads_the_feed() {
        let f = parse(SAMPLE, "2026-12-13").unwrap();
        assert_eq!(f.news, ["The Example Space Agency launches a probe to \"Moon X\"."]);
        assert_eq!(f.on_this_day[0], Event { year: 1987, text: "A made-up bridge & tunnel open.".into() });
        assert_eq!(f.on_this_day.len(), 2);
        assert_eq!(f.most_read.len(), 1);
        assert_eq!(f.most_read[0].title, "Example Comet");
        assert_eq!(f.most_read[0].views, 912_345);
    }

    #[test]
    fn copes_with_less() {
        assert!(parse("{}", "d").is_err());
        assert!(parse("[]", "d").is_err());
        assert!(parse("nope", "d").is_err());
        let f = parse(r#"{"news": [{"story": "Only news."}], "onthisday": "odd"}"#, "d").unwrap();
        assert_eq!(f.news.len(), 1);
        assert!(f.on_this_day.is_empty());
    }

    #[test]
    fn html_to_text() {
        assert_eq!(plain("a <i>b</i> &#8212; c &#x2014; d &unknown; e & f"), "a b — c — d &unknown; e & f");
        assert_eq!(plain("unclosed <b"), "unclosed");
    }

    #[test]
    fn addresses() {
        let [a, b] = urls("en_GB", 2026, 1, 5);
        assert_eq!(a, "https://en.wikipedia.org/api/rest_v1/feed/featured/2026/01/05");
        assert!(b.contains("/wikipedia/en/featured/2026/01/05"));
    }
}
