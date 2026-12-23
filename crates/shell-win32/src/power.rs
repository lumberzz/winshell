//! Battery / AC power state via `GetSystemPowerStatus`.

use shell_state::BatteryState;

/// Pure conversion from `SYSTEM_POWER_STATUS` fields to [`BatteryState`].
///
/// `battery_flag & 0x80` (`128`) means "no system battery"; `battery_life_percent == 255`
/// means unknown. `charging` corresponds to the `0x08` flag bit.
pub fn battery_state_from_raw(
    ac_online: bool,
    battery_flag: u8,
    battery_life_percent: u8,
    charging: bool,
) -> BatteryState {
    let present = battery_flag != 128;
    let percent = if !present || battery_life_percent == 255 {
        None
    } else {
        Some(battery_life_percent.min(100))
    };
    BatteryState {
        present,
        percent,
        charging: present && charging,
        ac_online,
    }
}

/// Reads the current power state on Windows.
#[cfg(windows)]
pub fn read_battery_state() -> BatteryState {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return BatteryState::default();
    }
    let charging = (status.BatteryFlag & 8) != 0;
    battery_state_from_raw(
        status.ACLineStatus == 1,
        status.BatteryFlag,
        status.BatteryLifePercent,
        charging,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_battery_flag_yields_not_present() {
        let state = battery_state_from_raw(true, 128, 255, false);
        assert!(!state.present);
        assert_eq!(state.percent, None);
        assert!(!state.charging);
        assert!(state.ac_online);
    }

    #[test]
    fn unknown_percent_is_none_and_charging_uses_flag() {
        let state = battery_state_from_raw(false, 8, 255, true);
        assert!(state.present);
        assert_eq!(state.percent, None);
        assert!(state.charging);
        assert!(!state.ac_online);
    }

    #[test]
    fn battery_percent_is_clamped() {
        let state = battery_state_from_raw(false, 1, 200, false);
        assert!(state.present);
        assert_eq!(state.percent, Some(100));
        let state = battery_state_from_raw(true, 2, 87, false);
        assert_eq!(state.percent, Some(87));
        assert!(state.ac_online);
    }
}
