//! Pure-Rust tests for taskbar eligibility rules and OS capability detection.

use shell_state::WindowKey;
use shell_win32::os_version::OsCapabilities;
use shell_win32::window_filter::{RawWindowProps, identity_matches, is_taskbar_eligible};

fn normal_window() -> RawWindowProps {
    RawWindowProps {
        is_visible: true,
        is_cloaked: false,
        has_toolwindow: false,
        has_appwindow: false,
        has_owner: false,
        has_title: true,
        is_shell_window: false,
        is_self_process: false,
    }
}

#[test]
fn normal_visible_window_is_accepted() {
    assert!(is_taskbar_eligible(&normal_window()));
}

#[test]
fn cloaked_uwp_window_is_rejected() {
    let props = RawWindowProps {
        is_cloaked: true,
        ..normal_window()
    };
    assert!(!is_taskbar_eligible(&props));
}

#[test]
fn toolwindow_without_appwindow_is_rejected() {
    let props = RawWindowProps {
        has_toolwindow: true,
        has_appwindow: false,
        ..normal_window()
    };
    assert!(!is_taskbar_eligible(&props));
}

#[test]
fn toolwindow_with_appwindow_is_accepted() {
    let props = RawWindowProps {
        has_toolwindow: true,
        has_appwindow: true,
        ..normal_window()
    };
    assert!(is_taskbar_eligible(&props));
}

#[test]
fn owned_dialog_is_rejected() {
    let props = RawWindowProps {
        has_owner: true,
        ..normal_window()
    };
    assert!(!is_taskbar_eligible(&props));
}

#[test]
fn self_process_window_is_rejected() {
    let props = RawWindowProps {
        is_self_process: true,
        ..normal_window()
    };
    assert!(!is_taskbar_eligible(&props));
}

#[test]
fn invisible_untitled_and_shell_windows_are_rejected() {
    assert!(!is_taskbar_eligible(&RawWindowProps {
        is_visible: false,
        ..normal_window()
    }));
    assert!(!is_taskbar_eligible(&RawWindowProps {
        has_title: false,
        ..normal_window()
    }));
    assert!(!is_taskbar_eligible(&RawWindowProps {
        is_shell_window: true,
        ..normal_window()
    }));
}

#[test]
fn os_capabilities_windows_10_22h2_has_no_system_backdrop() {
    let caps = OsCapabilities::from_build(19045);
    assert_eq!(caps.build, 19045);
    assert!(!caps.supports_system_backdrop);
    assert!(!caps.is_windows_11());
    assert!(caps.is_windows_10_22h2());
}

#[test]
fn os_capabilities_windows_11_builds_support_system_backdrop() {
    for build in [22621, 22631, 26100, 26200, 26300] {
        let caps = OsCapabilities::from_build(build);
        assert_eq!(caps.build, build);
        assert!(
            caps.supports_system_backdrop,
            "build {build} should support DWMWA_SYSTEMBACKDROP_TYPE"
        );
        assert!(caps.is_windows_11());
        assert!(!caps.is_windows_10_22h2());
    }
    // The build right before 22H2 does not support the attribute.
    assert!(!OsCapabilities::from_build(22620).supports_system_backdrop);
}

#[test]
fn identity_matches_requires_pid_and_creation_time() {
    let key = WindowKey::new(shell_state::WindowHandle(7), 123, 456);
    assert!(identity_matches(&key, 123, 456));
    assert!(!identity_matches(&key, 124, 456));
    assert!(!identity_matches(&key, 123, 457));
}

#[cfg(windows)]
#[test]
fn detect_returns_plausible_build_on_windows() {
    let caps = shell_win32::os_version::detect();
    assert!(
        caps.build >= 19045,
        "unexpected Windows build {}",
        caps.build
    );
    assert_eq!(caps.supports_system_backdrop, caps.build >= 22621);
}
