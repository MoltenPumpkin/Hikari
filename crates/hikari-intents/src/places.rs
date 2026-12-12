//! Places for world clocks: cities, countries and zone names, resolved to IANA
//! time zones offline, from the bundled time zone database.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Common names that are not the last part of a zone id.
const ALIASES: &[(&str, &str)] = &[
    ("utc", "UTC"),
    ("gmt", "Etc/GMT"),
    ("greenwich", "Etc/GMT"),
    ("zulu", "UTC"),
    ("uk", "Europe/London"),
    ("the uk", "Europe/London"),
    ("england", "Europe/London"),
    ("britain", "Europe/London"),
    ("great britain", "Europe/London"),
    ("scotland", "Europe/London"),
    ("wales", "Europe/London"),
    ("ireland", "Europe/Dublin"),
    ("france", "Europe/Paris"),
    ("germany", "Europe/Berlin"),
    ("munich", "Europe/Berlin"),
    ("frankfurt", "Europe/Berlin"),
    ("hamburg", "Europe/Berlin"),
    ("spain", "Europe/Madrid"),
    ("barcelona", "Europe/Madrid"),
    ("portugal", "Europe/Lisbon"),
    ("italy", "Europe/Rome"),
    ("milan", "Europe/Rome"),
    ("venice", "Europe/Rome"),
    ("netherlands", "Europe/Amsterdam"),
    ("holland", "Europe/Amsterdam"),
    ("belgium", "Europe/Brussels"),
    ("switzerland", "Europe/Zurich"),
    ("geneva", "Europe/Zurich"),
    ("austria", "Europe/Vienna"),
    ("poland", "Europe/Warsaw"),
    ("sweden", "Europe/Stockholm"),
    ("norway", "Europe/Oslo"),
    ("denmark", "Europe/Copenhagen"),
    ("finland", "Europe/Helsinki"),
    ("greece", "Europe/Athens"),
    ("turkey", "Europe/Istanbul"),
    ("ukraine", "Europe/Kyiv"),
    ("kiev", "Europe/Kyiv"),
    ("russia", "Europe/Moscow"),
    ("st petersburg", "Europe/Moscow"),
    ("saint petersburg", "Europe/Moscow"),
    ("czech republic", "Europe/Prague"),
    ("czechia", "Europe/Prague"),
    ("hungary", "Europe/Budapest"),
    ("romania", "Europe/Bucharest"),
    ("iceland", "Atlantic/Reykjavik"),
    ("israel", "Asia/Jerusalem"),
    ("tel aviv", "Asia/Jerusalem"),
    ("egypt", "Africa/Cairo"),
    ("south africa", "Africa/Johannesburg"),
    ("cape town", "Africa/Johannesburg"),
    ("kenya", "Africa/Nairobi"),
    ("nigeria", "Africa/Lagos"),
    ("morocco", "Africa/Casablanca"),
    ("uae", "Asia/Dubai"),
    ("abu dhabi", "Asia/Dubai"),
    ("saudi arabia", "Asia/Riyadh"),
    ("iran", "Asia/Tehran"),
    ("pakistan", "Asia/Karachi"),
    ("islamabad", "Asia/Karachi"),
    ("lahore", "Asia/Karachi"),
    ("india", "Asia/Kolkata"),
    ("mumbai", "Asia/Kolkata"),
    ("bombay", "Asia/Kolkata"),
    ("delhi", "Asia/Kolkata"),
    ("new delhi", "Asia/Kolkata"),
    ("bangalore", "Asia/Kolkata"),
    ("bengaluru", "Asia/Kolkata"),
    ("chennai", "Asia/Kolkata"),
    ("calcutta", "Asia/Kolkata"),
    ("hyderabad", "Asia/Kolkata"),
    ("nepal", "Asia/Kathmandu"),
    ("bangladesh", "Asia/Dhaka"),
    ("thailand", "Asia/Bangkok"),
    ("vietnam", "Asia/Ho_Chi_Minh"),
    ("hanoi", "Asia/Ho_Chi_Minh"),
    ("saigon", "Asia/Ho_Chi_Minh"),
    ("indonesia", "Asia/Jakarta"),
    ("bali", "Asia/Makassar"),
    ("malaysia", "Asia/Kuala_Lumpur"),
    ("philippines", "Asia/Manila"),
    ("china", "Asia/Shanghai"),
    ("beijing", "Asia/Shanghai"),
    ("shenzhen", "Asia/Shanghai"),
    ("guangzhou", "Asia/Shanghai"),
    ("taiwan", "Asia/Taipei"),
    ("japan", "Asia/Tokyo"),
    ("osaka", "Asia/Tokyo"),
    ("kyoto", "Asia/Tokyo"),
    ("korea", "Asia/Seoul"),
    ("south korea", "Asia/Seoul"),
    ("australia", "Australia/Sydney"),
    ("canberra", "Australia/Sydney"),
    ("new zealand", "Pacific/Auckland"),
    ("wellington", "Pacific/Auckland"),
    ("hawaii", "Pacific/Honolulu"),
    ("alaska", "America/Anchorage"),
    ("usa", "America/New_York"),
    ("america", "America/New_York"),
    ("washington dc", "America/New_York"),
    ("washington d c", "America/New_York"),
    ("dc", "America/New_York"),
    ("boston", "America/New_York"),
    ("miami", "America/New_York"),
    ("atlanta", "America/New_York"),
    ("philadelphia", "America/New_York"),
    ("eastern time", "America/New_York"),
    ("eastern", "America/New_York"),
    ("est", "America/New_York"),
    ("edt", "America/New_York"),
    ("central time", "America/Chicago"),
    ("central", "America/Chicago"),
    ("cst", "America/Chicago"),
    ("texas", "America/Chicago"),
    ("dallas", "America/Chicago"),
    ("houston", "America/Chicago"),
    ("austin", "America/Chicago"),
    ("mountain time", "America/Denver"),
    ("mountain", "America/Denver"),
    ("mst", "America/Denver"),
    ("arizona", "America/Phoenix"),
    ("pacific time", "America/Los_Angeles"),
    ("pacific", "America/Los_Angeles"),
    ("pst", "America/Los_Angeles"),
    ("pdt", "America/Los_Angeles"),
    ("california", "America/Los_Angeles"),
    ("la", "America/Los_Angeles"),
    ("l a", "America/Los_Angeles"),
    ("san francisco", "America/Los_Angeles"),
    ("seattle", "America/Los_Angeles"),
    ("las vegas", "America/Los_Angeles"),
    ("san diego", "America/Los_Angeles"),
    ("portland", "America/Los_Angeles"),
    ("silicon valley", "America/Los_Angeles"),
    ("canada", "America/Toronto"),
    ("ottawa", "America/Toronto"),
    ("montreal", "America/Toronto"),
    ("quebec", "America/Toronto"),
    ("calgary", "America/Edmonton"),
    ("mexico", "America/Mexico_City"),
    ("brazil", "America/Sao_Paulo"),
    ("rio", "America/Sao_Paulo"),
    ("rio de janeiro", "America/Sao_Paulo"),
    ("argentina", "America/Argentina/Buenos_Aires"),
    ("buenos aires", "America/Argentina/Buenos_Aires"),
    ("chile", "America/Santiago"),
    ("peru", "America/Lima"),
    ("colombia", "America/Bogota"),
    ("venezuela", "America/Caracas"),
];

fn index() -> &'static HashMap<String, String> {
    static INDEX: OnceLock<HashMap<String, String>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut map = HashMap::new();
        for name in jiff::tz::db().available() {
            let id = name.as_str().to_string();
            if id.starts_with("Etc/") || id.starts_with("posix/") || id.starts_with("right/") {
                continue;
            }
            if let Some(city) = id.rsplit('/').next() {
                let key = city.replace('_', " ").to_lowercase();
                // Prefer canonical-looking ids (Continent/City) over links.
                map.entry(key).or_insert_with(|| id.clone());
            }
        }
        for (alias, zone) in ALIASES {
            map.insert((*alias).to_string(), (*zone).to_string());
        }
        map
    })
}

/// The IANA zone for a spoken place name, if known.
pub fn find(name: &str) -> Option<String> {
    let key = name.trim().to_lowercase();
    let key = key.strip_prefix("the ").unwrap_or(&key);
    let key = key.strip_suffix(" time").filter(|k| index().contains_key(*k)).unwrap_or(key);
    index().get(key).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cities_and_countries() {
        assert_eq!(find("Tokyo").as_deref(), Some("Asia/Tokyo"));
        assert_eq!(find("new york").as_deref(), Some("America/New_York"));
        assert_eq!(find("London").as_deref(), Some("Europe/London"));
        assert_eq!(find("japan").as_deref(), Some("Asia/Tokyo"));
        assert_eq!(find("pacific time").as_deref(), Some("America/Los_Angeles"));
        assert_eq!(find("sydney").as_deref(), Some("Australia/Sydney"));
        assert_eq!(find("india").as_deref(), Some("Asia/Kolkata"));
        assert_eq!(find("the uk").as_deref(), Some("Europe/London"));
        assert_eq!(find("tokyo time").as_deref(), Some("Asia/Tokyo"));
        assert!(find("bananas").is_none());
        // Every alias must name a zone the database has.
        for (alias, zone) in ALIASES {
            assert!(jiff::tz::db().get(zone).is_ok(), "{alias} → {zone}");
        }
    }
}
