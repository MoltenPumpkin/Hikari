//! Short D-Bus queries used during detection.

use crate::host::Host;
use crate::theme::PortalAppearance;
use std::time::Duration;
use zbus::{Connection, Variant};

const TIMEOUT: Duration = Duration::from_secs(2);

/// Connections to the session and system buses, when reachable.
#[derive(Default, Clone)]
pub struct Buses {
    pub session: Option<Connection>,
    pub system: Option<Connection>,
}

impl Buses {
    pub async fn connect(host: &Host) -> Self {
        if !host.is_live() {
            return Self::default();
        }
        let session = tokio::time::timeout(TIMEOUT, Connection::session()).await.ok().and_then(Result::ok);
        let system = tokio::time::timeout(TIMEOUT, Connection::system()).await.ok().and_then(Result::ok);
        Self { session, system }
    }
}

/// Names that are owned or can be activated on a bus. `None` when the bus is unreachable.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BusNames {
    pub session: Option<Vec<String>>,
    pub system: Option<Vec<String>>,
}

impl BusNames {
    pub async fn query(buses: &Buses) -> Self {
        Self {
            session: match &buses.session {
                Some(c) => names(c).await,
                None => None,
            },
            system: match &buses.system {
                Some(c) => names(c).await,
                None => None,
            },
        }
    }
}

async fn names(conn: &Connection) -> Option<Vec<String>> {
    let fut = async {
        let proxy = zbus::fdo::DBusProxy::new(conn).await.ok()?;
        let mut all: Vec<String> = proxy.list_names().await.ok()?.into_iter().map(|n| n.to_string()).collect();
        if let Ok(act) = proxy.list_activatable_names().await {
            all.extend(act.into_iter().map(|n| n.to_string()));
        }
        all.sort();
        all.dedup();
        Some(all)
    };
    tokio::time::timeout(TIMEOUT, fut).await.ok().flatten()
}

/// Unwrap variants nested inside variants (the old portal `Read` method adds a layer).
fn unwrap_variant<'a>(v: &'a Variant<'a>) -> &'a Variant<'a> {
    match v {
        Variant::Variant(inner) => unwrap_variant(inner),
        other => other,
    }
}

async fn portal_setting<T>(conn: &Connection, key: &str, convert: impl Fn(&Variant<'_>) -> Option<T>) -> Option<T> {
    let args = ("org.freedesktop.appearance", key);
    for method in ["ReadOne", "Read"] {
        let call = conn.call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            method,
            &args,
        );
        let Ok(Ok(msg)) = tokio::time::timeout(TIMEOUT, call).await else { continue };
        let body = msg.body();
        let Ok(v) = body.deserialize::<Variant<'_>>() else { continue };
        if let Some(out) = convert(unwrap_variant(&v)) {
            return Some(out);
        }
    }
    None
}

/// Read the appearance settings from xdg-desktop-portal.
pub async fn portal_appearance(buses: &Buses) -> Option<PortalAppearance> {
    let conn = buses.session.as_ref()?;
    let color_scheme = portal_setting(conn, "color-scheme", |v| match v {
        Variant::U32(n) => Some(*n),
        _ => None,
    })
    .await;
    let accent = portal_setting(conn, "accent-color", |v| <(f64, f64, f64)>::try_from(v.clone()).ok()).await;
    (color_scheme.is_some() || accent.is_some()).then_some(PortalAppearance { color_scheme, accent })
}
