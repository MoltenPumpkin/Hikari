//! Turning a transcript or typed command into tokens the matcher can use.
//!
//! Speech-to-text output varies: "Set a 5-minute timer.", "set a five minute
//! timer", "What's 10% of 80?". Normalising lowercases, expands contractions,
//! turns spoken numbers into digits and splits on whitespace, so templates
//! only need to be written one way.

/// Lowercase, de-punctuated, number-normalised tokens.
pub fn tokens(text: &str) -> Vec<String> {
    let mut s = String::with_capacity(text.len() + 8);
    let lower = text.to_lowercase().replace(['’', '‘', '`'], "'");
    let lower = lower.replace("a.m.", " am ").replace("p.m.", " pm ").replace("o'clock", " oclock ");
    let chars: Vec<char> = lower.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| chars[j]);
        let next = chars.get(i + 1).copied();
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        match c {
            '%' => s.push_str(" percent "),
            '&' => s.push_str(" and "),
            '+' => s.push_str(" plus "),
            '*' | '×' => s.push_str(" times "),
            '÷' => s.push_str(" divided by "),
            '/' if digit(prev) && digit(next) => s.push_str(" divided by "),
            '^' => s.push_str(" to the power of "),
            '=' => s.push(' '),
            // A minus sign in front of a number, unless it joins two numbers.
            '-' if digit(next) && !digit(prev) && prev.is_none_or(char::is_whitespace) => s.push_str(" minus "),
            '-' if digit(prev) && digit(next) => s.push_str(" minus "),
            // "1,000" is a thousand; "5, then" is a pause.
            ',' if digit(prev) && digit(next) => {}
            '.' | ':' if digit(prev) && digit(next) => s.push(c),
            '\'' if prev.is_some_and(char::is_alphanumeric) && next.is_some_and(char::is_alphabetic) => s.push(c),
            c if c.is_alphanumeric() => s.push(c),
            _ => s.push(' '),
        }
    }
    let mut out = Vec::new();
    for word in s.split_whitespace() {
        expand(word, &mut out);
    }
    numbers(&out)
}

/// Like [`tokens`], but marks pauses (commas, full stops, semicolons) with a
/// `"|"` token, so the router can consider splitting there.
pub fn tokens_with_breaks(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let digit = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_some_and(char::is_ascii_digit);
        let between_digits = digit(i.checked_sub(1)) && digit(Some(i + 1));
        let abbreviation = c == '.'
            && i >= 1
            && chars[i - 1].is_alphabetic()
            && (chars.get(i + 1).is_some_and(|n| n.is_alphabetic()) || (i >= 2 && chars[i - 2] == '.'));
        if matches!(c, ',' | ';' | '!' | '?' | '.') && !between_digits && !abbreviation {
            chunks.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    chunks.push(cur);
    let mut out = Vec::new();
    for chunk in chunks {
        let t = tokens(&chunk);
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push("|".to_string());
        }
        out.extend(t);
    }
    out
}

/// Contractions and possessives.
fn expand(word: &str, out: &mut Vec<String>) {
    let fixed: &[&str] = match word {
        "what's" => &["what", "is"],
        "whats" => &["what", "is"],
        "it's" => &["it", "is"],
        "that's" => &["that", "is"],
        "there's" => &["there", "is"],
        "who's" => &["who", "is"],
        "how's" => &["how", "is"],
        "where's" => &["where", "is"],
        "when's" => &["when", "is"],
        "i'm" => &["i", "am"],
        "you're" => &["you", "are"],
        "we're" => &["we", "are"],
        "they're" => &["they", "are"],
        "i'd" => &["i", "would"],
        "i'll" => &["i", "will"],
        "i've" => &["i", "have"],
        "let's" => &["let", "us"],
        "don't" => &["do", "not"],
        "doesn't" => &["does", "not"],
        "didn't" => &["did", "not"],
        "can't" => &["can", "not"],
        "cannot" => &["can", "not"],
        "won't" => &["will", "not"],
        "isn't" => &["is", "not"],
        "aren't" => &["are", "not"],
        "wasn't" => &["was", "not"],
        "shouldn't" => &["should", "not"],
        "couldn't" => &["could", "not"],
        "wouldn't" => &["would", "not"],
        "gonna" => &["going", "to"],
        "wanna" => &["want", "to"],
        "gimme" => &["give", "me"],
        "lemme" => &["let", "me"],
        "oclock" => &["oclock"],
        _ => &[],
    };
    if !fixed.is_empty() {
        out.extend(fixed.iter().map(std::string::ToString::to_string));
        return;
    }
    let base = word.strip_suffix("'s").unwrap_or(word);
    let base = base.trim_matches('\'');
    if !base.is_empty() {
        // "5min", "10pm", "3rd": split digits from a unit suffix.
        let digits = base.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ':').unwrap_or(base.len());
        let tail = &base[digits..];
        if digits > 0 && digits < base.len() && !matches!(tail, "st" | "nd" | "rd" | "th") {
            out.push(base[..digits].to_string());
            out.push(tail.to_string());
        } else if digits > 0 && matches!(tail, "st" | "nd" | "rd" | "th") {
            out.push(base[..digits].to_string());
        } else {
            out.push(base.to_string());
        }
    }
}

fn unit_value(w: &str) -> Option<u64> {
    Some(match w {
        "zero" | "oh" | "nought" => 0,
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        "thirteen" => 13,
        "fourteen" => 14,
        "fifteen" => 15,
        "sixteen" => 16,
        "seventeen" => 17,
        "eighteen" => 18,
        "nineteen" => 19,
        _ => return None,
    })
}

fn tens_value(w: &str) -> Option<u64> {
    Some(match w {
        "twenty" => 20,
        "thirty" => 30,
        "forty" | "fourty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "seventy" => 70,
        "eighty" => 80,
        "ninety" => 90,
        _ => return None,
    })
}

fn ordinal_value(w: &str) -> Option<u64> {
    Some(match w {
        "first" => 1,
        "second" => 2,
        "third" => 3,
        "fourth" => 4,
        "fifth" => 5,
        "sixth" => 6,
        "seventh" => 7,
        "eighth" => 8,
        "ninth" => 9,
        "tenth" => 10,
        "eleventh" => 11,
        "twelfth" => 12,
        "thirteenth" => 13,
        "fourteenth" => 14,
        "fifteenth" => 15,
        "sixteenth" => 16,
        "seventeenth" => 17,
        "eighteenth" => 18,
        "nineteenth" => 19,
        "twentieth" => 20,
        "thirtieth" => 30,
        _ => return None,
    })
}

fn scale_value(w: &str) -> Option<u64> {
    Some(match w {
        "hundred" => 100,
        "thousand" => 1_000,
        "million" => 1_000_000,
        "billion" => 1_000_000_000,
        _ => return None,
    })
}

fn is_number_word(w: &str) -> bool {
    unit_value(w).is_some() || tens_value(w).is_some() || scale_value(w).is_some()
}

/// Replace runs of number words with digits: "twenty five" → "25",
/// "one hundred and five" → "105", "two point five" → "2.5",
/// "a hundred" → "100". "oh" only counts inside a number ("seven oh five").
fn numbers(words: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        let starts = (is_number_word(w) && !matches!(w, "oh" | "hundred" | "thousand" | "million" | "billion"))
            || (matches!(w, "a" | "one") && words.get(i + 1).is_some_and(|n| scale_value(n).is_some()));
        if !starts {
            // "twenty first", "twenty-first" (already split) → 21.
            if let Some(o) = ordinal_value(w) {
                out.push(o.to_string());
            } else {
                out.push(w.to_string());
            }
            i += 1;
            continue;
        }
        let (value, used) = parse_number(&words[i..]);
        if used == 0 {
            out.push(w.to_string());
            i += 1;
            continue;
        }
        let mut text = value.to_string();
        let mut j = i + used;
        // Decimals: "two point five", "point" followed by digits.
        if words.get(j).is_some_and(|w| w == "point") {
            let mut frac = String::new();
            let mut k = j + 1;
            while let Some(d) = words.get(k).and_then(|w| unit_value(w).filter(|v| *v < 10)) {
                frac.push_str(&d.to_string());
                k += 1;
            }
            if !frac.is_empty() {
                text = format!("{text}.{frac}");
                j = k;
            }
        }
        // "twenty first" → 21.
        if value >= 20
            && value % 10 == 0
            && text == value.to_string()
            && let Some(o) = words.get(j).and_then(|w| ordinal_value(w)).filter(|o| *o < 10)
        {
            text = (value + o).to_string();
            j += 1;
        }
        out.push(text);
        // "seven oh five" → "7 05".
        if words.get(j).is_some_and(|w| w == "oh")
            && let Some(d) = words.get(j + 1).and_then(|w| unit_value(w)).filter(|d| (1..10).contains(d))
        {
            out.push(format!("0{d}"));
            j += 2;
        }
        i = j;
    }
    out
}

/// Parse a number from the start of `words`; returns the value and how many
/// words it used (0 if none).
fn parse_number(words: &[String]) -> (u64, usize) {
    let mut total: u64 = 0;
    let mut current: u64 = 0;
    let mut used = 0;
    let mut last_small = false; // the previous word was a unit or tens word
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        if (w == "a" || w == "one") && i == 0 && words.get(1).is_some_and(|n| scale_value(n).is_some()) {
            current = 1;
            i += 1;
            used = i;
            last_small = true;
            continue;
        }
        if let Some(t) = tens_value(w) {
            if last_small && !current.is_multiple_of(100) {
                break; // "twenty thirty" is two numbers
            }
            current += t;
            last_small = true;
        } else if let Some(u) = unit_value(w) {
            if w == "oh" && used == 0 {
                break;
            }
            if last_small && !current.is_multiple_of(10) {
                break; // "five six" is two numbers
            }
            if last_small && !current.is_multiple_of(100) && u >= 10 {
                break; // "twenty eleven"
            }
            current += u;
            last_small = true;
        } else if let Some(s) = scale_value(w) {
            if used == 0 {
                break;
            }
            if s == 100 {
                current = current.max(1) * 100;
            } else {
                total += current.max(1) * s;
                current = 0;
            }
            last_small = false;
        } else if w == "and"
            && used > 0
            && !last_small
            && words.get(i + 1).is_some_and(|n| unit_value(n).is_some() || tens_value(n).is_some())
        {
            // "one hundred and five"
        } else {
            break;
        }
        i += 1;
        used = i;
    }
    (total + current, used)
}

/// Words that carry no meaning for matching: politeness and hesitation.
pub fn is_filler(w: &str) -> bool {
    matches!(
        w,
        "please"
            | "um"
            | "uh"
            | "erm"
            | "er"
            | "hmm"
            | "ok"
            | "okay"
            | "so"
            | "just"
            | "kindly"
            | "now"
            | "thanks"
            | "thank"
            | "you"
            | "hey"
            | "yo"
            | "like"
            | "actually"
            | "quickly"
            | "real"
            | "go"
            | "ahead"
            | "maybe"
            | "right"
            | "well"
            | "oh"
    )
}

/// "a", "an" and "the": said or left out, they change nothing a command does.
pub fn is_article(w: &str) -> bool {
    matches!(w, "a" | "an" | "the")
}

/// Words with little weight when a template has them but the speaker left them out.
pub fn is_light(w: &str) -> bool {
    matches!(
        w,
        "a" | "an"
            | "the"
            | "to"
            | "for"
            | "of"
            | "me"
            | "my"
            | "is"
            | "it"
            | "on"
            | "in"
            | "at"
            | "by"
            | "up"
            | "please"
            | "what"
            | "can"
            | "could"
            | "would"
            | "will"
            | "do"
            | "i"
            | "you"
            | "your"
            | "this"
            | "that"
            | "some"
            | "and"
            | "be"
            | "are"
            | "how"
            | "with"
            | "from"
    )
}

/// The ways speech-to-text writes the wake word, alone or after "hey"/"ok".
const WAKE: &[&str] = &["hikari", "hikary", "hikaru", "hekari", "hikarri", "hikarie", "higari", "ikari", "kari"];

/// Drop a leading wake word ("Hikari, …", "Hey Hikari …", "hi kari …").
pub fn strip_wake(tokens: &[String]) -> &[String] {
    let mut t = tokens;
    if t.first().is_some_and(|w| matches!(w.as_str(), "hey" | "ok" | "okay" | "hi" | "hello" | "yo"))
        && t.get(1).is_some_and(|w| WAKE.contains(&w.as_str()) || w == "kari" || w == "carey")
    {
        t = &t[2..];
    } else if t.first().is_some_and(|w| WAKE.contains(&w.as_str())) {
        t = &t[1..];
    } else if t.len() >= 2 && t[0] == "hi" && matches!(t[1].as_str(), "kari" | "car" | "carey" | "curry") {
        t = &t[2..];
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> String {
        tokens(s).join(" ")
    }

    #[test]
    fn punctuation_and_case() {
        assert_eq!(n("Set a 5-minute timer."), "set a 5 minute timer");
        assert_eq!(n("What's 10% of 80?"), "what is 10 percent of 80");
        assert_eq!(n("Wake me at 7:30 a.m."), "wake me at 7:30 am");
        assert_eq!(n("It's 3.5 km"), "it is 3.5 km");
        assert_eq!(n("1,000 + 2"), "1000 plus 2");
        assert_eq!(n("Today's weather"), "today weather");
        assert_eq!(n("5min timer"), "5 min timer");
        assert_eq!(n("10pm"), "10 pm");
        assert_eq!(n("the 3rd"), "the 3");
        assert_eq!(n("minus 4"), "minus 4");
        assert_eq!(n("-4 degrees"), "minus 4 degrees");
        assert_eq!(n("7 o'clock"), "7 oclock");
    }

    #[test]
    fn spoken_numbers() {
        assert_eq!(n("twenty five minutes"), "25 minutes");
        assert_eq!(n("one hundred and five"), "105");
        assert_eq!(n("a hundred"), "100");
        assert_eq!(n("two point five hours"), "2.5 hours");
        assert_eq!(n("three thousand four hundred"), "3400");
        assert_eq!(n("set a timer for ten minutes"), "set a timer for 10 minutes");
        assert_eq!(n("a timer"), "a timer");
        assert_eq!(n("between three and five"), "between 3 and 5");
        assert_eq!(n("seven thirty pm"), "7 30 pm");
        assert_eq!(n("nineteen eighty four"), "19 84");
        assert_eq!(n("five six"), "5 6");
        assert_eq!(n("twenty first"), "21");
        assert_eq!(n("seven oh five"), "7 05");
        assert_eq!(n("one"), "1");
        assert_eq!(n("an hour and a half"), "an hour and a half");
    }

    #[test]
    fn breaks() {
        assert_eq!(
            tokens_with_breaks("Hikari, set a timer. Then dim it").join(" "),
            "hikari | set a timer | then dim it"
        );
        assert_eq!(tokens_with_breaks("3.5, 1,000 at 7 a.m.").join(" "), "3.5 | 1000 at 7 am");
    }

    #[test]
    fn wake_word() {
        let s = |x: &str| strip_wake(&tokens(x)).join(" ");
        assert_eq!(s("Hikari, what time is it?"), "what time is it");
        assert_eq!(s("Hey Hikari set a timer"), "set a timer");
        assert_eq!(s("hi kari what time"), "what time");
        assert_eq!(s("Kari, what day is it?"), "what day is it");
        assert_eq!(s("what time is it"), "what time is it");
    }
}
