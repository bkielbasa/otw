//! Unit conversions as typed in the launcher: "5 km in miles", "72 f to
//! c", "2 GB in MB", "3 cups to ml", "100 km/h in mph"; with no target
//! ("5 km") the usual other unit (miles).
//!
//! Data sizes are the SI ones (1 GB = 1000 MB), with KiB, MiB, GiB and
//! TiB for powers of 1024. No currencies: they need rates from the
//! network, and the launcher sends nothing anywhere while typing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::calc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    Length,
    Mass,
    Temperature,
    Volume,
    Data,
    Time,
    Speed,
    Area,
    Angle,
    Energy,
}

/// A unit: what it is called (lower case, first the symbol shown), its
/// names for one and many, its dimension, and how many base units one is
/// (temperatures: see [`to_base`]).
pub struct Unit {
    pub names: &'static [&'static str],
    pub one: &'static str,
    pub many: &'static str,
    pub dim: Dim,
    pub factor: f64,
}

const fn u(names: &'static [&'static str], one: &'static str, many: &'static str, dim: Dim, factor: f64) -> Unit {
    Unit { names, one, many, dim, factor }
}

use Dim::*;

/// Every unit known. Base units: metre, kilogram, kelvin (special),
/// litre, byte, second, metre per second, square metre, degree, joule.
pub static UNITS: &[Unit] = &[
    u(&["mm", "millimetre", "millimetres", "millimeter", "millimeters"], "millimetre", "millimetres", Length, 0.001),
    u(&["cm", "centimetre", "centimetres", "centimeter", "centimeters"], "centimetre", "centimetres", Length, 0.01),
    u(&["m", "metre", "metres", "meter", "meters"], "metre", "metres", Length, 1.0),
    u(&["km", "kilometre", "kilometres", "kilometer", "kilometers", "kms"], "kilometre", "kilometres", Length, 1000.0),
    u(&["in", "inch", "inches", "\""], "inch", "inches", Length, 0.0254),
    u(&["ft", "foot", "feet", "'"], "foot", "feet", Length, 0.3048),
    u(&["yd", "yard", "yards"], "yard", "yards", Length, 0.9144),
    u(&["mi", "mile", "miles"], "mile", "miles", Length, 1609.344),
    u(&["nmi", "nautical mile", "nautical miles"], "nautical mile", "nautical miles", Length, 1852.0),
    u(&["mg", "milligram", "milligrams"], "milligram", "milligrams", Mass, 1e-6),
    u(&["g", "gram", "grams", "gramme", "grammes"], "gram", "grams", Mass, 0.001),
    u(&["kg", "kilogram", "kilograms", "kilo", "kilos"], "kilogram", "kilograms", Mass, 1.0),
    u(&["t", "tonne", "tonnes", "ton", "tons"], "tonne", "tonnes", Mass, 1000.0),
    u(&["oz", "ounce", "ounces"], "ounce", "ounces", Mass, 0.028_349_523_125),
    u(&["lb", "lbs", "pound", "pounds"], "pound", "pounds", Mass, 0.453_592_37),
    u(&["st", "stone", "stones"], "stone", "stone", Mass, 6.350_293_18),
    u(&["c", "°c", "celsius", "degc", "centigrade"], "degree Celsius", "degrees Celsius", Temperature, 0.0),
    u(&["f", "°f", "fahrenheit", "degf"], "degree Fahrenheit", "degrees Fahrenheit", Temperature, 1.0),
    u(&["k", "kelvin", "kelvins"], "kelvin", "kelvins", Temperature, 2.0),
    u(&["ml", "millilitre", "millilitres", "milliliter", "milliliters"], "millilitre", "millilitres", Volume, 0.001),
    u(&["cl", "centilitre", "centilitres"], "centilitre", "centilitres", Volume, 0.01),
    u(&["dl", "decilitre", "decilitres"], "decilitre", "decilitres", Volume, 0.1),
    u(&["l", "litre", "litres", "liter", "liters"], "litre", "litres", Volume, 1.0),
    u(&["m3", "cubic metre", "cubic metres"], "cubic metre", "cubic metres", Volume, 1000.0),
    u(&["gal", "gallon", "gallons"], "US gallon", "US gallons", Volume, 3.785_411_784),
    u(&["qt", "quart", "quarts"], "US quart", "US quarts", Volume, 0.946_352_946),
    u(&["pt", "pint", "pints"], "US pint", "US pints", Volume, 0.473_176_473),
    u(&["cup", "cups"], "cup", "cups", Volume, 0.24),
    u(&["fl oz", "floz", "fluid ounce", "fluid ounces"], "US fluid ounce", "US fluid ounces", Volume, 0.029_573_529_562_5),
    u(&["tbsp", "tablespoon", "tablespoons"], "tablespoon", "tablespoons", Volume, 0.015),
    u(&["tsp", "teaspoon", "teaspoons"], "teaspoon", "teaspoons", Volume, 0.005),
    u(&["bit", "bits"], "bit", "bits", Data, 0.125),
    u(&["b", "byte", "bytes"], "byte", "bytes", Data, 1.0),
    u(&["kb", "kilobyte", "kilobytes"], "kilobyte", "kilobytes", Data, 1e3),
    u(&["mb", "megabyte", "megabytes"], "megabyte", "megabytes", Data, 1e6),
    u(&["gb", "gigabyte", "gigabytes"], "gigabyte", "gigabytes", Data, 1e9),
    u(&["tb", "terabyte", "terabytes"], "terabyte", "terabytes", Data, 1e12),
    u(&["pb", "petabyte", "petabytes"], "petabyte", "petabytes", Data, 1e15),
    u(&["kib", "kibibyte", "kibibytes"], "kibibyte", "kibibytes", Data, 1024.0),
    u(&["mib", "mebibyte", "mebibytes"], "mebibyte", "mebibytes", Data, 1_048_576.0),
    u(&["gib", "gibibyte", "gibibytes"], "gibibyte", "gibibytes", Data, 1_073_741_824.0),
    u(&["tib", "tebibyte", "tebibytes"], "tebibyte", "tebibytes", Data, 1_099_511_627_776.0),
    u(&["ms", "millisecond", "milliseconds"], "millisecond", "milliseconds", Time, 0.001),
    u(&["s", "sec", "secs", "second", "seconds"], "second", "seconds", Time, 1.0),
    u(&["min", "mins", "minute", "minutes"], "minute", "minutes", Time, 60.0),
    u(&["h", "hr", "hrs", "hour", "hours"], "hour", "hours", Time, 3600.0),
    u(&["d", "day", "days"], "day", "days", Time, 86_400.0),
    u(&["wk", "week", "weeks"], "week", "weeks", Time, 604_800.0),
    u(&["month", "months"], "month", "months", Time, 2_629_746.0),
    u(&["yr", "year", "years"], "year", "years", Time, 31_556_952.0),
    u(&["m/s", "mps", "metres per second", "meters per second"], "metre per second", "metres per second", Speed, 1.0),
    u(&["km/h", "kph", "kmh", "kmph", "kilometres per hour", "kilometers per hour"], "kilometre per hour", "kilometres per hour", Speed, 1.0 / 3.6),
    u(&["mph", "mi/h", "miles per hour"], "mile per hour", "miles per hour", Speed, 0.447_04),
    u(&["kn", "knot", "knots", "kt"], "knot", "knots", Speed, 1852.0 / 3600.0),
    u(&["m2", "m²", "sq m", "square metre", "square metres", "square meter", "square meters"], "square metre", "square metres", Area, 1.0),
    u(&["km2", "km²", "sq km", "square kilometre", "square kilometres"], "square kilometre", "square kilometres", Area, 1e6),
    u(&["ft2", "ft²", "sq ft", "square foot", "square feet"], "square foot", "square feet", Area, 0.092_903_04),
    u(&["ha", "hectare", "hectares"], "hectare", "hectares", Area, 10_000.0),
    u(&["acre", "acres", "ac"], "acre", "acres", Area, 4_046.856_422_4),
    u(&["deg", "degree", "degrees", "°"], "degree", "degrees", Angle, 1.0),
    u(&["rad", "radian", "radians"], "radian", "radians", Angle, 180.0 / core::f64::consts::PI),
    u(&["j", "joule", "joules"], "joule", "joules", Energy, 1.0),
    u(&["kj", "kilojoule", "kilojoules"], "kilojoule", "kilojoules", Energy, 1000.0),
    u(&["cal", "calorie", "calories"], "calorie", "calories", Energy, 4.184),
    u(&["kcal", "kilocalorie", "kilocalories"], "kilocalorie", "kilocalories", Energy, 4184.0),
    u(&["kwh", "kilowatt hour", "kilowatt hours"], "kilowatt hour", "kilowatt hours", Energy, 3.6e6),
];

/// The unit called `name` (any case, any of its names).
pub fn find(name: &str) -> Option<&'static Unit> {
    let name = name.trim().to_lowercase();
    let name = name.strip_suffix('.').unwrap_or(&name).trim().to_string();
    UNITS.iter().find(|unit| unit.names.contains(&name.as_str()))
}

/// The usual other unit, for "5 km" alone.
fn counterpart(unit: &Unit) -> Option<&'static Unit> {
    let symbol = unit.names[0];
    let other = match symbol {
        "km" => "mi",
        "mi" => "km",
        "m" => "ft",
        "ft" => "m",
        "cm" => "in",
        "in" => "cm",
        "yd" => "m",
        "kg" => "lb",
        "lb" => "kg",
        "g" => "oz",
        "oz" => "g",
        "st" => "kg",
        "c" => "f",
        "f" => "c",
        "k" => "c",
        "l" => "gal",
        "gal" => "l",
        "ml" => "fl oz",
        "fl oz" => "ml",
        "cup" => "ml",
        "km/h" => "mph",
        "mph" => "km/h",
        "kn" => "km/h",
        "ha" => "acre",
        "acre" => "ha",
        "kcal" => "kj",
        "kj" => "kcal",
        _ => return None,
    };
    find(other)
}

fn to_base(unit: &Unit, x: f64) -> f64 {
    if unit.dim != Temperature {
        return x * unit.factor;
    }
    match unit.names[0] {
        "c" => x + 273.15,
        "f" => (x - 32.0) * 5.0 / 9.0 + 273.15,
        _ => x,
    }
}

fn from_base(unit: &Unit, x: f64) -> f64 {
    if unit.dim != Temperature {
        return x / unit.factor;
    }
    match unit.names[0] {
        "c" => x - 273.15,
        "f" => (x - 273.15) * 9.0 / 5.0 + 32.0,
        _ => x,
    }
}

/// A conversion done.
#[derive(Clone, Debug, PartialEq)]
pub struct Conversion {
    pub amount: f64,
    pub from: &'static str,
    pub to: &'static str,
    pub result: f64,
    /// The result for reading ("3.107 mi").
    pub text: String,
    /// The number alone, for copying ("3.107").
    pub copy: String,
    /// In words ("5 kilometres = 3.107 miles").
    pub sentence: String,
}

/// The symbol shown after a number: the unit's first name, written as
/// people write it.
fn symbol(unit: &Unit) -> String {
    match unit.names[0] {
        "c" => String::from("°C"),
        "f" => String::from("°F"),
        "k" => String::from("K"),
        "b" => String::from("B"),
        s if unit.dim == Data && s != "bit" => {
            // kb -> kB, mb -> MB, kib -> KiB.
            let mut out = s.to_ascii_uppercase();
            if s.ends_with("ib") {
                out = format!("{}iB", &out[..out.len() - 2]);
            }
            if s == "kb" {
                out = String::from("kB");
            }
            out
        }
        "l" => String::from("L"),
        "kwh" => String::from("kWh"),
        "j" => String::from("J"),
        "kj" => String::from("kJ"),
        s => s.to_string(),
    }
}

fn words(unit: &Unit, x: f64) -> &'static str {
    if x == 1.0 {
        unit.one
    } else {
        unit.many
    }
}

/// Split "5km", "5 km", "72°f", "3 fl oz" into the amount's text and the
/// unit: the longest ending that names a unit (up to three words).
fn amount_and_unit(text: &str) -> Option<(f64, &'static Unit)> {
    let text = text.trim();
    // Where the unit may start: after the amount's last digit or bracket.
    let cut = text.rfind(|c: char| c.is_ascii_digit() || c == ')' || c == '%')? + 1;
    let (amount, unit) = text.split_at(cut);
    let unit = find(unit)?;
    let amount = calc::evaluate_with(amount, true)?;
    Some((amount, unit))
}

/// The words that put the target unit after the amount.
const JOINERS: &[&str] = &[" in ", " to ", " into ", " as ", " -> ", " = ", " => "];

/// `text` as a conversion, if it is one.
pub fn convert(text: &str) -> Option<Conversion> {
    let lower = text.trim().to_lowercase();
    let split = JOINERS.iter().filter_map(|j| lower.rfind(j).map(|at| (at, j.len()))).max_by_key(|(at, _)| *at);
    let (from_text, to) = match split {
        Some((at, len)) => {
            let target = find(&lower[at + len..])?;
            (&lower[..at], Some(target))
        }
        None => (lower.as_str(), None),
    };
    let (amount, from) = amount_and_unit(from_text)?;
    let to = match to {
        Some(to) => to,
        None => counterpart(from)?,
    };
    if from.dim != to.dim || core::ptr::eq(from, to) {
        return None;
    }
    let result = from_base(to, to_base(from, amount));
    let copy = calc::format(result, 4, false);
    let text = format!("{} {}", calc::format(result, 4, true), symbol(to));
    let sentence = format!("{} {} = {} {}", calc::format(amount, 10, true), words(from, amount), calc::format(result, 4, true), words(to, result));
    Some(Conversion { amount, from: from.names[0], to: to.names[0], result, text, copy, sentence })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn text(input: &str) -> String {
        convert(input).unwrap_or_else(|| panic!("{input} converts")).text
    }

    #[test]
    fn the_issues_examples() {
        let km = convert("5 km in miles").unwrap();
        assert_eq!(km.copy, "3.107");
        assert_eq!(km.text, "3.107 mi");
        assert_eq!(km.sentence, "5 kilometres = 3.107 miles");
        assert_eq!(text("72 f to c"), "22.22 °C");
        assert_eq!(text("2 GB in MB"), "2,000 MB");
        assert_eq!(text("2 GiB in MiB"), "2,048 MiB");
    }

    #[test]
    fn many_ways_of_writing_it() {
        assert_eq!(text("5km to mi"), "3.107 mi");
        assert_eq!(text("5 kilometres into miles"), "3.107 mi");
        assert_eq!(text("100 km/h in mph"), "62.14 mph");
        assert_eq!(text("1 fl oz in ml"), "29.57 ml");
        assert_eq!(text("3 cups to ml"), "720 ml");
        assert_eq!(text("1.5 hours in minutes"), "90 min");
        assert_eq!(text("2*3 kg in lb"), "13.23 lb");
        assert_eq!(text("-40 c in f"), "-40 °F");
        assert_eq!(text("300 k in c"), "26.85 °C");
        assert_eq!(text("1 acre in m2"), "4,047 m2");
        assert_eq!(text("180 deg in rad"), "3.142 rad");
        assert_eq!(text("8 bits in bytes"), "1 B");
        assert_eq!(text("1 kwh in kj"), "3,600 kJ");
    }

    #[test]
    fn a_unit_alone_goes_to_its_usual_counterpart() {
        assert_eq!(text("5 km"), "3.107 mi");
        assert_eq!(text("20c"), "68 °F");
        assert_eq!(text("10 lb"), "4.536 kg");
        assert_eq!(text("5 in"), "12.7 cm");
        assert!(convert("5 s").is_none(), "no usual counterpart");
    }

    #[test]
    fn what_does_not_convert() {
        for input in ["5 km in kg", "km in miles", "notepad", "5", "time in tokyo", "12*7", "5 km in km", "7zip", "5 apples in pears"] {
            assert!(convert(input).is_none(), "{input}");
        }
    }

    #[test]
    fn every_unit_has_distinct_names() {
        let mut seen = Vec::new();
        for unit in UNITS {
            for name in unit.names {
                assert!(!seen.contains(name), "{name} twice");
                seen.push(*name);
            }
        }
    }
}
