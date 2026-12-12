//! Units of measure for conversions, entirely offline.

/// What a unit measures; only units of the same kind convert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Length,
    Mass,
    Volume,
    Temperature,
    Speed,
    Area,
    Data,
    Time,
    Energy,
    Pressure,
}

#[derive(Debug)]
pub struct Unit {
    pub id: &'static str,
    /// Singular and plural display names.
    pub one: &'static str,
    pub many: &'static str,
    pub kind: Kind,
    /// Size in the kind's base unit (metre, kilogram, litre, kelvin steps,
    /// metre per second, square metre, byte, second, joule, pascal).
    pub factor: f64,
    /// Added after scaling; only temperatures use it (to kelvin).
    pub offset: f64,
    /// Other names people say.
    pub aliases: &'static [&'static str],
}

macro_rules! unit {
    ($id:literal, $one:literal, $many:literal, $kind:ident, $factor:expr, [$($alias:literal),*]) => {
        Unit { id: $id, one: $one, many: $many, kind: Kind::$kind, factor: $factor, offset: 0.0, aliases: &[$($alias),*] }
    };
    ($id:literal, $one:literal, $many:literal, $kind:ident, $factor:expr, $offset:expr, [$($alias:literal),*]) => {
        Unit { id: $id, one: $one, many: $many, kind: Kind::$kind, factor: $factor, offset: $offset, aliases: &[$($alias),*] }
    };
}

pub static UNITS: &[Unit] = &[
    // Length (metres)
    unit!("mm", "millimetre", "millimetres", Length, 0.001, ["millimeter", "millimeters", "mm"]),
    unit!("cm", "centimetre", "centimetres", Length, 0.01, ["centimeter", "centimeters", "cm", "cms"]),
    unit!("m", "metre", "metres", Length, 1.0, ["meter", "meters", "m"]),
    unit!("km", "kilometre", "kilometres", Length, 1000.0, ["kilometer", "kilometers", "km", "kms", "k"]),
    unit!("in", "inch", "inches", Length, 0.0254, ["in"]),
    unit!("ft", "foot", "feet", Length, 0.3048, ["ft", "foots"]),
    unit!("yd", "yard", "yards", Length, 0.9144, ["yd", "yds"]),
    unit!("mi", "mile", "miles", Length, 1609.344, ["mi"]),
    unit!("nmi", "nautical mile", "nautical miles", Length, 1852.0, []),
    // Mass (kilograms)
    unit!("mg", "milligram", "milligrams", Mass, 1e-6, ["milligramme", "mg"]),
    unit!("g", "gram", "grams", Mass, 0.001, ["gramme", "grammes", "g"]),
    unit!("kg", "kilogram", "kilograms", Mass, 1.0, ["kilo", "kilos", "kilogramme", "kg", "kgs"]),
    unit!("t", "tonne", "tonnes", Mass, 1000.0, ["metric ton", "metric tons"]),
    unit!("oz", "ounce", "ounces", Mass, 0.028_349_523_125, ["oz"]),
    unit!("lb", "pound", "pounds", Mass, 0.453_592_37, ["lb", "lbs"]),
    unit!("st", "stone", "stone", Mass, 6.350_293_18, ["stones"]),
    // Volume (litres)
    unit!("ml", "millilitre", "millilitres", Volume, 0.001, ["milliliter", "milliliters", "ml", "mls"]),
    unit!("l", "litre", "litres", Volume, 1.0, ["liter", "liters", "l"]),
    unit!("tsp", "teaspoon", "teaspoons", Volume, 0.004_928_921_593_75, ["tsp"]),
    unit!("tbsp", "tablespoon", "tablespoons", Volume, 0.014_786_764_781_25, ["tbsp"]),
    unit!("floz", "fluid ounce", "fluid ounces", Volume, 0.029_573_529_562_5, ["fl oz"]),
    unit!("cup", "cup", "cups", Volume, 0.236_588_236_5, []),
    unit!("pt", "pint", "pints", Volume, 0.473_176_473, ["us pint", "us pints"]),
    unit!("qt", "quart", "quarts", Volume, 0.946_352_946, []),
    unit!("gal", "gallon", "gallons", Volume, 3.785_411_784, ["us gallon", "us gallons"]),
    unit!("impgal", "imperial gallon", "imperial gallons", Volume, 4.546_09, ["uk gallon", "uk gallons"]),
    // Temperature (kelvin)
    unit!(
        "c",
        "degree Celsius",
        "degrees Celsius",
        Temperature,
        1.0,
        273.15,
        ["celsius", "centigrade", "degrees celsius", "degree celsius", "degrees centigrade", "c"]
    ),
    unit!(
        "f",
        "degree Fahrenheit",
        "degrees Fahrenheit",
        Temperature,
        5.0 / 9.0,
        255.372_222_222_222_2,
        ["fahrenheit", "degrees fahrenheit", "degree fahrenheit", "f"]
    ),
    unit!("k", "kelvin", "kelvin", Temperature, 1.0, 0.0, ["kelvins", "degrees kelvin"]),
    // Speed (metres per second)
    unit!(
        "kmh",
        "kilometre per hour",
        "kilometres per hour",
        Speed,
        1000.0 / 3600.0,
        ["kilometers per hour", "km per hour", "km h", "kph", "kmh", "kilometre an hour", "kilometres an hour"]
    ),
    unit!("mph", "mile per hour", "miles per hour", Speed, 0.447_04, ["mph", "miles an hour", "mile an hour"]),
    unit!("ms", "metre per second", "metres per second", Speed, 1.0, ["meters per second", "m s"]),
    unit!("kn", "knot", "knots", Speed, 1852.0 / 3600.0, []),
    // Area (square metres)
    unit!("m2", "square metre", "square metres", Area, 1.0, ["square meter", "square meters"]),
    unit!("km2", "square kilometre", "square kilometres", Area, 1e6, ["square kilometer", "square kilometers"]),
    unit!("ft2", "square foot", "square feet", Area, 0.092_903_04, []),
    unit!("acre", "acre", "acres", Area, 4_046.856_422_4, []),
    unit!("ha", "hectare", "hectares", Area, 10_000.0, []),
    unit!("mi2", "square mile", "square miles", Area, 2_589_988.110_336, []),
    // Data (bytes)
    unit!("B", "byte", "bytes", Data, 1.0, []),
    unit!("KB", "kilobyte", "kilobytes", Data, 1e3, ["kb"]),
    unit!("MB", "megabyte", "megabytes", Data, 1e6, ["mb", "megs"]),
    unit!("GB", "gigabyte", "gigabytes", Data, 1e9, ["gb", "gigs"]),
    unit!("TB", "terabyte", "terabytes", Data, 1e12, ["tb"]),
    unit!("KiB", "kibibyte", "kibibytes", Data, 1024.0, []),
    unit!("MiB", "mebibyte", "mebibytes", Data, 1_048_576.0, []),
    unit!("GiB", "gibibyte", "gibibytes", Data, 1_073_741_824.0, []),
    unit!("bit", "bit", "bits", Data, 0.125, []),
    unit!("Mbit", "megabit", "megabits", Data, 125_000.0, ["mbit", "mbits"]),
    // Time (seconds)
    unit!("sec", "second", "seconds", Time, 1.0, ["secs"]),
    unit!("min", "minute", "minutes", Time, 60.0, ["mins"]),
    unit!("h", "hour", "hours", Time, 3600.0, ["hrs", "hr"]),
    unit!("day", "day", "days", Time, 86_400.0, []),
    unit!("week", "week", "weeks", Time, 604_800.0, []),
    unit!("year", "year", "years", Time, 31_557_600.0, []),
    // Energy (joules)
    unit!("J", "joule", "joules", Energy, 1.0, []),
    unit!("kJ", "kilojoule", "kilojoules", Energy, 1000.0, ["kj"]),
    unit!("cal", "calorie", "calories", Energy, 4184.0, ["kcal", "kilocalorie", "kilocalories"]),
    unit!("kWh", "kilowatt hour", "kilowatt hours", Energy, 3.6e6, ["kwh"]),
    // Pressure (pascals)
    unit!("kPa", "kilopascal", "kilopascals", Pressure, 1000.0, ["kpa"]),
    unit!("bar", "bar", "bar", Pressure, 100_000.0, ["bars"]),
    unit!("psi", "psi", "psi", Pressure, 6_894.757_293_168, ["pounds per square inch"]),
    unit!("atm", "atmosphere", "atmospheres", Pressure, 101_325.0, []),
];

/// Find a unit by any of its names ("miles", "degrees fahrenheit", "kph").
pub fn find(name: &str) -> Option<&'static Unit> {
    let name = name.trim();
    let name = name.strip_prefix("degrees ").filter(|r| !r.is_empty() && find_exact(r).is_some()).unwrap_or(name);
    find_exact(name)
}

fn find_exact(name: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|u| {
        u.one.eq_ignore_ascii_case(name)
            || u.many.eq_ignore_ascii_case(name)
            || u.id.eq_ignore_ascii_case(name) && name.len() > 1
            || u.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
    })
}

/// Convert `value` from one unit to another; `None` if they measure different things.
pub fn convert(value: f64, from: &Unit, to: &Unit) -> Option<f64> {
    if from.kind != to.kind {
        return None;
    }
    let base = value * from.factor + from.offset;
    Some((base - to.offset) / to.factor)
}

/// "3 miles", "1 mile", "2.5 kilograms": a value with its unit, for speech.
pub fn describe(value: f64, unit: &Unit) -> String {
    let v = crate::calc::format(value);
    let name = if (value - 1.0).abs() < f64::EPSILON { unit.one } else { unit.many };
    format!("{v} {name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(v: f64, a: &str, b: &str) -> f64 {
        convert(v, find(a).unwrap(), find(b).unwrap()).unwrap()
    }

    #[test]
    fn conversions() {
        assert!((c(1.0, "mile", "km") - 1.609_344).abs() < 1e-9);
        assert!((c(100.0, "celsius", "fahrenheit") - 212.0).abs() < 1e-9);
        assert!((c(32.0, "degrees fahrenheit", "degrees celsius")).abs() < 1e-9);
        assert!((c(0.0, "celsius", "kelvin") - 273.15).abs() < 1e-9);
        assert!((c(1.0, "pound", "kilograms") - 0.453_592_37).abs() < 1e-12);
        assert!((c(60.0, "mph", "kph") - 96.560_64).abs() < 1e-6);
        assert!((c(1.0, "gb", "mb") - 1000.0).abs() < 1e-9);
        assert!(convert(1.0, find("mile").unwrap(), find("kg").unwrap()).is_none());
    }

    #[test]
    fn names() {
        assert_eq!(find("Feet").unwrap().id, "ft");
        assert_eq!(find("kilometres per hour").unwrap().id, "kmh");
        assert_eq!(find("degrees celsius").unwrap().id, "c");
        assert!(find("bananas").is_none());
        assert_eq!(describe(1.0, find("miles").unwrap()), "1 mile");
        assert_eq!(describe(2.5, find("miles").unwrap()), "2.5 miles");
    }
}
