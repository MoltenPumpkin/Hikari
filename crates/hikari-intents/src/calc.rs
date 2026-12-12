//! Spoken arithmetic: "5 plus 3 times 2", "square root of 81",
//! "15 percent of 80", "2 to the power of 10", "7 squared".

/// Parse the words of an expression and evaluate it. Returns the value and a
/// tidy written form ("5 + 3 × 2"). Requires at least one operator, so a bare
/// number is not an expression.
pub fn parse(words: &[String]) -> Option<(f64, String)> {
    let toks = lex(words)?;
    if !toks.iter().any(|t| matches!(t, Tok::Op(_) | Tok::Fn(_) | Tok::Post(_))) {
        return None;
    }
    let mut p = Parser { toks: &toks, pos: 0 };
    let (v, text) = p.expr()?;
    if p.pos != toks.len() || !v.is_finite() {
        return None;
    }
    Some((v, text))
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    Fn(&'static str),
    Post(&'static str),
    Open,
    Close,
}

fn lex(words: &[String]) -> Option<Vec<Tok>> {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let rest = &w[i..];
        let (tok, used) = match rest {
            ["plus" | "add" | "and", ..] if !out.is_empty() => (Tok::Op('+'), 1),
            ["minus" | "subtract" | "less", ..] if !out.is_empty() && !matches!(out.last(), Some(Tok::Op(_))) => {
                (Tok::Op('-'), 1)
            }
            ["minus" | "negative", n, ..] if n.parse::<f64>().is_ok() => (Tok::Num(-n.parse::<f64>().ok()?), 2),
            ["times" | "x" | "multiplied", "by", ..] if rest[0] == "multiplied" => (Tok::Op('*'), 2),
            ["times" | "x", ..] => (Tok::Op('*'), 1),
            ["multiplied" | "divided", "by", ..] => (Tok::Op(if rest[0] == "divided" { '/' } else { '*' }), 2),
            ["over", ..] => (Tok::Op('/'), 1),
            ["to", "the", "power", "of", ..] => (Tok::Op('^'), 4),
            ["to", "the", "power", ..] => (Tok::Op('^'), 3),
            ["raised", "to", "the", "power", "of", ..] => (Tok::Op('^'), 5),
            ["raised", "to", ..] => (Tok::Op('^'), 2),
            ["mod" | "modulo", ..] => (Tok::Op('%'), 1),
            ["percent", "of", ..] => (Tok::Op('p'), 2),
            ["squared", ..] => (Tok::Post("squared"), 1),
            ["cubed", ..] => (Tok::Post("cubed"), 1),
            ["factorial", ..] => (Tok::Post("factorial"), 1),
            ["the", "square", "root", "of", ..] => (Tok::Fn("sqrt"), 4),
            ["square", "root", "of", ..] => (Tok::Fn("sqrt"), 3),
            ["square", "root", ..] => (Tok::Fn("sqrt"), 2),
            ["the", "cube", "root", "of", ..] => (Tok::Fn("cbrt"), 4),
            ["cube", "root", "of", ..] => (Tok::Fn("cbrt"), 3),
            ["root", ..] => (Tok::Fn("sqrt"), 1),
            ["half", "of", ..] => (Tok::Fn("half"), 2),
            ["double", ..] => (Tok::Fn("double"), 1),
            ["open", "bracket", ..] | ["open", "parenthesis", ..] => (Tok::Open, 2),
            ["close", "bracket", ..] | ["close", "parenthesis", ..] => (Tok::Close, 2),
            ["pi", ..] => (Tok::Num(std::f64::consts::PI), 1),
            [n, ..] if n.parse::<f64>().is_ok() && !n.contains(':') => (Tok::Num(n.parse().ok()?), 1),
            _ => return None,
        };
        out.push(tok);
        i += used;
    }
    Some(out)
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    // expr := term (('+'|'-') term)*
    fn expr(&mut self) -> Option<(f64, String)> {
        let (mut v, mut t) = self.term()?;
        while let Some(Tok::Op(op @ ('+' | '-'))) = self.peek().cloned() {
            self.pos += 1;
            let (r, rt) = self.term()?;
            v = if op == '+' { v + r } else { v - r };
            t = format!("{t} {} {rt}", if op == '+' { "+" } else { "−" });
        }
        Some((v, t))
    }

    // term := power (('*'|'/'|'%'|'p') power)*
    fn term(&mut self) -> Option<(f64, String)> {
        let (mut v, mut t) = self.power()?;
        while let Some(Tok::Op(op @ ('*' | '/' | '%' | 'p'))) = self.peek().cloned() {
            self.pos += 1;
            let (r, rt) = self.power()?;
            (v, t) = match op {
                '*' => (v * r, format!("{t} × {rt}")),
                '/' => {
                    if r == 0.0 {
                        return None;
                    }
                    (v / r, format!("{t} ÷ {rt}"))
                }
                '%' => {
                    if r == 0.0 {
                        return None;
                    }
                    (v % r, format!("{t} mod {rt}"))
                }
                _ => (v / 100.0 * r, format!("{t}% of {rt}")),
            };
        }
        Some((v, t))
    }

    // power := unary ('^' power)?
    fn power(&mut self) -> Option<(f64, String)> {
        let (b, bt) = self.unary()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.pos += 1;
            let (e, et) = self.power()?;
            return Some((b.powf(e), format!("{bt}^{et}")));
        }
        Some((b, bt))
    }

    // unary := Fn unary | atom Post*
    fn unary(&mut self) -> Option<(f64, String)> {
        if let Some(Tok::Fn(f)) = self.peek().cloned() {
            self.pos += 1;
            let (v, t) = self.unary()?;
            return Some(match f {
                "sqrt" if v >= 0.0 => (v.sqrt(), format!("√{t}")),
                "cbrt" => (v.cbrt(), format!("∛{t}")),
                "half" => (v / 2.0, format!("{t} ÷ 2")),
                "double" => (v * 2.0, format!("2 × {t}")),
                _ => return None,
            });
        }
        let (mut v, mut t) = self.atom()?;
        while let Some(Tok::Post(p)) = self.peek().cloned() {
            self.pos += 1;
            (v, t) = match p {
                "squared" => (v * v, format!("{t}²")),
                "cubed" => (v * v * v, format!("{t}³")),
                _ => {
                    if v < 0.0 || v.fract() != 0.0 || v > 170.0 {
                        return None;
                    }
                    ((1..=v as u64).map(|x| x as f64).product(), format!("{t}!"))
                }
            };
        }
        Some((v, t))
    }

    fn atom(&mut self) -> Option<(f64, String)> {
        match self.peek()?.clone() {
            Tok::Num(n) => {
                self.pos += 1;
                Some((n, format(n)))
            }
            Tok::Open => {
                self.pos += 1;
                let (v, t) = self.expr()?;
                if self.peek() != Some(&Tok::Close) {
                    return None;
                }
                self.pos += 1;
                Some((v, format!("({t})")))
            }
            _ => None,
        }
    }
}

/// A number for speech and display: whole numbers without decimals, others
/// to at most 4 significant decimals, with thousands separators.
pub fn format(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let rounded = if v.abs() >= 1000.0 {
        (v * 100.0).round() / 100.0
    } else if v.abs() >= 1.0 {
        (v * 10_000.0).round() / 10_000.0
    } else {
        let digits = 3 - v.abs().log10().floor().max(-10.0) as i32;
        let p = 10f64.powi(digits.clamp(0, 12));
        (v * p).round() / p
    };
    let mut s = format!("{rounded}");
    if s.contains('e') {
        return format!("{v:.4e}");
    }
    // Thousands separators on the whole part.
    let (sign, rest) = if let Some(r) = s.strip_prefix('-') { ("-", r.to_string()) } else { ("", s.clone()) };
    let (whole, frac) = match rest.split_once('.') {
        Some((w, f)) => (w.to_string(), Some(f.to_string())),
        None => (rest, None),
    };
    if whole.len() > 4 {
        let mut grouped = String::new();
        for (i, c) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(c);
        }
        s = format!("{sign}{grouped}{}", frac.map(|f| format!(".{f}")).unwrap_or_default());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize::tokens;

    fn ev(s: &str) -> Option<f64> {
        parse(&tokens(s)).map(|(v, _)| v)
    }

    #[test]
    fn arithmetic() {
        assert_eq!(ev("5 plus 3 times 2"), Some(11.0));
        assert_eq!(ev("five plus three"), Some(8.0));
        assert_eq!(ev("10 divided by 4"), Some(2.5));
        assert_eq!(ev("2 to the power of 10"), Some(1024.0));
        assert_eq!(ev("square root of 81"), Some(9.0));
        assert_eq!(ev("15 percent of 80"), Some(12.0));
        assert_eq!(ev("15% of 80"), Some(12.0));
        assert_eq!(ev("7 squared"), Some(49.0));
        assert_eq!(ev("5 factorial"), Some(120.0));
        assert_eq!(ev("minus 4 times 3"), Some(-12.0));
        assert_eq!(ev("10 minus 4 minus 3"), Some(3.0));
        assert_eq!(ev("1 / 0"), None);
        assert_eq!(ev("12 * 12"), Some(144.0));
        assert_eq!(ev("42"), None, "a bare number is not an expression");
        assert_eq!(ev("5 plus bananas"), None);
        assert_eq!(parse(&tokens("5 plus 3 times 2")).unwrap().1, "5 + 3 × 2");
    }

    #[test]
    fn formatting() {
        assert_eq!(format(11.0), "11");
        assert_eq!(format(2.5), "2.5");
        assert_eq!(format(1.0 / 3.0), "0.3333");
        assert_eq!(format(1_234_567.0), "1,234,567");
        assert_eq!(format(1234.5), "1234.5");
        assert_eq!(format(-12_000.25), "-12,000.25");
        assert_eq!(format(0.000_123_456), "0.0001235");
    }
}
