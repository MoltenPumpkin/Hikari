//! Approximate location: GeoClue2 first, then an IP lookup, then nothing.

use crate::dbus::Buses;
use hikari_core::profile::{Location, LocationSource};
use std::collections::HashMap;
use std::time::Duration;
use zbus::{Connection, OwnedObjectPath, Variant};

const GEOCLUE: &str = "org.freedesktop.GeoClue2";

/// Ask GeoClue2 for a city-level fix. Returns `None` if it is missing, not
/// authorised for Hikari, or does not answer within `wait`.
pub async fn geoclue(buses: &Buses, wait: Duration) -> Option<Location> {
    let conn = buses.system.as_ref()?;
    tokio::time::timeout(wait, geoclue_inner(conn)).await.ok().flatten()
}

async fn geoclue_inner(conn: &Connection) -> Option<Location> {
    let msg = conn
        .call_method(
            Some(GEOCLUE),
            "/org/freedesktop/GeoClue2/Manager",
            Some("org.freedesktop.GeoClue2.Manager"),
            "GetClient",
            &(),
        )
        .await
        .ok()?;
    let client: OwnedObjectPath = msg.body().deserialize().ok()?;
    let client = client.as_str().to_string();
    let set = |name: &'static str, value: Variant<'static>| {
        let client = client.clone();
        async move {
            conn.call_method(
                Some(GEOCLUE),
                client.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &("org.freedesktop.GeoClue2.Client", name, value),
            )
            .await
        }
    };
    set("DesktopId", Variant::from("hikari")).await.ok()?;
    // 4 = city-level accuracy: enough for weather and sunrise, without street-level tracking.
    set("RequestedAccuracyLevel", Variant::from(4u32)).await.ok()?;
    conn.call_method(Some(GEOCLUE), client.as_str(), Some("org.freedesktop.GeoClue2.Client"), "Start", &())
        .await
        .ok()?;

    let mut result = None;
    for _ in 0..40 {
        let reply = conn
            .call_method(
                Some(GEOCLUE),
                client.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.GeoClue2.Client", "Location"),
            )
            .await
            .ok()?;
        let body = reply.body();
        let v: Variant<'_> = body.deserialize().ok()?;
        let path = match &v {
            Variant::ObjectPath(p) => p.as_str().to_string(),
            Variant::Variant(inner) => match inner.as_ref() {
                Variant::ObjectPath(p) => p.as_str().to_string(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        if !path.is_empty() && path != "/" {
            result = read_location(conn, &path).await;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let _ =
        conn.call_method(Some(GEOCLUE), client.as_str(), Some("org.freedesktop.GeoClue2.Client"), "Stop", &()).await;
    result
}

async fn read_location(conn: &Connection, path: &str) -> Option<Location> {
    let reply = conn
        .call_method(
            Some(GEOCLUE),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &("org.freedesktop.GeoClue2.Location",),
        )
        .await
        .ok()?;
    let body = reply.body();
    let props: HashMap<String, Variant<'_>> = body.deserialize().ok()?;
    let num = |k: &str| match props.get(k) {
        Some(Variant::F64(f)) => Some(*f),
        _ => None,
    };
    let description = match props.get("Description") {
        Some(Variant::Str(s)) if !s.as_str().is_empty() => Some(s.as_str().to_string()),
        _ => None,
    };
    Some(Location {
        latitude: num("Latitude")?,
        longitude: num("Longitude")?,
        accuracy_m: num("Accuracy"),
        city: description,
        source: LocationSource::GeoClue,
        obtained_at: crate::now(),
        ..Default::default()
    })
}

/// A JSON IP-geolocation service and the field names it uses.
#[derive(Debug, Clone)]
pub struct IpProvider {
    pub url: &'static str,
    pub latitude: &'static str,
    pub longitude: &'static str,
    pub city: &'static str,
    pub region: &'static str,
    pub country: &'static str,
}

/// The default provider: ifconfig.co, an open-source (echoip) service that
/// needs no key. Hikari calls it at most once a day and caches the result.
///
/// Its current terms and rate limits could not be confirmed from the build
/// environment; check https://ifconfig.co before relying on it.
pub const DEFAULT_IP_PROVIDER: IpProvider = IpProvider {
    url: "https://ifconfig.co/json",
    latitude: "latitude",
    longitude: "longitude",
    city: "city",
    region: "region_name",
    country: "country",
};

/// Parse a provider's JSON reply.
pub fn parse_ip_reply(provider: &IpProvider, json: &serde_json::Value) -> Option<Location> {
    let num = |k: &str| json.get(k)?.as_f64();
    let text = |k: &str| json.get(k)?.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    Some(Location {
        latitude: num(provider.latitude)?,
        longitude: num(provider.longitude)?,
        city: text(provider.city),
        region: text(provider.region),
        country: text(provider.country),
        accuracy_m: Some(25_000.0),
        source: LocationSource::IpLookup,
        obtained_at: crate::now(),
    })
}

/// Look up the public IP's approximate location.
pub async fn ip_lookup(provider: &IpProvider, wait: Duration) -> Option<Location> {
    let client = crate::http::client(wait).ok()?;
    let reply = client.get(provider.url).header("Accept", "application/json").send().await.ok()?;
    let json: serde_json::Value = reply.error_for_status().ok()?.json().await.ok()?;
    parse_ip_reply(provider, &json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ifconfig_reply() {
        let json = serde_json::json!({
            "ip": "203.0.113.7", "country": "Ireland", "country_iso": "IE",
            "region_name": "Leinster", "city": "Dublin",
            "latitude": 53.3498, "longitude": -6.2603, "time_zone": "Europe/Dublin"
        });
        let loc = parse_ip_reply(&DEFAULT_IP_PROVIDER, &json).unwrap();
        assert_eq!(loc.city.as_deref(), Some("Dublin"));
        assert_eq!(loc.source, LocationSource::IpLookup);
        assert!((loc.latitude - 53.3498).abs() < 1e-9);
        assert!(parse_ip_reply(&DEFAULT_IP_PROVIDER, &serde_json::json!({"city": "x"})).is_none());
    }
}
