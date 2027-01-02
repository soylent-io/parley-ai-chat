//! Rows of the session list: grouping by date and moving between sessions.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, ZonedDateTime};

use crate::clock::UnixMillis;
use crate::domain::SessionId;
use crate::store::SessionSummary;

/// When a session was last active, by local calendar day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Today,
    Yesterday,
    /// 2 to 7 days ago.
    Previous7Days,
    Older,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::Previous7Days => "Previous 7 days",
            Self::Older => "Older",
        }
    }
}

fn local(time: UnixMillis, tz: &TimeZone) -> ZonedDateTime {
    let time = Timestamp::from_millisecond(time).unwrap_or_default();
    time.to_zoned_datetime(tz.clone())
}

/// Where the local days begin that separate the groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Days {
    today: UnixMillis,
    yesterday: UnixMillis,
    /// 7 days ago.
    week: UnixMillis,
}

impl Days {
    pub fn new(now: UnixMillis, tz: &TimeZone) -> Self {
        let today = local(now, tz).date();
        let start = |days_ago: i64| {
            today
                .checked_sub(days_ago.days())
                .and_then(|date| date.to_zoned_datetime(tz.clone()))
                .map_or(UnixMillis::MIN, |start| start.timestamp().as_millisecond())
        };
        Self {
            today: start(0),
            yesterday: start(1),
            week: start(7),
        }
    }

    /// Times in the future count as today.
    pub fn group_for(&self, updated_at: UnixMillis) -> Group {
        if updated_at >= self.today {
            Group::Today
        } else if updated_at >= self.yesterday {
            Group::Yesterday
        } else if updated_at >= self.week {
            Group::Previous7Days
        } else {
            Group::Older
        }
    }
}

/// The day of a time, as short as it is clear: "Today", "3 Mar", "3 Mar 2025".
pub fn date_label(at: UnixMillis, now: UnixMillis, tz: &TimeZone) -> String {
    let group = Days::new(now, tz).group_for(at);
    if matches!(group, Group::Today | Group::Yesterday) {
        return group.title().into();
    }
    let at = local(at, tz);
    let format = if at.year() == local(now, tz).year() {
        "%-d %b"
    } else {
        "%-d %b %Y"
    };
    at.strftime(format).to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Header(Group),
    /// Index of the session.
    Session(usize),
}

/// The sessions, in list order, with a header before each group. Pinned ones come
/// first, without a header.
pub fn grouped(sessions: &[SessionSummary], days: &Days) -> Vec<Item> {
    let mut items = Vec::with_capacity(sessions.len() + 4);
    let mut current = None;
    for (index, session) in sessions.iter().enumerate() {
        let group = days.group_for(session.updated_at);
        if !session.pinned && current != Some(group) {
            current = Some(group);
            items.push(Item::Header(group));
        }
        items.push(Item::Session(index));
    }
    items
}

/// What to select when the selected session goes: the one below, else the one
/// above.
pub fn next_selection(sessions: &[SessionSummary], removed: SessionId) -> Option<SessionId> {
    let index = sessions.iter().position(|session| session.id == removed)?;
    let next = sessions
        .get(index + 1)
        .or_else(|| sessions.get(index.checked_sub(1)?))?;
    Some(next.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes to daylight saving time on 2026-03-08 and back on 2026-11-01.
    fn new_york() -> TimeZone {
        TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap()
    }

    fn at(time: &str) -> UnixMillis {
        let time: Timestamp = time.parse().unwrap();
        time.as_millisecond()
    }

    fn session(updated_at: &str) -> SessionSummary {
        SessionSummary {
            id: SessionId::generate(),
            title: None,
            updated_at: at(updated_at),
            archived_at: None,
            pinned: false,
            has_messages: true,
        }
    }

    #[test]
    fn groups_by_local_day() {
        use Group::{Older, Previous7Days, Today, Yesterday};
        for (now, updated_at, expected) in [
            // Around midnight.
            ("2026-06-15T00:00:00-04", "2026-06-15T00:00:00-04", Today),
            (
                "2026-06-15T00:00:00-04",
                "2026-06-14T23:59:59-04",
                Yesterday,
            ),
            ("2026-06-15T23:59:59-04", "2026-06-15T00:00:00-04", Today),
            (
                "2026-06-15T23:59:59-04",
                "2026-06-14T00:00:00-04",
                Yesterday,
            ),
            (
                "2026-06-15T12:00:00-04",
                "2026-06-13T23:59:59-04",
                Previous7Days,
            ),
            (
                "2026-06-15T12:00:00-04",
                "2026-06-08T00:00:00-04",
                Previous7Days,
            ),
            ("2026-06-15T12:00:00-04", "2026-06-07T23:59:59-04", Older),
            // The clock was wrong or set back.
            ("2026-06-15T12:00:00-04", "2026-06-20T12:00:00-04", Today),
            // 2026-03-08 has 23 hours: 24 hours ago is two days ago.
            (
                "2026-03-09T00:30:00-04",
                "2026-03-08T00:00:00-05",
                Yesterday,
            ),
            (
                "2026-03-09T00:30:00-04",
                "2026-03-07T23:30:00-05",
                Previous7Days,
            ),
            // 2026-11-01 has 25 hours: 24 hours ago can be today.
            ("2026-11-01T23:30:00-05", "2026-11-01T00:30:00-04", Today),
            (
                "2026-11-01T23:30:00-05",
                "2026-10-31T23:59:59-04",
                Yesterday,
            ),
        ] {
            let days = Days::new(at(now), &new_york());
            assert_eq!(
                days.group_for(at(updated_at)),
                expected,
                "{updated_at} seen at {now}"
            );
        }
    }

    #[test]
    fn dates_are_short() {
        for (time, expected) in [
            ("2026-06-15T01:00:00-04", "Today"),
            ("2026-06-14T01:00:00-04", "Yesterday"),
            ("2026-06-13T23:00:00-04", "13 Jun"),
            ("2026-01-01T00:00:00-05", "1 Jan"),
            ("2025-12-31T23:59:59-05", "31 Dec 2025"),
        ] {
            let now = at("2026-06-15T12:00:00-04");
            assert_eq!(date_label(at(time), now, &new_york()), expected);
        }
    }

    #[test]
    fn unusable_time_does_not_panic() {
        for now in [UnixMillis::MIN, UnixMillis::MAX] {
            Days::new(now, &TimeZone::UTC);
            date_label(now, 0, &TimeZone::UTC);
        }
    }

    #[test]
    fn headers_precede_groups_that_have_sessions() {
        let days = Days::new(at("2026-06-15T12:00:00Z"), &TimeZone::UTC);
        let sessions = [
            session("2026-06-15T11:00:00Z"),
            session("2026-06-15T10:00:00Z"),
            // Nothing yesterday.
            session("2026-06-11T10:00:00Z"),
            session("2026-05-15T10:00:00Z"),
        ];
        assert_eq!(
            grouped(&sessions, &days),
            [
                Item::Header(Group::Today),
                Item::Session(0),
                Item::Session(1),
                Item::Header(Group::Previous7Days),
                Item::Session(2),
                Item::Header(Group::Older),
                Item::Session(3),
            ]
        );
        assert_eq!(grouped(&[], &days), []);
    }

    #[test]
    fn pinned_sessions_have_no_header() {
        let days = Days::new(at("2026-06-15T12:00:00Z"), &TimeZone::UTC);
        let pinned = |updated_at| SessionSummary {
            pinned: true,
            ..session(updated_at)
        };
        let sessions = [
            pinned("2026-06-15T10:00:00Z"),
            pinned("2026-05-15T10:00:00Z"),
            session("2026-06-15T11:00:00Z"),
        ];
        assert_eq!(
            grouped(&sessions, &days),
            [
                Item::Session(0),
                Item::Session(1),
                Item::Header(Group::Today),
                Item::Session(2),
            ]
        );
    }

    #[test]
    fn next_selection_is_below_else_above() {
        let sessions = [(); 3].map(|()| session("2026-06-15T11:00:00Z"));
        let [a, b, c] = [&sessions[0], &sessions[1], &sessions[2]].map(|session| session.id);
        assert_eq!(next_selection(&sessions, a), Some(b));
        assert_eq!(next_selection(&sessions, b), Some(c));
        assert_eq!(next_selection(&sessions, c), Some(b));
        assert_eq!(next_selection(&sessions[..1], a), None);
        assert_eq!(next_selection(&sessions[..2], c), None, "not listed");
    }
}
