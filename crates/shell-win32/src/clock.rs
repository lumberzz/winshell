//! Local wall clock snapshots via `GetLocalTime` and pure formatting helpers.

use shell_state::ClockSnapshot;
use shell_theme::ClockFormat;
use smol_str::SmolStr;

/// Reads the local system time on Windows.
#[cfg(windows)]
pub fn read_clock() -> ClockSnapshot {
    let time = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    ClockSnapshot {
        year: time.wYear,
        month: time.wMonth as u8,
        day: time.wDay as u8,
        hour: time.wHour as u8,
        minute: time.wMinute as u8,
        second: time.wSecond as u8,
        weekday: time.wDayOfWeek as u8,
    }
}

/// Formats a clock snapshot according to a theme `ClockFormat` (pure; all platforms).
pub fn format_clock(clock: &ClockSnapshot, format: ClockFormat) -> SmolStr {
    match format {
        ClockFormat::Hm24 => SmolStr::new(format!("{:02}:{:02}", clock.hour, clock.minute)),
        ClockFormat::Hms24 => SmolStr::new(format!(
            "{:02}:{:02}:{:02}",
            clock.hour, clock.minute, clock.second
        )),
        ClockFormat::DateHm24 => SmolStr::new(format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            clock.year, clock.month, clock.day, clock.hour, clock.minute
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ClockSnapshot {
        ClockSnapshot {
            year: 2026,
            month: 12,
            day: 23,
            hour: 19,
            minute: 5,
            second: 9,
            weekday: 3,
        }
    }

    #[test]
    fn formats_match_contract() {
        let clock = sample();
        assert_eq!(format_clock(&clock, ClockFormat::Hm24), "19:05");
        assert_eq!(format_clock(&clock, ClockFormat::Hms24), "19:05:09");
        assert_eq!(
            format_clock(&clock, ClockFormat::DateHm24),
            "2026-12-23 19:05"
        );
    }
}
