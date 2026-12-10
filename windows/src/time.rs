use std::mem::zeroed;
use std::ptr::null;
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};

pub const SECONDS_PER_MINUTE: f64 = 60.0;
pub const SECONDS_PER_HOUR: i64 = 3_600;
pub const SECONDS_PER_DAY: i64 = 86_400;
const UNIX_EPOCH_IN_FILETIME_SECONDS: i64 = 11_644_473_600;
const FILETIME_TICKS_PER_SECOND: i64 = 10_000_000;
const DAYS_PER_ERA: i64 = 146_097;
const YEARS_PER_ERA: i64 = 400;
const CIVIL_EPOCH_SHIFT: i64 = 719_468;
const HIGH_WORD_SHIFT: u32 = 32;

pub trait Calendar {
    fn offset_seconds(&self, at: f64) -> i64;
}

pub struct FixedOffset(pub i64);

impl Calendar for FixedOffset {
    fn offset_seconds(&self, _at: f64) -> i64 {
        self.0
    }
}

pub struct LocalTime;

impl Calendar for LocalTime {
    fn offset_seconds(&self, at: f64) -> i64 {
        local_offset(at).unwrap_or(0)
    }
}

fn local_offset(at: f64) -> Option<i64> {
    let ticks = (at.floor() as i64 + UNIX_EPOCH_IN_FILETIME_SECONDS) * FILETIME_TICKS_PER_SECOND;
    let utc_file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> HIGH_WORD_SHIFT) as u32 };
    let mut utc: SYSTEMTIME = unsafe { zeroed() };
    let mut local: SYSTEMTIME = unsafe { zeroed() };
    let mut local_file: FILETIME = unsafe { zeroed() };
    let converted = unsafe {
        FileTimeToSystemTime(&utc_file, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) != 0
            && SystemTimeToFileTime(&local, &mut local_file) != 0
    };
    if !converted {
        return None;
    }
    let local_ticks = (i64::from(local_file.dwHighDateTime) << HIGH_WORD_SHIFT) | i64::from(local_file.dwLowDateTime);
    Some((local_ticks - ticks) / FILETIME_TICKS_PER_SECOND)
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

pub fn day_number(at: f64, calendar: &dyn Calendar) -> i64 {
    (at.floor() as i64 + calendar.offset_seconds(at)).div_euclid(SECONDS_PER_DAY)
}

pub fn day_key(at: f64, calendar: &dyn Calendar) -> String {
    let (year, month, day) = civil_from_days(day_number(at, calendar));
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn start_of_day(at: f64, calendar: &dyn Calendar) -> f64 {
    let local_midnight = day_number(at, calendar) * SECONDS_PER_DAY;
    let guess = local_midnight - calendar.offset_seconds(at);
    (local_midnight - calendar.offset_seconds(guess as f64)) as f64
}

pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let shifted_year = if month <= 2 { year - 1 } else { year };
    let era = shifted_year.div_euclid(YEARS_PER_ERA);
    let year_of_era = shifted_year - era * YEARS_PER_ERA;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * DAYS_PER_ERA + day_of_era - CIVIL_EPOCH_SHIFT
}

pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + CIVIL_EPOCH_SHIFT;
    let era = shifted.div_euclid(DAYS_PER_ERA);
    let day_of_era = shifted - era * DAYS_PER_ERA;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    let year = year_of_era + era * YEARS_PER_ERA;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

pub fn iso(at: f64) -> String {
    let whole = at.floor() as i64;
    let (year, month, day) = civil_from_days(whole.div_euclid(SECONDS_PER_DAY));
    let second_of_day = whole.rem_euclid(SECONDS_PER_DAY);
    let hour = second_of_day / SECONDS_PER_HOUR;
    let minute = second_of_day % SECONDS_PER_HOUR / SECONDS_PER_MINUTE as i64;
    let second = second_of_day % SECONDS_PER_MINUTE as i64;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}
