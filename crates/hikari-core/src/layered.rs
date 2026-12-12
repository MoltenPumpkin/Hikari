//! Layering user overrides on top of detected values.
//!
//! Detection produces a complete value; the user's override file holds a
//! partial TOML document with the same shape. Tables merge key by key and any
//! other value (including arrays) replaces the detected one outright.

use serde::{Serialize, de::DeserializeOwned};
use toml::{Table, Value};

/// Errors from applying overrides.
#[derive(Debug, thiserror::Error)]
pub enum LayerError {
    #[error("could not convert the detected value to TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("an override has the wrong type: {0}")]
    Deserialize(#[from] toml::de::Error),
}

/// The result of applying overrides.
#[derive(Debug, Clone)]
pub struct Layered<T> {
    /// The merged value.
    pub value: T,
    /// Dotted key paths whose values came from the override file.
    pub overridden: Vec<String>,
    /// Dotted key paths in the override file that matched nothing and were ignored.
    pub unknown: Vec<String>,
}

/// Apply `overrides` on top of `base`.
pub fn apply<T>(base: &T, overrides: &Table) -> Result<Layered<T>, LayerError>
where
    T: Serialize + DeserializeOwned,
{
    let mut merged = Value::try_from(base)?;
    let mut overridden = Vec::new();
    if let Value::Table(table) = &mut merged {
        merge_table(table, overrides, "", &mut overridden);
    }
    let value: T = merged.try_into()?;

    // Keys that serde dropped while deserializing do not exist in the type.
    let check = Value::try_from(&value)?;
    let (kept, unknown): (Vec<_>, Vec<_>) = overridden.into_iter().partition(|path| lookup(&check, path).is_some());
    Ok(Layered { value, overridden: kept, unknown })
}

/// Deep-merge `over` into `base`: tables merge key by key, anything else replaces.
pub fn merge(base: &mut Table, over: &Table) {
    merge_table(base, over, "", &mut Vec::new());
}

fn merge_table(base: &mut Table, over: &Table, prefix: &str, touched: &mut Vec<String>) {
    for (key, value) in over {
        let path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
        match (base.get_mut(key), value) {
            (Some(Value::Table(b)), Value::Table(o)) => merge_table(b, o, &path, touched),
            _ => {
                base.insert(key.clone(), value.clone());
                touched.push(path);
            }
        }
    }
}

fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(value, |v, key| v.as_table()?.get(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct Inner {
        a: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        b: Option<String>,
    }

    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct Outer {
        name: String,
        inner: Inner,
        list: Vec<u32>,
    }

    fn base() -> Outer {
        Outer { name: "x".into(), inner: Inner { a: 1, b: None }, list: vec![1, 2] }
    }

    #[test]
    fn merges_nested_and_replaces_arrays() {
        let over: Table = toml::from_str("list = [9]\n[inner]\na = 5\nb = \"set\"\n").unwrap();
        let out = apply(&base(), &over).unwrap();
        assert_eq!(out.value.inner, Inner { a: 5, b: Some("set".into()) });
        assert_eq!(out.value.list, vec![9]);
        assert_eq!(out.value.name, "x");
        let mut keys = out.overridden.clone();
        keys.sort();
        assert_eq!(keys, vec!["inner.a", "inner.b", "list"]);
        assert!(out.unknown.is_empty());
    }

    #[test]
    fn reports_unknown_keys() {
        let over: Table = toml::from_str("nope = 1\n[inner]\nzzz = true\n").unwrap();
        let out = apply(&base(), &over).unwrap();
        let mut unknown = out.unknown.clone();
        unknown.sort();
        assert_eq!(unknown, vec!["inner.zzz", "nope"]);
        assert_eq!(out.value, base());
    }

    #[test]
    fn wrong_types_are_errors() {
        let over: Table = toml::from_str("[inner]\na = \"five\"\n").unwrap();
        assert!(apply(&base(), &over).is_err());
    }
}
