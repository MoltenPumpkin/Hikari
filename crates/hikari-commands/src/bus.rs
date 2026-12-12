//! D-Bus connections and property helpers.

use std::time::Duration;
use tokio::sync::OnceCell;
use zbus::{Connection, Variant};

const TIMEOUT: Duration = Duration::from_secs(3);

/// Session and system bus connections, opened on first use.
#[derive(Default)]
pub struct Buses {
    session: OnceCell<Option<Connection>>,
    system: OnceCell<Option<Connection>>,
}

impl Buses {
    pub async fn session(&self) -> Result<&Connection, String> {
        self.session
            .get_or_init(|| async { tokio::time::timeout(TIMEOUT, Connection::session()).await.ok()?.ok() })
            .await
            .as_ref()
            .ok_or_else(|| "the session bus is not reachable".into())
    }

    pub async fn system(&self) -> Result<&Connection, String> {
        self.system
            .get_or_init(|| async { tokio::time::timeout(TIMEOUT, Connection::system()).await.ok()?.ok() })
            .await
            .as_ref()
            .ok_or_else(|| "the system bus is not reachable".into())
    }
}

/// Call a method; errors become short strings.
pub async fn call<B>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> Result<zbus::Message, String>
where
    B: serde::Serialize + zbus::DynamicType,
{
    let fut = conn.call_method(Some(dest), path, Some(iface), method, body);
    match tokio::time::timeout(TIMEOUT, fut).await {
        Err(_) => Err(format!("{dest} did not answer")),
        Ok(Err(e)) => Err(short(&e)),
        Ok(Ok(m)) => Ok(m),
    }
}

fn short(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, desc, _) => {
            desc.clone().unwrap_or_else(|| name.as_str().rsplit('.').next().unwrap_or("error").to_string())
        }
        other => other.to_string(),
    }
}

/// Read one property and hand its (unwrapped) value to `f`.
pub async fn property<T>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    name: &str,
    f: impl FnOnce(&Variant<'_>) -> Option<T>,
) -> Option<T> {
    let reply = call(conn, dest, path, "org.freedesktop.DBus.Properties", "Get", &(iface, name)).await.ok()?;
    let body = reply.body();
    let v: Variant<'_> = body.deserialize().ok()?;
    f(unwrap(&v))
}

pub fn unwrap<'a>(v: &'a Variant<'a>) -> &'a Variant<'a> {
    match v {
        Variant::Variant(inner) => unwrap(inner),
        other => other,
    }
}

pub fn as_string(v: &Variant<'_>) -> Option<String> {
    match unwrap(v) {
        Variant::Str(s) => Some(s.as_str().to_string()),
        Variant::ObjectPath(p) => Some(p.as_str().to_string()),
        _ => None,
    }
}

pub fn as_u32(v: &Variant<'_>) -> Option<u32> {
    match unwrap(v) {
        Variant::U32(n) => Some(*n),
        Variant::I32(n) => u32::try_from(*n).ok(),
        Variant::U8(n) => Some(u32::from(*n)),
        _ => None,
    }
}

pub fn as_bool(v: &Variant<'_>) -> Option<bool> {
    match unwrap(v) {
        Variant::Bool(b) => Some(*b),
        _ => None,
    }
}

/// Strings in an array of strings (`as`), or a lone string.
pub fn as_strings(v: &Variant<'_>) -> Vec<String> {
    match unwrap(v) {
        Variant::Array(a) => a.inner().iter().filter_map(as_string).collect(),
        Variant::Str(s) => vec![s.as_str().to_string()],
        _ => Vec::new(),
    }
}

/// Names on the bus that start with `prefix`.
pub async fn names(conn: &Connection, prefix: &str) -> Vec<String> {
    let reply =
        call(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames", &()).await;
    let Ok(reply) = reply else { return Vec::new() };
    let names: Vec<String> = reply.body().deserialize().unwrap_or_default();
    names.into_iter().filter(|n| n.starts_with(prefix)).collect()
}
