//! Wall-clock time for showing a moment of the past: the offset of local time and the civil date of an instant.

/// Seconds east of UTC that local time is at `unix_seconds`. Zero when the system does not say.
#[cfg(unix)]
pub fn local_offset_seconds(unix_seconds: i64) -> i32 {
    let time = unix_seconds as libc::time_t;
    let mut broken = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: `time` and `broken` are live for the call, and `localtime_r` writes only into `broken`.
    let filled = unsafe { libc::localtime_r(&time, broken.as_mut_ptr()) };
    if filled.is_null() {
        return 0;
    }
    // SAFETY: a non-null return means `localtime_r` filled `broken`.
    let broken = unsafe { broken.assume_init() };
    i32::try_from(broken.tm_gmtoff).unwrap_or(0)
}

/// Seconds east of UTC that local time is now; Windows is asked for the offset in force, not for the one at
/// `unix_seconds`, so a moment on the other side of a clock change is shown an hour off.
#[cfg(windows)]
pub fn local_offset_seconds(_unix_seconds: i64) -> i32 {
    use windows_sys::Win32::System::Time::{
        GetTimeZoneInformation, TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION,
    };
    /// `TIME_ZONE_ID_DAYLIGHT`: daylight saving time is in force.
    const DAYLIGHT: u32 = 2;
    let mut zone = std::mem::MaybeUninit::<TIME_ZONE_INFORMATION>::zeroed();
    // SAFETY: `zone` is live for the call and large enough for what the function writes.
    let kind = unsafe { GetTimeZoneInformation(zone.as_mut_ptr()) };
    if kind == TIME_ZONE_ID_INVALID {
        return 0;
    }
    // SAFETY: the call succeeded, so it filled `zone`.
    let zone = unsafe { zone.assume_init() };
    let minutes = zone.Bias
        + if kind == DAYLIGHT {
            zone.DaylightBias
        } else {
            zone.StandardBias
        };
    minutes.saturating_mul(-60)
}

#[cfg(not(any(unix, windows)))]
pub fn local_offset_seconds(_unix_seconds: i64) -> i32 {
    0
}

/// A moment as a calendar shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: u64,
    pub month: u64,
    pub day: u64,
    pub hour: u64,
    pub minute: u64,
    pub second: u64,
}

/// The calendar date and time of `unix_millis`, `offset_seconds` east of UTC.
pub fn civil(unix_millis: u64, offset_seconds: i32) -> Civil {
    let seconds = (unix_millis / 1000).saturating_add_signed(i64::from(offset_seconds));
    let (year, month, day) = super::log::date_of(seconds / 86_400);
    let of_day = seconds % 86_400;
    Civil {
        year,
        month,
        day,
        hour: of_day / 3600,
        minute: of_day / 60 % 60,
        second: of_day % 60,
    }
}

/// The calendar date and time of `unix_millis` where this machine is.
pub fn local(unix_millis: u64) -> Civil {
    civil(
        unix_millis,
        local_offset_seconds((unix_millis / 1000) as i64),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_instant_is_a_date_and_a_time_east_or_west_of_utc() {
        let noon = 1_797_854_400_000; // 2026-12-21 12:00:00 UTC
        assert_eq!(
            civil(noon, 0),
            Civil {
                year: 2026,
                month: 12,
                day: 21,
                hour: 12,
                minute: 0,
                second: 0
            }
        );
        let east = civil(noon + 59_000, 13 * 3600 + 1800);
        assert_eq!(
            (east.day, east.hour, east.minute, east.second),
            (22, 1, 30, 59)
        );
        let west = civil(noon, -13 * 3600);
        assert_eq!((west.day, west.hour), (20, 23));
        // Whatever the zone of the machine that runs this, its offset is one a zone can have.
        assert!(local_offset_seconds(noon as i64 / 1000).abs() <= 14 * 3600);
    }
}
