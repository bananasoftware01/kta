//! Date ranges: what a tab shows, what a read asks the portal for, and what the
//! local store remembers having read.
//!
//! The portal accepts any `from..to` day range, so the unit is a range, not a
//! month. Coverage is kept per day, which is the only thing that answers "do I
//! have 05/03/2025?" exactly, for a single day, a month or a quarter alike.

use chrono::{Datelike, Months, NaiveDate, NaiveDateTime};

/// An inclusive range of days.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DateRange {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

impl DateRange {
    /// Builds a range, swapping the ends when they are given backwards so a
    /// caller can never create an empty range by accident.
    pub fn new(from: NaiveDate, to: NaiveDate) -> Self {
        if from <= to {
            Self { from, to }
        } else {
            Self { from: to, to: from }
        }
    }

    /// Days the range covers, both ends included.
    pub fn days(&self) -> u32 {
        (self.to - self.from).num_days().max(0) as u32 + 1
    }

    pub fn contains(&self, day: NaiveDate) -> bool {
        self.from <= day && day <= self.to
    }

    /// The part of this range up to `day`; `None` when it starts later.
    pub fn clip_to(&self, day: NaiveDate) -> Option<Self> {
        (self.from <= day).then(|| Self::new(self.from, self.to.min(day)))
    }

    pub fn shift_days(&self, days: i64) -> Self {
        let offset = chrono::Duration::days(days);
        Self {
            from: self.from + offset,
            to: self.to + offset,
        }
    }

    /// One chunk per calendar month, so a long range can be read with visible
    /// progress and without one huge portal query.
    pub fn chunks_by_month(&self) -> Vec<Self> {
        let mut chunks = Vec::new();
        let mut start = self.from;
        while start <= self.to {
            let end = month_end(start).min(self.to);
            chunks.push(Self::new(start, end));
            start = end.succ_opt().unwrap_or(end);
            if start == end {
                break;
            }
        }
        chunks
    }

    pub fn label(&self) -> String {
        if self.from == self.to {
            self.from.format("%d/%m/%Y").to_string()
        } else if self.from.year() == self.to.year() {
            format!(
                "{} – {}",
                self.from.format("%d/%m"),
                self.to.format("%d/%m/%Y")
            )
        } else {
            format!(
                "{} – {}",
                self.from.format("%d/%m/%Y"),
                self.to.format("%d/%m/%Y")
            )
        }
    }
}

/// First day of `date`'s month.
pub fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

/// Last day of `date`'s month.
pub fn month_end(date: NaiveDate) -> NaiveDate {
    shift_months(month_start(date), 1)
        .pred_opt()
        .unwrap_or_else(|| month_start(date))
}

/// Moves a date by whole months, clamped to the first day.
pub fn shift_months(date: NaiveDate, months: i32) -> NaiveDate {
    let start = month_start(date);
    if months >= 0 {
        start
            .checked_add_months(Months::new(months as u32))
            .unwrap_or(start)
    } else {
        start
            .checked_sub_months(Months::new(months.unsigned_abs()))
            .unwrap_or(start)
    }
}

/// What a tab asks for: a month, a quarter, a year, or days the user picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeriodKind {
    Month,
    Quarter,
    Year,
    Custom,
}

impl PeriodKind {
    pub const ALL: [Self; 4] = [Self::Month, Self::Quarter, Self::Year, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Month => "Tháng",
            Self::Quarter => "Quý",
            Self::Year => "Năm",
            Self::Custom => "Tùy chọn",
        }
    }
}

/// A kind of period plus the range it currently covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub kind: PeriodKind,
    pub range: DateRange,
}

impl Period {
    /// The period of `kind` that contains `today`.
    pub fn of(kind: PeriodKind, today: NaiveDate) -> Self {
        let range = match kind {
            PeriodKind::Month => DateRange::new(month_start(today), month_end(today)),
            PeriodKind::Quarter => {
                let first = quarter_start(today);
                DateRange::new(first, month_end(shift_months(first, 2)))
            }
            PeriodKind::Year => DateRange::new(
                NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today),
                NaiveDate::from_ymd_opt(today.year(), 12, 31).unwrap_or(today),
            ),
            PeriodKind::Custom => DateRange::new(today, today),
        };
        Self { kind, range }
    }

    /// The current month, which is what an invoice tab opens on.
    pub fn current(today: NaiveDate) -> Self {
        Self::of(PeriodKind::Month, today)
    }

    /// Moves the period one unit back (`-1`) or forward (`1`). A custom range
    /// moves by its own length, so stepping never changes what it spans.
    pub fn step(&self, units: i32) -> Self {
        let from = match self.kind {
            PeriodKind::Month => shift_months(self.range.from, units),
            PeriodKind::Quarter => shift_months(self.range.from, 3 * units),
            PeriodKind::Year => shift_months(self.range.from, 12 * units),
            PeriodKind::Custom => {
                return Self {
                    kind: self.kind,
                    range: self
                        .range
                        .shift_days(self.range.days() as i64 * units as i64),
                };
            }
        };
        let to = match self.kind {
            PeriodKind::Quarter => month_end(shift_months(from, 2)),
            PeriodKind::Year => month_end(shift_months(from, 11)),
            _ => month_end(from),
        };
        Self {
            kind: self.kind,
            range: DateRange::new(from, to),
        }
    }

    pub fn label(&self) -> String {
        match self.kind {
            PeriodKind::Month => format!(
                "Tháng {:02}/{}",
                self.range.from.month(),
                self.range.from.year()
            ),
            PeriodKind::Quarter => format!(
                "Quý {}/{}",
                (self.range.from.month() - 1) / 3 + 1,
                self.range.from.year()
            ),
            PeriodKind::Year => format!("Năm {}", self.range.from.year()),
            PeriodKind::Custom => self.range.label(),
        }
    }
}

fn quarter_start(date: NaiveDate) -> NaiveDate {
    let month = (date.month() - 1) / 3 * 3 + 1;
    NaiveDate::from_ymd_opt(date.year(), month, 1).unwrap_or(date)
}

/// How much of a range the local store has read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RangeCoverage {
    /// Days inside the range that were read.
    pub covered: usize,
    /// Days the range spans.
    pub days: usize,
    /// When the newest of those days was read.
    pub last_at: Option<NaiveDateTime>,
}

impl RangeCoverage {
    pub fn is_complete(&self) -> bool {
        self.days > 0 && self.covered == self.days
    }

    pub fn is_empty(&self) -> bool {
        self.covered == 0
    }

    /// Days still missing, for the header line.
    pub fn missing(&self) -> usize {
        self.days.saturating_sub(self.covered)
    }

    /// `2025-03`-style key for a day, and back.
    pub fn day_key(day: NaiveDate) -> String {
        day.format("%Y-%m-%d").to_string()
    }

    pub fn parse_day(key: &str) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(key, "%Y-%m-%d").ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
    }

    #[test]
    fn a_range_can_be_given_backwards() {
        let range = DateRange::new(date(2025, 3, 20), date(2025, 3, 5));
        assert_eq!(range.from, date(2025, 3, 5));
        assert_eq!(range.to, date(2025, 3, 20));
        assert_eq!(range.days(), 16);
        assert_eq!(DateRange::new(date(2025, 3, 5), date(2025, 3, 5)).days(), 1);
    }

    #[test]
    fn a_range_can_be_cut_at_today() {
        let range = DateRange::new(date(2025, 3, 1), date(2025, 3, 31));
        assert_eq!(
            range.clip_to(date(2025, 3, 10)),
            Some(DateRange::new(date(2025, 3, 1), date(2025, 3, 10)))
        );
        assert_eq!(range.clip_to(date(2025, 2, 28)), None);
    }

    #[test]
    fn a_long_range_splits_per_month_and_keeps_its_ends() {
        let range = DateRange::new(date(2025, 1, 20), date(2025, 4, 5));
        let chunks = range.chunks_by_month();
        assert_eq!(chunks.len(), 4);
        assert_eq!(
            chunks[0],
            DateRange::new(date(2025, 1, 20), date(2025, 1, 31))
        );
        assert_eq!(
            chunks[2],
            DateRange::new(date(2025, 3, 1), date(2025, 3, 31))
        );
        assert_eq!(
            chunks[3],
            DateRange::new(date(2025, 4, 1), date(2025, 4, 5))
        );
        assert_eq!(
            chunks.iter().map(DateRange::days).sum::<u32>(),
            range.days()
        );

        // A single day is one chunk, so "just this day" costs one portal query.
        let day = DateRange::new(date(2025, 3, 5), date(2025, 3, 5));
        assert_eq!(day.chunks_by_month(), vec![day]);
    }

    #[test]
    fn a_month_period_steps_across_years() {
        let january = Period::of(PeriodKind::Month, date(2025, 1, 15));
        assert_eq!(january.label(), "Tháng 01/2025");
        assert_eq!(
            january.step(-1).range,
            DateRange::new(date(2024, 12, 1), date(2024, 12, 31))
        );
        assert_eq!(january.step(1).label(), "Tháng 02/2025");
    }

    #[test]
    fn a_quarter_period_covers_three_months_and_steps_by_three() {
        let quarter = Period::of(PeriodKind::Quarter, date(2025, 5, 20));
        assert_eq!(quarter.label(), "Quý 2/2025");
        assert_eq!(
            quarter.range,
            DateRange::new(date(2025, 4, 1), date(2025, 6, 30))
        );
        assert_eq!(quarter.step(-1).label(), "Quý 1/2025");
        assert_eq!(quarter.step(1).label(), "Quý 3/2025");
        assert_eq!(quarter.step(-1).range.from, date(2025, 1, 1));
    }

    #[test]
    fn a_year_period_covers_the_whole_year() {
        let year = Period::of(PeriodKind::Year, date(2024, 6, 1));
        assert_eq!(
            year.range,
            DateRange::new(date(2024, 1, 1), date(2024, 12, 31))
        );
        assert_eq!(year.label(), "Năm 2024");
        assert_eq!(year.step(1).label(), "Năm 2025");
    }

    #[test]
    fn a_custom_range_steps_by_its_own_length() {
        let custom = Period {
            kind: PeriodKind::Custom,
            range: DateRange::new(date(2025, 3, 5), date(2025, 3, 7)),
        };
        assert_eq!(custom.label(), "05/03 – 07/03/2025");
        assert_eq!(
            custom.step(-1).range,
            DateRange::new(date(2025, 3, 2), date(2025, 3, 4))
        );
        assert_eq!(
            custom.step(1).range,
            DateRange::new(date(2025, 3, 8), date(2025, 3, 10))
        );
    }

    #[test]
    fn coverage_tells_complete_partial_and_empty_apart() {
        let complete = RangeCoverage {
            covered: 31,
            days: 31,
            last_at: None,
        };
        assert!(complete.is_complete());
        assert_eq!(complete.missing(), 0);

        let partial = RangeCoverage {
            covered: 4,
            days: 31,
            last_at: None,
        };
        assert!(!partial.is_complete());
        assert!(!partial.is_empty());
        assert_eq!(partial.missing(), 27);

        assert!(RangeCoverage::default().is_empty());
        assert!(!RangeCoverage::default().is_complete());
    }

    #[test]
    fn days_round_trip_through_their_stored_key() {
        let day = date(2025, 3, 5);
        assert_eq!(RangeCoverage::day_key(day), "2025-03-05");
        assert_eq!(RangeCoverage::parse_day("2025-03-05"), Some(day));
        assert_eq!(RangeCoverage::parse_day("nope"), None);
    }
}
