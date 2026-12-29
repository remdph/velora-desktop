//! Days, months and weeks, without a time zone.

/// Days since the first of January of 1970.
pub type Day = i32;

/// From a year, a month from 1 to 12, and a day from 1.
pub fn day(year: i32, month: i32, day: i32) -> Day {
    // Years begin in March, so that the odd day of leap years is the last.
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Year, month and day.
pub fn parts(day: Day) -> (i32, i32, i32) {
    let z = day + 719_468;
    let (era, of_era) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let (d, m) = (of_year - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    (year + era * 400 + (m <= 2) as i32, m, d)
}

/// 0 is Monday.
pub fn weekday(day: Day) -> i32 {
    (day + 3).rem_euclid(7)
}

/// Months since the year 0, to go from one to another by adding.
pub fn month(day: Day) -> i32 {
    let (y, m, _) = parts(day);
    y * 12 + m - 1
}

pub fn first_of(month: i32) -> Day {
    day(month.div_euclid(12), month.rem_euclid(12) + 1, 1)
}

/// The same day of another month, or its last one.
pub fn shifted(from: Day, months: i32) -> Day {
    let (_, _, d) = parts(from);
    let to = month(from) + months;
    (first_of(to) + d - 1).min(first_of(to + 1) - 1)
}

/// The number of a week, as in ISO 8601 when weeks begin on Monday: the first one has most of its days in the year.
pub fn week(day_in_it: Day, first_weekday: i32) -> i32 {
    let start = day_in_it - (weekday(day_in_it) - first_weekday).rem_euclid(7);
    let (year, _, _) = parts(start + 3);
    (start + 3 - day(year, 1, 1)) / 7 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_and_come_back() {
        assert_eq!((day(1970, 1, 1), day(2000, 2, 29), day(2026, 12, 27)), (0, 11_016, 20_814));
        for n in (-800_000..800_000).step_by(37) {
            let (y, m, d) = parts(n);
            assert_eq!(day(y, m, d), n);
        }
        // A Sunday, as the user's computer says.
        assert_eq!(weekday(day(2026, 12, 27)), 6);
    }

    #[test]
    fn months_keep_the_day_when_they_have_it() {
        assert_eq!(parts(shifted(day(2026, 1, 31), 1)), (2026, 2, 28));
        assert_eq!(parts(shifted(day(2028, 1, 31), 1)), (2028, 2, 29));
        assert_eq!(parts(shifted(day(2026, 12, 15), 1)), (2027, 1, 15));
        assert_eq!(parts(shifted(day(2026, 1, 15), -13)), (2024, 12, 15));
    }

    #[test]
    fn weeks_have_the_numbers_of_the_standard() {
        let monday = 0;
        for (y, m, d, expected) in [(2026, 12, 27, 52), (2027, 1, 1, 53), (2027, 1, 4, 1), (2024, 12, 30, 1), (2021, 1, 3, 53)] {
            assert_eq!(week(day(y, m, d), monday), expected, "{y}-{m}-{d}");
        }
    }
}
