//! Footprint targets, parsed from `footprint-targets.md`
//! (e.g. `RSS ~50 MB with no window open`).
//! Targets are desired values, not limits: a miss is a warning.

pub const MB: u64 = 1024 * 1024;

/// Warn when idle CPU reaches this share of one core (target: ~0 %).
pub const IDLE_CPU_PERCENT: f64 = 0.5;

/// Target sizes in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Targets {
    pub rss_window_open: u64,
    pub rss_window_closed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measurements {
    pub rss_window_open_bytes: u64,
    pub rss_window_closed_bytes: u64,
    pub idle_cpu_percent: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub name: &'static str,
    pub measured: String,
    pub target: String,
    pub met: bool,
}

impl Targets {
    pub fn parse(config: &str) -> Result<Self, String> {
        let text = config.split_whitespace().collect::<Vec<_>>().join(" ");
        Ok(Self {
            rss_window_closed: mb_before(&text, "MB with no window open")?,
            rss_window_open: mb_before(&text, "MB with the main window open")?,
        })
    }

    pub fn check(&self, m: &Measurements) -> [Check; 3] {
        [
            check_bytes(
                "RSS, window open",
                m.rss_window_open_bytes,
                self.rss_window_open,
            ),
            check_bytes(
                "RSS, no window",
                m.rss_window_closed_bytes,
                self.rss_window_closed,
            ),
            Check {
                name: "idle CPU",
                measured: format!("{:.2} %", m.idle_cpu_percent),
                target: format!("< {IDLE_CPU_PERCENT:.1} %"),
                met: m.idle_cpu_percent < IDLE_CPU_PERCENT,
            },
        ]
    }
}

fn check_bytes(name: &'static str, measured: u64, target: u64) -> Check {
    Check {
        name,
        measured: fmt_mb(measured),
        target: format!("~{}", fmt_mb(target)),
        met: measured <= target,
    }
}

#[allow(clippy::cast_precision_loss)]
pub fn fmt_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / MB as f64)
}

/// Number right before `suffix`, e.g. `~80 MB with the main window open`.
fn mb_before(text: &str, suffix: &str) -> Result<u64, String> {
    let end = text
        .find(suffix)
        .ok_or_else(|| format!("target {suffix:?} not found"))?;
    let head = text[..end].trim_end();
    let start = head
        .rfind(|c: char| !c.is_ascii_digit())
        .map_or(0, |i| i + 1);
    let number = &head[start..];
    number
        .parse::<u64>()
        .map(|n| n * MB)
        .map_err(|e| format!("bad target number {number:?}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = include_str!("../../footprint-targets.md");

    fn targets() -> Targets {
        Targets::parse(CONFIG).unwrap()
    }

    fn within() -> Measurements {
        Measurements {
            rss_window_open_bytes: 60 * MB,
            rss_window_closed_bytes: 30 * MB,
            idle_cpu_percent: 0.1,
        }
    }

    #[test]
    fn parses_targets_from_config() {
        assert_eq!(
            targets(),
            Targets {
                rss_window_open: 80 * MB,
                rss_window_closed: 50 * MB,
            }
        );
    }

    #[test]
    fn missing_target_is_an_error() {
        assert!(Targets::parse("nothing here").is_err());
    }

    #[test]
    fn within_targets_all_met() {
        assert!(targets().check(&within()).iter().all(|c| c.met));
    }

    #[test]
    fn misses_are_reported_per_check() {
        let checks = targets().check(&Measurements {
            rss_window_open_bytes: 80 * MB + 1,
            idle_cpu_percent: 0.5,
            ..within()
        });
        let missed: Vec<_> = checks.iter().filter(|c| !c.met).map(|c| c.name).collect();
        assert_eq!(missed, ["RSS, window open", "idle CPU"]);
    }
}
