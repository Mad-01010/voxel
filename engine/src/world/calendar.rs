//! The calendar: the date and time of day (TFC's `Calendar` and `ICalendar`), for
//! whatever changes with them: the sun and sky, leaf colours (in the shader), and
//! which stage of its life a plant is in.
//!
//! As in TFC, time is counted in calendar ticks: 1000 to an hour, 24 000 to a day, 0
//! being midnight on January 1 of the year 1000. A month is 8 days and a year 12
//! months, so 96 days. A new game starts at 06:00 on June 1, 1000 (TFC's
//! `defaultCalendarStartDay`, 40), and a day lasts 24 real minutes (its
//! `defaultCalendarDayLength`): an in-game hour is a real minute.
//!
//! TFC turns game ticks into calendar ticks at a fractional rate with a float carried
//! over; here the rate is a fraction kept exactly, so the clock never drifts.
//!
//! Pure arithmetic: no game state, no rendering. Must not depend on the platform; the
//! game says how many steps it runs a second.

use crate::world::daylight::TimeOfDay;
use serde::{Deserialize, Serialize};

/// Calendar ticks in an hour (TFC's `CALENDAR_TICKS_IN_HOUR`).
pub const TICKS_IN_HOUR: u64 = 1000;

/// Hours in a day.
pub const HOURS_IN_DAY: u64 = 24;

/// Calendar ticks in a day (TFC's `CALENDAR_TICKS_IN_DAY`).
pub const TICKS_IN_DAY: u64 = TICKS_IN_HOUR * HOURS_IN_DAY;

/// Months in a year.
pub const MONTHS_IN_YEAR: u64 = 12;

/// Days in a month in a new game (TFC's `Calendar.DEFAULT_MONTH_LENGTH`).
pub const DEFAULT_MONTH_LENGTH: u64 = 8;

/// The day a new game starts on, counted from January 1, 1000: June 1 (TFC's
/// `defaultCalendarStartDay`, 5 months of 8 days).
pub const START_DAY: u64 = 5 * DEFAULT_MONTH_LENGTH;

/// The hour a new game starts at: 06:00, as TFC's `resetToDefault` sets it.
pub const START_HOUR: u64 = 6;

/// How long a day lasts, in real minutes (TFC's `defaultCalendarDayLength`).
pub const DAY_LENGTH_MINUTES: u64 = 24;

/// The year the calendar counts from.
pub const FIRST_YEAR: u64 = 1000;

/// A month, in order (TFC's `Month`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Month {
    January,
    February,
    March,
    April,
    May,
    June,
    July,
    August,
    September,
    October,
    November,
    December,
}

impl Month {
    /// Every month, in order: the index is `month as usize`.
    pub const ALL: [Month; 12] = [
        Month::January,
        Month::February,
        Month::March,
        Month::April,
        Month::May,
        Month::June,
        Month::July,
        Month::August,
        Month::September,
        Month::October,
        Month::November,
        Month::December,
    ];

    /// Its English name.
    pub fn name(self) -> &'static str {
        match self {
            Month::January => "January",
            Month::February => "February",
            Month::March => "March",
            Month::April => "April",
            Month::May => "May",
            Month::June => "June",
            Month::July => "July",
            Month::August => "August",
            Month::September => "September",
            Month::October => "October",
            Month::November => "November",
            Month::December => "December",
        }
    }

    /// Its season in the northern hemisphere (TFC's `Month.getSeason`): spring from
    /// March, summer from June, autumn from September, winter from December.
    pub fn season(self) -> Season {
        use Month::*;
        match self {
            March | April | May => Season::Spring,
            June | July | August => Season::Summer,
            September | October | November => Season::Autumn,
            December | January | February => Season::Winter,
        }
    }
}

/// A season (TFC's `Season`; its `FALL` is autumn here).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    /// Its English name, lower case.
    pub fn name(self) -> &'static str {
        match self {
            Season::Spring => "spring",
            Season::Summer => "summer",
            Season::Autumn => "autumn",
            Season::Winter => "winter",
        }
    }
}

/// A moment, read off the calendar: what the debug screen shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Date {
    /// The year, from 1000.
    pub year: u64,
    /// The month.
    pub month: Month,
    /// The day of the month, from 1.
    pub day: u64,
    /// The hour, 0 to 23.
    pub hour: u64,
    /// The minute, 0 to 59.
    pub minute: u64,
    /// How far through the year it is, 0 to 1 (0 is the start of January).
    pub fraction_of_year: f32,
}

/// The game's calendar: the date and time, moved on a step at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calendar {
    /// Calendar ticks since midnight on January 1, 1000.
    ticks: u64,
    /// The part of a calendar tick carried over, in units of `1 / steps_per_day`.
    carried: u64,
    /// Days in a month.
    days_in_month: u64,
    /// Game steps in a calendar day: the clock gains [`TICKS_IN_DAY`] calendar ticks
    /// over this many steps.
    steps_per_day: u64,
}

impl Calendar {
    /// A new game's calendar: 06:00 on June 1, 1000, with TFC's 8-day months and
    /// 24-minute days.
    ///
    /// * `steps_per_second`: How many steps the game runs a second (each [`Self::step`]
    ///   is one).
    pub fn new(steps_per_second: u64) -> Calendar {
        Calendar {
            ticks: START_DAY * TICKS_IN_DAY + START_HOUR * TICKS_IN_HOUR,
            carried: 0,
            days_in_month: DEFAULT_MONTH_LENGTH,
            steps_per_day: DAY_LENGTH_MINUTES * 60 * steps_per_second,
        }
    }

    /// A calendar at a moment, for tests: TFC's months and days, at 60 steps a second.
    ///
    /// * `ticks`: Calendar ticks since midnight on January 1, 1000.
    #[cfg(test)]
    pub fn at(ticks: u64) -> Calendar {
        Calendar {
            ticks,
            ..Calendar::new(60)
        }
    }

    /// Moves the clock on by some game steps (TFC's `advanceCalendarTick`, a step at a
    /// time).
    ///
    /// * `steps`: How many game steps have passed.
    pub fn step(&mut self, steps: u64) {
        let gained = self.carried + steps * TICKS_IN_DAY;
        self.ticks += gained / self.steps_per_day;
        self.carried = gained % self.steps_per_day;
    }

    /// Skips the calendar forward a number of whole days, keeping the time of day
    /// (TFC's `skipForwardBy`, as `/time add` uses it).
    ///
    /// * `days`: How many days to skip.
    pub fn skip_days(&mut self, days: u64) {
        self.ticks += days * TICKS_IN_DAY;
    }

    /// Days in a month.
    pub fn days_in_month(&self) -> u64 {
        self.days_in_month
    }

    /// Calendar ticks since midnight on January 1, 1000.
    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Calendar ticks in a year: 12 months of `days_in_month` days.
    fn ticks_in_year(&self) -> u64 {
        MONTHS_IN_YEAR * self.days_in_month * TICKS_IN_DAY
    }

    /// Whole days since January 1, 1000 (TFC's `getTotalCalendarDays`).
    pub fn total_days(&self) -> u64 {
        self.ticks / TICKS_IN_DAY
    }

    /// How far through the day it is, 0 (midnight) up to 1.
    pub fn fraction_of_day(&self) -> f32 {
        (self.ticks % TICKS_IN_DAY) as f32 / TICKS_IN_DAY as f32
    }

    /// How far through the year it is, 0 (the start of January) up to 1 (TFC's
    /// `getCalendarFractionOfYear`).
    pub fn fraction_of_year(&self) -> f32 {
        (self.ticks % self.ticks_in_year()) as f32 / self.ticks_in_year() as f32
    }

    /// How warm the time of year is in the northern hemisphere, from -1 at the start of January
    /// to 1 at the start of July (TFC's `Month.getTemperatureModifier`, blended from each month
    /// to the next). In the south it's the other way round.
    pub fn warmth_of_year(&self) -> f32 {
        const WARMTH: [f32; 12] = [
            -1.0, -0.866, -0.5, 0.0, 0.5, 0.866, 1.0, 0.866, 0.5, 0.0, -0.5, -0.866,
        ];
        let ticks_in_month = self.days_in_month * TICKS_IN_DAY;
        let through = (self.ticks % ticks_in_month) as f32 / ticks_in_month as f32;
        let month = self.month() as usize;
        let (this, next) = (WARMTH[month], WARMTH[(month + 1) % 12]);
        this + through * (next - this)
    }

    /// How far through the year the start of today was, 0 to 1: the time of year plants
    /// are drawn at, so they move on a day at a time (see
    /// [`crate::world::World::set_plant_season`]).
    pub fn plant_season(&self) -> f32 {
        let today = self.total_days() * TICKS_IN_DAY;
        (today % self.ticks_in_year()) as f32 / self.ticks_in_year() as f32
    }

    /// The time of day, for the sun and sky.
    pub fn time_of_day(&self) -> TimeOfDay {
        TimeOfDay::from_ticks((self.ticks % TICKS_IN_DAY) as u32)
    }

    /// The month (TFC's `getMonthOfYear`).
    pub fn month(&self) -> Month {
        let month = self.ticks / (self.days_in_month * TICKS_IN_DAY) % MONTHS_IN_YEAR;
        Month::ALL[month as usize]
    }

    /// The date and time.
    pub fn date(&self) -> Date {
        let in_hour = self.ticks % TICKS_IN_HOUR;
        Date {
            year: FIRST_YEAR + self.ticks / self.ticks_in_year(),
            month: self.month(),
            day: 1 + self.total_days() % self.days_in_month,
            hour: self.ticks / TICKS_IN_HOUR % HOURS_IN_DAY,
            // TFC's `getMinuteOfHour`: a minute isn't a whole number of ticks.
            minute: 60 * in_hour / TICKS_IN_HOUR,
            fraction_of_year: self.fraction_of_year(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: u64 = 60;

    #[test]
    fn a_new_game_starts_at_six_on_the_first_of_june_1000() {
        let date = Calendar::new(STEPS).date();
        assert_eq!(
            (date.year, date.month, date.day, date.hour, date.minute),
            (1000, Month::June, 1, 6, 0)
        );
        assert_eq!(date.month.season(), Season::Summer);
        assert!((date.fraction_of_year - (5.0 * 8.0 + 0.25) / 96.0).abs() < 1e-6);
    }

    #[test]
    fn an_hour_lasts_a_real_minute() {
        let mut calendar = Calendar::new(STEPS);
        calendar.step(60 * STEPS);
        assert_eq!(calendar.date().hour, 7);
        assert_eq!(calendar.date().minute, 0);
        // A second is 1000 / 60 ticks: the fraction is carried, never lost.
        let mut by_steps = Calendar::new(STEPS);
        for _ in 0..60 * STEPS {
            by_steps.step(1);
        }
        assert_eq!(by_steps, calendar);
    }

    #[test]
    fn a_day_lasts_twenty_four_real_minutes_and_a_year_ninety_six_days() {
        let mut calendar = Calendar::new(STEPS);
        let start = calendar.ticks();
        calendar.step(24 * 60 * STEPS);
        assert_eq!(calendar.ticks() - start, TICKS_IN_DAY);
        assert_eq!(calendar.date().day, 2);
        calendar.step(95 * 24 * 60 * STEPS);
        let date = calendar.date();
        assert_eq!((date.year, date.month, date.day), (1001, Month::June, 1));
    }

    #[test]
    fn months_are_eight_days_and_the_year_turns_after_december() {
        let mut calendar = Calendar::new(STEPS);
        // Seven days on: still June, the 8th.
        calendar.step(7 * 24 * 60 * STEPS);
        assert_eq!((calendar.month(), calendar.date().day), (Month::June, 8));
        calendar.step(24 * 60 * STEPS);
        assert_eq!((calendar.month(), calendar.date().day), (Month::July, 1));
        // To a step before midnight at the end of December: 6 more months, less the
        // 6 hours since midnight, less a step.
        calendar.step(6 * 8 * 24 * 60 * STEPS - 6 * 60 * STEPS - 1);
        assert_eq!(calendar.month(), Month::December);
        assert_eq!(calendar.date().year, 1000);
        calendar.step(1);
        assert_eq!(
            (calendar.month(), calendar.date().year),
            (Month::January, 1001)
        );
    }

    #[test]
    fn minutes_are_whole_minutes_rounded_down() {
        let mut calendar = Calendar::new(STEPS);
        // Half a real second is half an in-game minute.
        calendar.step(STEPS / 2);
        assert_eq!(calendar.date().minute, 0);
        // A real second is 16 whole ticks (16 2/3), 0.96 of a minute: still 0, as in
        // TFC, which works the minute out from whole ticks.
        calendar.step(STEPS / 2);
        assert_eq!(calendar.date().minute, 0);
        calendar.step(STEPS);
        assert_eq!(calendar.date().minute, 1);
        calendar.step(57 * STEPS + STEPS / 2);
        assert_eq!((calendar.date().hour, calendar.date().minute), (6, 59));
    }

    #[test]
    fn the_time_of_day_comes_from_the_calendar() {
        let calendar = Calendar::new(STEPS);
        assert!((calendar.fraction_of_day() - 0.25).abs() < 1e-6, "06:00");
        assert!((calendar.time_of_day().fraction() - 0.25).abs() < 1e-6);
    }

    #[test]
    fn skipping_a_month_keeps_the_time_of_day() {
        let mut calendar = Calendar::new(STEPS);
        calendar.skip_days(calendar.days_in_month());
        let date = calendar.date();
        assert_eq!((date.month, date.day, date.hour), (Month::July, 1, 6));
    }

    #[test]
    fn plants_move_on_a_day_at_a_time() {
        let mut calendar = Calendar::new(STEPS);
        let morning = calendar.plant_season();
        assert!((morning - 40.0 / 96.0).abs() < 1e-6, "the start of June 1");
        calendar.step(17 * 60 * STEPS); // 23:00
        assert_eq!(calendar.plant_season(), morning);
        calendar.step(60 * STEPS); // midnight
        assert!((calendar.plant_season() - 41.0 / 96.0).abs() < 1e-6);
    }

    #[test]
    fn the_seasons_follow_tfcs_months() {
        let seasons: Vec<_> = Month::ALL.iter().map(|m| m.season()).collect();
        use Season::*;
        assert_eq!(
            seasons,
            [
                Winter, Winter, Spring, Spring, Spring, Summer, Summer, Summer, Autumn, Autumn,
                Autumn, Winter
            ]
        );
        for (i, month) in Month::ALL.iter().enumerate() {
            assert_eq!(*month as usize, i);
        }
    }
}
