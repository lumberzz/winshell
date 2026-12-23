//! Network connectivity state.
//!
//! Connected/local-network status comes from `INetworkListManager`; adapter classification
//! uses the `IpHelper` adapter table.

use shell_state::{NetworkKind, NetworkState};
use smol_str::SmolStr;

/// Maps a Windows `IfType` value to a [`NetworkKind`] (pure; all platforms).
pub fn classify_if_type(if_type: u32) -> NetworkKind {
    match if_type {
        // IF_TYPE_ETHERNET_CSMACD, IF_TYPE_FASTETHER, IF_TYPE_GIGABITETHERNET
        6 | 62 | 117 => NetworkKind::Ethernet,
        // IF_TYPE_IEEE80211
        71 => NetworkKind::Wifi,
        // IF_TYPE_WWANPP, IF_TYPE_WWANPP2
        243 | 244 => NetworkKind::Cellular,
        _ => NetworkKind::Other,
    }
}

/// Combines connectivity (from NLM) with the adapter inventory into a [`NetworkState`].
///
/// When `connected` is `None` (NLM unavailable), any listed adapter counts as connected.
/// An adapter with a specific kind (Ethernet/Wifi/Cellular) is preferred over `Other`.
pub fn network_state_from_parts(
    connected: Option<bool>,
    adapters: &[(u32, String)],
) -> NetworkState {
    let any_adapter = !adapters.is_empty();
    let connected = connected.unwrap_or(any_adapter);
    if !connected {
        return NetworkState {
            connected: false,
            kind: NetworkKind::Disconnected,
            interface_name: SmolStr::new_static(""),
        };
    }

    let specific = adapters
        .iter()
        .map(|(if_type, name)| (classify_if_type(*if_type), name))
        .find(|(kind, _)| *kind != NetworkKind::Other);
    let chosen = specific.or_else(|| {
        adapters
            .first()
            .map(|(if_type, name)| (classify_if_type(*if_type), name))
    });

    match chosen {
        Some((kind, name)) => NetworkState {
            connected: true,
            kind,
            interface_name: SmolStr::new(name),
        },
        None => NetworkState {
            connected: true,
            kind: NetworkKind::Other,
            interface_name: SmolStr::new_static(""),
        },
    }
}

/// Reads the current network state on Windows.
///
/// Connectivity comes from `INetworkListManager::GetConnectivity`; the adapter inventory
/// comes from `GetAdaptersAddresses` (`OperStatus == IfOperStatusUp`, loopback skipped).
#[cfg(windows)]
pub fn read_network_state() -> NetworkState {
    let adapters = enumerate_adapters_addresses();
    let connected = query_nlm_connectivity();
    network_state_from_parts(connected, &adapters)
}

#[cfg(windows)]
fn query_nlm_connectivity() -> Option<bool> {
    use windows::Win32::Networking::NetworkListManager::{
        INetworkListManager, NLM_CONNECTIVITY_IPV4_INTERNET, NLM_CONNECTIVITY_IPV4_LOCALNETWORK,
        NLM_CONNECTIVITY_IPV6_INTERNET, NLM_CONNECTIVITY_IPV6_LOCALNETWORK, NetworkListManager,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

    unsafe {
        let manager: INetworkListManager =
            CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL).ok()?;
        let connectivity = manager.GetConnectivity().ok()?;
        let mask = NLM_CONNECTIVITY_IPV4_INTERNET.0
            | NLM_CONNECTIVITY_IPV6_INTERNET.0
            | NLM_CONNECTIVITY_IPV4_LOCALNETWORK.0
            | NLM_CONNECTIVITY_IPV6_LOCALNETWORK.0;
        Some((connectivity.0 & mask) != 0)
    }
}

#[cfg(windows)]
fn enumerate_adapters_addresses() -> Vec<(u32, String)> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_PREFIX, GET_ADAPTERS_ADDRESSES_FLAGS, GetAdaptersAddresses,
        IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::AF_UNSPEC;

    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const ERROR_SUCCESS: u32 = 0;

    unsafe {
        let flags = GET_ADAPTERS_ADDRESSES_FLAGS(0) | GAA_FLAG_INCLUDE_PREFIX;
        let mut size: u32 = 0;
        // First call sizes the adapter buffer and returns ERROR_BUFFER_OVERFLOW.
        let probe = GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, None, &mut size);
        if probe != ERROR_BUFFER_OVERFLOW || size == 0 {
            return Vec::new();
        }

        // Allocate an 8-byte-aligned buffer large enough for the linked list.
        let words = (size as usize).div_ceil(std::mem::size_of::<u64>());
        let mut buffer: Vec<u64> = vec![0; words];
        let mut capacity_bytes = (words * std::mem::size_of::<u64>()) as u32;
        let head = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        let status = GetAdaptersAddresses(
            AF_UNSPEC.0 as u32,
            flags,
            None,
            Some(head),
            &mut capacity_bytes,
        );
        if status != ERROR_SUCCESS {
            return Vec::new();
        }

        let mut adapters = Vec::new();
        let mut current = head as *const IP_ADAPTER_ADDRESSES_LH;
        let mut guard = 0usize;
        while !current.is_null() && guard < 128 {
            guard += 1;
            let info = &*current;
            if info.OperStatus == IfOperStatusUp && info.IfType != IF_TYPE_SOFTWARE_LOOPBACK {
                let friendly_name = pwstr_to_string(info.FriendlyName);
                if !friendly_name.is_empty() {
                    adapters.push((info.IfType, friendly_name));
                }
            }
            current = info.Next;
        }
        adapters
    }
}

#[cfg(windows)]
fn pwstr_to_string(value: windows::core::PWSTR) -> String {
    const MAX_CHARS: usize = 256;
    if value.0.is_null() {
        return String::new();
    }
    let mut units = Vec::new();
    for index in 0..MAX_CHARS {
        let unit = unsafe { *value.0.add(index) };
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_if_types() {
        assert_eq!(classify_if_type(6), NetworkKind::Ethernet);
        assert_eq!(classify_if_type(71), NetworkKind::Wifi);
        assert_eq!(classify_if_type(243), NetworkKind::Cellular);
        assert_eq!(classify_if_type(244), NetworkKind::Cellular);
        assert_eq!(classify_if_type(24), NetworkKind::Other);
        assert_eq!(classify_if_type(999), NetworkKind::Other);
    }

    #[test]
    fn disconnected_when_nlm_reports_no_connectivity() {
        let state = network_state_from_parts(Some(false), &[(6, "Intel Ethernet".to_string())]);
        assert!(!state.connected);
        assert_eq!(state.kind, NetworkKind::Disconnected);
        assert!(state.interface_name.is_empty());
    }

    #[test]
    fn prefers_specific_adapter_and_reports_name() {
        let adapters = vec![
            (131, "Tunnel".to_string()),
            (71, "Intel Wi-Fi 6 AX201".to_string()),
        ];
        let state = network_state_from_parts(Some(true), &adapters);
        assert!(state.connected);
        assert_eq!(state.kind, NetworkKind::Wifi);
        assert_eq!(state.interface_name.as_str(), "Intel Wi-Fi 6 AX201");
    }

    #[test]
    fn falls_back_to_other_and_adapter_presence() {
        let state = network_state_from_parts(None, &[(131, "Tunnel".to_string())]);
        assert!(state.connected);
        assert_eq!(state.kind, NetworkKind::Other);
        assert_eq!(state.interface_name.as_str(), "Tunnel");

        let state = network_state_from_parts(None, &[]);
        assert!(!state.connected);
        assert_eq!(state.kind, NetworkKind::Disconnected);

        let state = network_state_from_parts(Some(true), &[]);
        assert!(state.connected);
        assert_eq!(state.kind, NetworkKind::Other);
        assert!(state.interface_name.is_empty());
    }
}
