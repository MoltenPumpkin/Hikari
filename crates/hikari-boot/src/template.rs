//! `{name}` templates in spoken and shown text.

use crate::vars::{VARIABLES, Vars};

/// The variable a `{…}` names: dots stand for underscores.
fn key(inside: &str) -> String {
    inside.trim().replace('.', "_")
}

/// The names in `text`'s braces; `{{` and `}}` are literal braces.
fn names(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'{' {
            if b.get(i + 1) == Some(&b'{') {
                i += 2;
                continue;
            }
            if let Some(end) = text[i + 1..].find('}') {
                out.push((i, i + 1 + end + 1, text[i + 1..i + 1 + end].to_string()));
                i += end + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Names in `text` that are not variables.
pub fn unknown(text: &str) -> Vec<String> {
    names(text).into_iter().map(|(_, _, n)| n).filter(|n| !VARIABLES.iter().any(|v| v.name == key(n))).collect()
}

/// `text` with each `{variable}` filled in; unknown ones are left as written.
pub fn fill(text: &str, vars: &Vars) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (start, end, name) in names(text) {
        out.push_str(&text[last..start]);
        match vars.get(&key(&name)) {
            Some(v) => out.push_str(&v.text()),
            None => out.push_str(&text[start..end]),
        }
        last = end;
    }
    out.push_str(&text[last..]);
    // An empty value should not leave "Good morning, ." behind.
    let out = out.replace(", .", ".").replace(", !", "!").replace(", ?", "?").replace(" ,", ",");
    out.replace("{{", "{").replace("}}", "}")
}
