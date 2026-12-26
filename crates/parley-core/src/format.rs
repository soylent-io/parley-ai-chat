//! Short numbers and local times.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::clock::UnixMillis;

/// "340", "1.2k", "3M".
pub fn count(count: u64) -> String {
    scaled(count, ["", "k", "M"])
}

/// "12 B", "3.4 kB", "2 MB".
pub fn size(bytes: u64) -> String {
    scaled(bytes, [" B", " kB", " MB"])
}

/// `format` is that of `strftime`.
pub fn local_time(at: UnixMillis, tz: &TimeZone, format: &str) -> String {
    let at = Timestamp::from_millisecond(at).unwrap_or_default();
    at.to_zoned_datetime(tz.clone())
        .strftime(format)
        .to_string()
}

fn scaled(number: u64, [one, thousand, million]: [&str; 3]) -> String {
    let (unit, name) = match number {
        // From here on it would be rounded to 1000k.
        999_950.. => (1_000_000, million),
        1000.. => (1000, thousand),
        _ => return format!("{number}{one}"),
    };
    let tenths = (number * 10 + unit / 2) / unit;
    match tenths % 10 {
        0 => format!("{}{name}", tenths / 10),
        tenth => format!("{}.{tenth}{name}", tenths / 10),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        for (number, expected) in [
            (0, "0"),
            (340, "340"),
            (999, "999"),
            (1000, "1k"),
            (1234, "1.2k"),
            (1250, "1.3k"),
            (128_000, "128k"),
            (999_949, "999.9k"),
            (999_950, "1M"),
            (2_340_000, "2.3M"),
        ] {
            assert_eq!(count(number), expected);
        }
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1250), "1.3 kB");
        assert_eq!(size(31_540_000), "31.5 MB");
    }
}
