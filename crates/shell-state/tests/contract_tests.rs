//! Contract tests for `shell-state`: JSON schemas, IDs, config defaults, and bounded channels.

use crossbeam_channel::TrySendError;
use serde_json::json;
use shell_state::channels::{
    CMD_QUEUE_CAP, DIAG_CAP, ICON_REQ_CAP, ICON_RES_CAP, SEARCH_REQ_CAP, SEARCH_RES_CAP,
    THEME_RES_CAP, create_channels,
};
use shell_state::command::ShellCommand;
use shell_state::config::{
    CONFIG_SCHEMA_VERSION, DEFAULT_ICON_CACHE_CAPACITY, DEFAULT_LAUNCHER_HOTKEY,
    DEFAULT_THEME_PATH, ShellConfig,
};
use shell_state::error::{DiagnosticEvent, ErrorCode, Severity};
use shell_state::ids::{AppEntryId, IconKey, MonitorId, WindowHandle, WindowKey};
use shell_state::launcher::{
    IconBitmap, IconRequest, LAUNCHER_CACHE_SCHEMA_VERSION, LauncherCacheFile, LauncherEntry,
    LauncherHit, LauncherQuery, LauncherResults,
};
use shell_state::snapshot::{
    AudioState, BackdropKind, BarEdge, BarMode, BatteryState, ClockSnapshot,
    MAX_SNAPSHOT_DIAGNOSTICS, MonitorInfo, NetworkKind, NetworkState, RectPx, SCHEMA_VERSION,
    ShellSnapshot, WindowFlags, WindowInfo,
};
use smol_str::SmolStr;
use std::sync::Arc;

fn sample_snapshot() -> ShellSnapshot {
    ShellSnapshot {
        schema_version: SCHEMA_VERSION,
        generation: 1,
        os_build: 26200,
        bar_mode: BarMode::Overlay,
        bar_edge: BarEdge::Top,
        fullscreen_occluded: false,
        monitors: vec![MonitorInfo {
            id: MonitorId(65537),
            device_name: SmolStr::new(r"\\.\DISPLAY1"),
            bounds: RectPx::new(0, 0, 2560, 1440),
            work_area: RectPx::new(0, 0, 2560, 1392),
            dpi_scale: 1.25,
            is_primary: true,
        }],
        windows: vec![WindowInfo {
            key: WindowKey::new(WindowHandle(131234), 4820, 134_100_000_000_000_000),
            title: SmolStr::new("Terminal"),
            exe_path: SmolStr::new(r"C:\Program Files\WindowsApps\Terminal\WindowsTerminal.exe"),
            icon_key: IconKey(9_876_543_210_123_456_789),
            monitor_id: MonitorId(65537),
            flags: WindowFlags::ACTIVE,
            z_order_rank: 0,
        }],
        active_window: Some(WindowKey::new(
            WindowHandle(131234),
            4820,
            134_100_000_000_000_000,
        )),
        audio: AudioState {
            available: true,
            volume: 0.65,
            muted: false,
            endpoint_name: SmolStr::new("Speakers"),
        },
        battery: BatteryState {
            present: false,
            percent: None,
            charging: false,
            ac_online: true,
        },
        network: NetworkState {
            connected: true,
            kind: NetworkKind::Ethernet,
            interface_name: SmolStr::new("Ethernet"),
        },
        clock: ClockSnapshot {
            year: 2026,
            month: 12,
            day: 23,
            hour: 19,
            minute: 59,
            second: 0,
            weekday: 3,
        },
        recent_diagnostics: Vec::new(),
    }
}

#[test]
fn snapshot_json_round_trip_matches_schema_shape() {
    let snapshot = sample_snapshot();
    let value = serde_json::to_value(&snapshot).expect("snapshot serializes");
    assert_eq!(value["schema_version"], json!(1));
    assert_eq!(value["generation"], json!(1));
    assert_eq!(value["os_build"], json!(26200));
    assert_eq!(value["bar_mode"], json!("overlay"));
    assert_eq!(value["bar_edge"], json!("top"));
    assert_eq!(value["fullscreen_occluded"], json!(false));
    assert_eq!(value["monitors"][0]["id"], json!(65537));
    assert_eq!(value["monitors"][0]["device_name"], json!(r"\\.\DISPLAY1"));
    assert_eq!(
        value["monitors"][0]["bounds"],
        json!({ "left": 0, "top": 0, "right": 2560, "bottom": 1440 })
    );
    assert_eq!(
        value["monitors"][0]["work_area"],
        json!({ "left": 0, "top": 0, "right": 2560, "bottom": 1392 })
    );
    assert_eq!(value["monitors"][0]["dpi_scale"], json!(1.25));
    assert_eq!(value["monitors"][0]["is_primary"], json!(true));
    assert_eq!(
        value["windows"][0]["key"],
        json!({ "hwnd": 131234, "pid": 4820, "created_filetime": 134_100_000_000_000_000_u64 })
    );
    assert_eq!(value["windows"][0]["flags"], json!(1));
    assert_eq!(value["windows"][0]["z_order_rank"], json!(0));
    assert!(
        (value["audio"]["volume"]
            .as_f64()
            .expect("volume is a number")
            - 0.65)
            .abs()
            < 1e-6
    );
    assert_eq!(value["battery"]["present"], json!(false));
    assert_eq!(value["battery"]["percent"], json!(null));
    assert_eq!(value["network"]["kind"], json!("ethernet"));
    assert_eq!(value["clock"]["weekday"], json!(3));
    assert_eq!(value["recent_diagnostics"], json!([]));

    let round_trip: ShellSnapshot =
        serde_json::from_value(value).expect("snapshot deserializes from schema JSON");
    assert_eq!(round_trip, snapshot);
}

#[test]
fn snapshot_diagnostics_are_capped_at_sixteen() {
    let mut snapshot = sample_snapshot();
    for i in 0..(MAX_SNAPSHOT_DIAGNOSTICS + 5) {
        snapshot.push_diagnostic(DiagnosticEvent::at(
            ErrorCode::EWin32QueueFull,
            Severity::Warn,
            format!("diag {i}"),
            "test",
            i as u64,
        ));
    }
    assert_eq!(snapshot.recent_diagnostics.len(), MAX_SNAPSHOT_DIAGNOSTICS);
    // Oldest entries are dropped; the newest 16 remain.
    assert_eq!(snapshot.recent_diagnostics[0].message, "diag 5");
    assert_eq!(
        snapshot.recent_diagnostics[MAX_SNAPSHOT_DIAGNOSTICS - 1].message,
        format!("diag {}", MAX_SNAPSHOT_DIAGNOSTICS + 4)
    );
}

#[test]
fn diagnostic_event_json_shape() {
    let event = DiagnosticEvent::at(
        ErrorCode::EWin32HwndStale,
        Severity::Warn,
        "Skipped FocusWindow because PID/creation time did not match HWND",
        "131234",
        1_766_516_340_000,
    );
    let value = serde_json::to_value(&event).expect("diagnostic serializes");
    assert_eq!(
        value,
        json!({
            "code": "E_WIN32_HWND_STALE",
            "severity": "warn",
            "message": "Skipped FocusWindow because PID/creation time did not match HWND",
            "target": "131234",
            "timestamp_ms": 1_766_516_340_000_u64
        })
    );
    let back: DiagnosticEvent = serde_json::from_value(value).expect("diagnostic deserializes");
    assert_eq!(back, event);
}

#[test]
fn all_twenty_two_error_codes_serialize_with_registry_strings() {
    let expected = [
        (ErrorCode::EThemeIo, "E_THEME_IO", Severity::Error),
        (ErrorCode::EThemeParse, "E_THEME_PARSE", Severity::Error),
        (
            ErrorCode::EThemeSchemaVersion,
            "E_THEME_SCHEMA_VERSION",
            Severity::Error,
        ),
        (
            ErrorCode::EThemeDuplicateName,
            "E_THEME_DUPLICATE_NAME",
            Severity::Error,
        ),
        (
            ErrorCode::EThemeUnknownToken,
            "E_THEME_UNKNOWN_TOKEN",
            Severity::Error,
        ),
        (
            ErrorCode::EThemeAliasCycle,
            "E_THEME_ALIAS_CYCLE",
            Severity::Error,
        ),
        (
            ErrorCode::EThemeTypeMismatch,
            "E_THEME_TYPE_MISMATCH",
            Severity::Error,
        ),
        (
            ErrorCode::EThemeNodeLimit,
            "E_THEME_NODE_LIMIT",
            Severity::Error,
        ),
        (
            ErrorCode::EThemeNodeCycle,
            "E_THEME_NODE_CYCLE",
            Severity::Error,
        ),
        (
            ErrorCode::EThemeMissingRoot,
            "E_THEME_MISSING_ROOT",
            Severity::Error,
        ),
        (
            ErrorCode::EThemeInvalidValue,
            "E_THEME_INVALID_VALUE",
            Severity::Error,
        ),
        (
            ErrorCode::EWin32ComInit,
            "E_WIN32_COM_INIT",
            Severity::Error,
        ),
        (
            ErrorCode::EWin32HookInstall,
            "E_WIN32_HOOK_INSTALL",
            Severity::Error,
        ),
        (
            ErrorCode::EWin32AppbarRegister,
            "E_WIN32_APPBAR_REGISTER",
            Severity::Warn,
        ),
        (
            ErrorCode::EWin32AudioEndpoint,
            "E_WIN32_AUDIO_ENDPOINT",
            Severity::Warn,
        ),
        (
            ErrorCode::EWin32HwndStale,
            "E_WIN32_HWND_STALE",
            Severity::Warn,
        ),
        (
            ErrorCode::EWin32FocusDenied,
            "E_WIN32_FOCUS_DENIED",
            Severity::Warn,
        ),
        (
            ErrorCode::EWin32QueueFull,
            "E_WIN32_QUEUE_FULL",
            Severity::Warn,
        ),
        (
            ErrorCode::EWin32IconTimeout,
            "E_WIN32_ICON_TIMEOUT",
            Severity::Warn,
        ),
        (ErrorCode::EConfigParse, "E_CONFIG_PARSE", Severity::Warn),
        (
            ErrorCode::EConfigVersion,
            "E_CONFIG_VERSION",
            Severity::Warn,
        ),
        (ErrorCode::ELauncherExec, "E_LAUNCHER_EXEC", Severity::Error),
    ];
    assert_eq!(expected.len(), 22);
    assert_eq!(ErrorCode::ALL.len(), 22);

    for (code, text, severity) in expected {
        assert_eq!(code.as_str(), text);
        assert_eq!(code.severity(), severity);
        let json = serde_json::to_string(&code).expect("code serializes");
        assert_eq!(json, format!("\"{text}\""));
        let parsed: ErrorCode = serde_json::from_str(&json).expect("code deserializes");
        assert_eq!(parsed, code);
    }
}

#[test]
fn window_key_inequality_on_pid_or_creation_mismatch() {
    let key = WindowKey::new(WindowHandle(0x1_0004), 4820, 134_100_000_000_000_000);
    let same = WindowKey::new(WindowHandle(0x1_0004), 4820, 134_100_000_000_000_000);
    let other_pid = WindowKey::new(WindowHandle(0x1_0004), 4821, 134_100_000_000_000_000);
    let other_created = WindowKey::new(WindowHandle(0x1_0004), 4820, 134_100_000_000_000_001);
    let other_hwnd = WindowKey::new(WindowHandle(0x1_0005), 4820, 134_100_000_000_000_000);

    assert_eq!(key, same);
    assert_ne!(key, other_pid);
    assert_ne!(key, other_created);
    assert_ne!(key, other_hwnd);
}

#[test]
fn icon_key_is_case_insensitive() {
    let upper = IconKey::from_path(r"C:\Windows\System32\Notepad.EXE");
    let lower = IconKey::from_path(r"c:\windows\system32\notepad.exe");
    let mixed = IconKey::from_path(r"c:\WiNdOwS\system32\NOTEPAD.exe");
    assert_eq!(upper, lower);
    assert_eq!(lower, mixed);
    assert_ne!(
        upper,
        IconKey::from_path(r"c:\windows\system32\mspaint.exe")
    );
    // Well-known FNV-1a 64-bit vector for "foobar".
    assert_eq!(IconKey::from_path("foobar").0, 0x8594_4171_f739_67e8);
}

#[test]
fn shell_config_default_invariants() {
    let config = ShellConfig::default();
    assert_eq!(config.schema_version, CONFIG_SCHEMA_VERSION);
    assert_eq!(config.schema_version, 1);
    assert_eq!(config.bar_mode, BarMode::Overlay);
    assert_eq!(config.bar_edge, BarEdge::Top);
    assert_eq!(config.theme_path, DEFAULT_THEME_PATH);
    assert_eq!(config.theme_path, "themes/default.ron");
    assert!(!config.hide_explorer_taskbar);
    assert_eq!(config.launcher_hotkey, DEFAULT_LAUNCHER_HOTKEY);
    assert_eq!(config.launcher_hotkey, "Alt+Space");
    assert_eq!(config.icon_cache_capacity, DEFAULT_ICON_CACHE_CAPACITY);
    assert_eq!(config.icon_cache_capacity, 256);

    let mut untouched = config.clone();
    assert!(untouched.validate().is_empty());
    assert_eq!(untouched, config);
}

#[test]
fn shell_config_validate_clamps_capacity_and_rejects_unknown_hotkey() {
    let mut low = ShellConfig {
        icon_cache_capacity: 1,
        ..ShellConfig::default()
    };
    let diags = low.validate();
    assert_eq!(low.icon_cache_capacity, 32);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].code, ErrorCode::EConfigParse);

    let mut high = ShellConfig {
        icon_cache_capacity: 99_999,
        ..ShellConfig::default()
    };
    let diags = high.validate();
    assert_eq!(high.icon_cache_capacity, 1024);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].code, ErrorCode::EConfigParse);

    let mut hotkey = ShellConfig {
        launcher_hotkey: "Win+R".to_string(),
        ..ShellConfig::default()
    };
    let diags = hotkey.validate();
    assert_eq!(hotkey.launcher_hotkey, "Alt+Space");
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].code, ErrorCode::EConfigParse);

    let mut ctrl = ShellConfig {
        launcher_hotkey: "Ctrl+Space".to_string(),
        ..ShellConfig::default()
    };
    assert!(ctrl.validate().is_empty());
    assert_eq!(ctrl.launcher_hotkey, "Ctrl+Space");
}

#[test]
fn bounded_channel_capacities_are_enforced() {
    let channels = create_channels();

    assert_eq!(CMD_QUEUE_CAP, 128);
    assert_eq!(ICON_REQ_CAP, 256);
    assert_eq!(ICON_RES_CAP, 256);
    assert_eq!(THEME_RES_CAP, 8);
    assert_eq!(SEARCH_REQ_CAP, 32);
    assert_eq!(SEARCH_RES_CAP, 32);
    assert_eq!(DIAG_CAP, 64);

    // cmd: 128
    for _ in 0..CMD_QUEUE_CAP {
        channels.cmd_tx.try_send(ShellCommand::Shutdown).unwrap();
    }
    assert!(matches!(
        channels.cmd_tx.try_send(ShellCommand::Shutdown),
        Err(TrySendError::Full(_))
    ));
    assert_eq!(channels.cmd_rx.len(), CMD_QUEUE_CAP);

    // icon requests: 256
    let icon_req = IconRequest {
        key: IconKey(7),
        path: SmolStr::new(r"C:\Windows\notepad.exe"),
        size_px: 32,
    };
    for _ in 0..ICON_REQ_CAP {
        channels.icon_req_tx.try_send(icon_req.clone()).unwrap();
    }
    assert!(matches!(
        channels.icon_req_tx.try_send(icon_req.clone()),
        Err(TrySendError::Full(_))
    ));
    assert_eq!(channels.icon_req_rx.len(), ICON_REQ_CAP);

    // icon responses: 256
    let bitmap = IconBitmap {
        key: IconKey(7),
        width: 1,
        height: 1,
        rgba: Arc::from([1u8, 2, 3, 4].as_slice()),
    };
    assert!(bitmap.is_well_formed());
    for _ in 0..ICON_RES_CAP {
        channels.icon_res_tx.try_send(bitmap.clone()).unwrap();
    }
    assert!(matches!(
        channels.icon_res_tx.try_send(bitmap.clone()),
        Err(TrySendError::Full(_))
    ));

    // search requests: 32
    let query = LauncherQuery {
        request_id: 1,
        text: SmolStr::new("term"),
        limit: 10,
    };
    for _ in 0..SEARCH_REQ_CAP {
        channels.search_req_tx.try_send(query.clone()).unwrap();
    }
    assert!(matches!(
        channels.search_req_tx.try_send(query.clone()),
        Err(TrySendError::Full(_))
    ));

    // search responses: 32
    let results = LauncherResults {
        request_id: 1,
        entries: Vec::new(),
    };
    for _ in 0..SEARCH_RES_CAP {
        channels.search_res_tx.try_send(results.clone()).unwrap();
    }
    assert!(matches!(
        channels.search_res_tx.try_send(results.clone()),
        Err(TrySendError::Full(_))
    ));

    // diagnostics: 64
    let diag = DiagnosticEvent::at(
        ErrorCode::EWin32QueueFull,
        Severity::Warn,
        "queue full",
        "cmd",
        1,
    );
    for _ in 0..DIAG_CAP {
        channels.diag_tx.try_send(diag.clone()).unwrap();
    }
    assert!(matches!(
        channels.diag_tx.try_send(diag.clone()),
        Err(TrySendError::Full(_))
    ));
    assert_eq!(channels.diag_rx.len(), DIAG_CAP);
}

#[test]
fn launcher_cache_json_shape_and_round_trip() {
    let cache = LauncherCacheFile::new(vec![LauncherEntry {
        id: AppEntryId(0),
        name: SmolStr::new("Windows Terminal"),
        target_path: SmolStr::new(r"C:\Windows\System32\WindowsTerminal.exe"),
        args: SmolStr::new(""),
        working_dir: SmolStr::new(r"C:\Users\user"),
        icon_key: IconKey(12345),
    }]);
    let value = serde_json::to_value(&cache).expect("cache serializes");
    assert_eq!(
        value,
        json!({
            "schema_version": LAUNCHER_CACHE_SCHEMA_VERSION,
            "entries": [
                {
                    "id": 0,
                    "name": "Windows Terminal",
                    "target_path": "C:\\Windows\\System32\\WindowsTerminal.exe",
                    "args": "",
                    "working_dir": "C:\\Users\\user",
                    "icon_key": 12345
                }
            ]
        })
    );
    let back: LauncherCacheFile = serde_json::from_value(value).expect("cache deserializes");
    assert_eq!(back, cache);
}

#[test]
fn enum_string_forms_and_helpers() {
    assert_eq!(
        serde_json::to_string(&BarMode::AppBar).unwrap(),
        "\"app_bar\""
    );
    assert_eq!(
        serde_json::to_string(&BarMode::Overlay).unwrap(),
        "\"overlay\""
    );
    assert_eq!(
        serde_json::to_string(&BarEdge::Bottom).unwrap(),
        "\"bottom\""
    );
    assert_eq!(
        serde_json::to_string(&BackdropKind::Mica).unwrap(),
        "\"mica\""
    );
    assert_eq!(
        serde_json::to_string(&BackdropKind::Acrylic).unwrap(),
        "\"acrylic\""
    );
    assert_eq!(
        serde_json::to_string(&BackdropKind::None).unwrap(),
        "\"none\""
    );
    for kind in [
        NetworkKind::Disconnected,
        NetworkKind::Ethernet,
        NetworkKind::Wifi,
        NetworkKind::Cellular,
        NetworkKind::Other,
    ] {
        let text = serde_json::to_string(&kind).unwrap();
        let parsed: NetworkKind = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, kind);
    }

    assert_eq!(BarMode::parse("appbar"), Some(BarMode::AppBar));
    assert_eq!(BarMode::parse("app_bar"), Some(BarMode::AppBar));
    assert_eq!(BarMode::parse("OVERLAY"), Some(BarMode::Overlay));
    assert_eq!(BarMode::parse("bogus"), None);
    assert_eq!(BarEdge::parse("bottom"), Some(BarEdge::Bottom));
    assert_eq!(BarEdge::parse("left"), None);
}

#[test]
fn window_flags_serialize_as_integer_bits() {
    let flags = WindowFlags::ACTIVE | WindowFlags::MINIMIZED | WindowFlags::URGENT;
    assert_eq!(flags.bits(), 1 | 2 | 8);
    let text = serde_json::to_string(&flags).unwrap();
    assert_eq!(text, "11");
    let back: WindowFlags = serde_json::from_str(&text).unwrap();
    assert_eq!(back, flags);
    assert!(WindowFlags::default().is_empty());

    // Unknown high bits are truncated on deserialize rather than failing.
    let truncated: WindowFlags = serde_json::from_str("4294967295").unwrap();
    assert_eq!(truncated, WindowFlags::all());
}

#[test]
fn launcher_hit_and_query_round_trip() {
    let hit = LauncherHit {
        id: AppEntryId(3),
        name: SmolStr::new("Windows Terminal"),
        target_path: SmolStr::new(r"C:\Windows\System32\WindowsTerminal.exe"),
        icon_key: IconKey(42),
        score: 96,
    };
    let query = LauncherQuery {
        request_id: 9,
        text: SmolStr::new("term"),
        limit: 8,
    };
    assert_eq!(
        serde_json::from_str::<LauncherQuery>(&serde_json::to_string(&query).unwrap()).unwrap(),
        query
    );
    assert_eq!(
        serde_json::from_str::<LauncherHit>(&serde_json::to_string(&hit).unwrap()).unwrap(),
        hit
    );
}
