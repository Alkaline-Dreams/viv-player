//! Days and months, counted in days since January 1, 1970, and how the user's
//! system writes them.

pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The first three letters.
pub fn short(name: &str) -> &str {
    &name[..3]
}

/// Months since year 0. Unlike a year and a month, they can be counted with.
pub type Month = i64;

/// 0 is Sunday.
pub fn weekday(day: i64) -> usize {
    (day + 4).rem_euclid(7) as usize
}

pub fn month_of(day: i64) -> Month {
    let (year, month, _) = civil(day);
    year * 12 + month as i64
}

/// The year, and which of [`MONTHS`].
pub fn year_and_month(month: Month) -> (i64, usize) {
    (month.div_euclid(12), month.rem_euclid(12) as usize)
}

pub fn first_day_of(month: Month) -> i64 {
    // From <https://howardhinnant.github.io/date_algorithms.html>. Its years
    // begin in March, so that a leap day comes last.
    let march_based = month - 2;
    let (year, month) = (march_based.div_euclid(12), march_based.rem_euclid(12));
    let (era, year_of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let day_of_year = (153 * month + 2) / 5;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

/// The year, which of [`MONTHS`], and the day of the month from 1.
pub fn civil(day: i64) -> (i64, usize, i64) {
    let shifted = day + 719_468;
    let (era, day_of_era) = (shifted.div_euclid(146_097), shifted.rem_euclid(146_097));
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month = (5 * day_of_year + 2) / 153;
    let (year, month_from_january) = year_and_month((era * 400 + year_of_era) * 12 + month + 2);
    (
        year,
        month_from_january,
        day_of_year - (153 * month + 2) / 5 + 1,
    )
}

/// One of Windows' regional settings that is a single digit.
#[cfg(windows)]
fn regional(setting: u32) -> Option<u32> {
    let mut text = [0_u16; 4];
    let len = unsafe {
        windows::Win32::Globalization::GetLocaleInfoEx(
            windows::core::PCWSTR::null(),
            setting,
            Some(&mut text),
        )
    };
    (len > 0).then(|| char::from_u32(text[0].into())?.to_digit(10))?
}

#[cfg(not(windows))]
fn regional(_: u32) -> Option<u32> {
    None
}

/// The day weeks begin on: 0 is Sunday.
pub fn first_weekday() -> usize {
    const LOCALE_IFIRSTDAYOFWEEK: u32 = 0x100c;
    // There, 0 is Monday.
    regional(LOCALE_IFIRSTDAYOFWEEK).map_or(0, |day| (day as usize + 1) % 7)
}

pub fn has_24_hour_clock() -> bool {
    const LOCALE_ITIME: u32 = 0x23;
    regional(LOCALE_ITIME) == Some(1)
}

/// The time at `hour`, from 0 to 23.
pub fn hour_name(hour: usize, clock_24: bool) -> String {
    if clock_24 {
        return format!("{hour}:00");
    }
    let half = if hour < 12 { "AM" } else { "PM" };
    format!("{} {half}", (hour + 11) % 12 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_dates_agree() {
        assert_eq!(civil(0), (1970, 0, 1));
        assert_eq!((civil(20_809), weekday(20_809)), ((2026, 11, 22), 2));
        assert_eq!(civil(first_day_of(2024 * 12 + 2) - 1), (2024, 1, 29));
        // Every day of a few centuries, one after the other.
        let mut last = civil(first_day_of(1899 * 12));
        for day in first_day_of(1899 * 12) + 1..first_day_of(2101 * 12) {
            let date = civil(day);
            let next_day = (last.0, last.1, last.2 + 1) == date;
            assert!(next_day || (date.2 == 1 && month_of(day - 1) + 1 == month_of(day)));
            assert_eq!(first_day_of(month_of(day)) + date.2 - 1, day);
            last = date;
        }
    }

    #[test]
    fn hours_are_named_for_either_clock() {
        let names = [0, 1, 12, 13].map(|hour| hour_name(hour, false));
        assert_eq!(names, ["12 AM", "1 AM", "12 PM", "1 PM"]);
        assert_eq!(hour_name(18, true), "18:00");
    }
}
