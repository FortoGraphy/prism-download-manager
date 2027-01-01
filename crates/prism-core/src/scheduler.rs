//! Queue schedule evaluation (pure time logic; the manager drives it with a ticker).
//!
//! A schedule fires on *crossings*: the manager remembers the previous tick and asks
//! whether a start or stop moment lies in `(prev, now]`. This makes it robust to
//! irregular ticks, sleep/resume (a missed start is fired once on wake-up as long as
//! it happened less than [`CATCH_UP`] ago, a missed stop always) and never fires the same
//! moment twice.

use crate::model::Schedule;
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};

/// Missed start moments older than this (e.g. the PC was off all day) are skipped.
pub const CATCH_UP: Duration = Duration::minutes(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Due {
    pub start: bool,
    pub stop: bool,
    /// The stop was missed by more than [`CATCH_UP`]. The queue still has to stop, but its finish
    /// action (shut down, sleep) would come out of nowhere.
    pub late: bool,
}

pub fn parse_time(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(s.trim(), "%H:%M:%S"))
        .ok()
}

fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()
}

/// Is the schedule active on this calendar day?
pub fn runs_on(schedule: &Schedule, date: NaiveDate) -> bool {
    if let Some(once) = schedule.once_date.as_deref().and_then(parse_date) {
        return once == date;
    }
    schedule.days.is_empty()
        || schedule
            .days
            .contains(&(date.weekday().number_from_monday() as u8))
}

/// Which schedule moments happened in `(prev, now]`?
pub fn due(schedule: &Schedule, prev: NaiveDateTime, now: NaiveDateTime) -> Due {
    if !schedule.enabled || now <= prev {
        return Due::default();
    }
    let prev = prev.max(now - Duration::days(400));
    // The last such moment in `(prev, now]`. The window can span midnight, so each day it touches.
    let last = |time: Option<&str>| -> Option<NaiveDateTime> {
        let t = time.and_then(parse_time)?;
        now.date()
            .iter_days()
            .rev()
            .take_while(|day| *day >= prev.date())
            .map(|day| (day, day.and_time(t)))
            .find(|(day, at)| *at > prev && *at <= now && runs_on(schedule, *day))
            .map(|(_, at)| at)
    };
    let start = last(schedule.start_time.as_deref());
    let stop = last(schedule.stop_time.as_deref());
    // When both were missed, the later one says how it should be now.
    let recent = |at: NaiveDateTime| at > now - CATCH_UP;
    Due {
        start: start.is_some_and(|at| recent(at) && stop.is_none_or(|stop| stop <= at)),
        stop: stop.is_some_and(|at| start.is_none_or(|start| start <= at)),
        late: stop.is_some_and(|at| !recent(at)),
    }
}

/// Next start moment after `now` (for display and OS wake timers), searching two weeks.
pub fn next_start(schedule: &Schedule, now: NaiveDateTime) -> Option<NaiveDateTime> {
    if !schedule.enabled {
        return None;
    }
    let t = schedule.start_time.as_deref().and_then(parse_time)?;
    (0..15)
        .filter_map(|d| now.date().checked_add_signed(Duration::days(d)))
        .filter(|day| runs_on(schedule, *day))
        .map(|day| day.and_time(t))
        .find(|moment| *moment > now)
}

/// The next moment after `after` at which the schedule does something, searching two weeks.
pub fn next_moment(schedule: &Schedule, after: NaiveDateTime) -> Option<NaiveDateTime> {
    let stop = Schedule {
        start_time: schedule.stop_time.clone(),
        ..schedule.clone()
    };
    let moments = [next_start(schedule, after), next_start(&stop, after)];
    moments.into_iter().flatten().min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn sched(start: &str, stop: Option<&str>, days: &[u8]) -> Schedule {
        Schedule {
            enabled: true,
            start_time: Some(start.into()),
            stop_time: stop.map(Into::into),
            days: days.to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn fires_once_on_crossing() {
        let s = sched("02:00", Some("06:00"), &[]);
        assert!(due(&s, dt("2026-10-14 01:59"), dt("2026-10-14 02:00")).start);
        assert!(!due(&s, dt("2026-10-14 02:00"), dt("2026-10-14 02:01")).start);
        assert!(due(&s, dt("2026-10-14 05:59"), dt("2026-10-14 06:00")).stop);
    }

    #[test]
    fn the_next_moment_is_a_start_or_a_stop() {
        let s = sched("02:00", Some("06:00"), &[]);
        let next = |after| next_moment(&s, dt(after));
        assert_eq!(next("2026-10-14 01:00"), Some(dt("2026-10-14 02:00")));
        assert_eq!(next("2026-10-14 02:00"), Some(dt("2026-10-14 06:00")));
        assert_eq!(next("2026-10-14 06:00"), Some(dt("2026-10-15 02:00")));
        // Wednesday; the queue runs on Fridays.
        let friday = sched("02:00", None, &[5]);
        assert_eq!(
            next_moment(&friday, dt("2026-10-14 03:00")),
            Some(dt("2026-10-16 02:00"))
        );
        let off = Schedule {
            enabled: false,
            ..s.clone()
        };
        assert_eq!(next_moment(&off, dt("2026-10-14 01:00")), None);
        assert_eq!(
            next_moment(&Schedule::default(), dt("2026-10-14 01:00")),
            None
        );
    }

    #[test]
    fn respects_weekdays_and_midnight() {
        // 2026-10-14 is a Wednesday (3).
        let s = sched("00:00", None, &[4]);
        assert!(!due(&s, dt("2026-10-13 23:59"), dt("2026-10-14 00:01")).start);
        assert!(due(&s, dt("2026-10-14 23:59"), dt("2026-10-15 00:01")).start);
    }

    #[test]
    fn skips_old_missed_starts_but_catches_recent() {
        let s = sched("02:00", None, &[]);
        assert!(!due(&s, dt("2026-10-14 01:00"), dt("2026-10-14 03:00")).start);
        assert!(due(&s, dt("2026-10-14 01:00"), dt("2026-10-14 02:20")).start);
    }

    #[test]
    fn a_missed_stop_still_stops() {
        let s = sched("02:00", Some("06:00"), &[]);
        let at = |prev, now| due(&s, dt(prev), dt(now));
        let on = |start, stop, late| Due { start, stop, late };
        // Asleep from the evening to the morning: nothing begins hours late, what runs stops.
        assert_eq!(
            at("2026-10-13 22:00", "2026-10-14 09:00"),
            on(false, true, true)
        );
        assert_eq!(
            at("2026-10-14 05:00", "2026-10-14 06:20"),
            on(false, true, false)
        );
        assert_eq!(
            at("2026-10-14 05:00", "2026-10-14 06:31"),
            on(false, true, true)
        );
        // Away for days, and back while it should run.
        assert_eq!(
            at("2026-10-10 05:00", "2026-10-14 02:20"),
            on(true, false, true)
        );
        assert_eq!(
            at("2026-10-10 05:00", "2026-10-14 04:00"),
            on(false, false, true)
        );
        // A short one that is over already doesn't begin after its end.
        let short = sched("02:00", Some("02:10"), &[]);
        let d = due(&short, dt("2026-10-14 01:00"), dt("2026-10-14 02:20"));
        assert_eq!(d, on(false, true, false));
    }

    #[test]
    fn once_and_next_start() {
        let mut s = sched("08:30", None, &[]);
        s.once_date = Some("2026-10-20".into());
        assert_eq!(
            next_start(&s, dt("2026-10-14 09:00")),
            Some(dt("2026-10-20 08:30"))
        );
        assert!(!due(&s, dt("2026-10-14 08:00"), dt("2026-10-14 09:00")).start);
        s.once_date = None;
        assert_eq!(
            next_start(&s, dt("2026-10-14 09:00")),
            Some(dt("2026-10-15 08:30"))
        );
    }
}
