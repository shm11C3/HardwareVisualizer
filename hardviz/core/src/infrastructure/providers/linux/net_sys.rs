use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;

use crate::log_warn;
use crate::models::hardware::NetworkInfo;

// `ip addr` writes a stacked link as `name@parent` (`eth0.100@eth0`,
// `veth1a2b@if4`); only `name` is the `/sys/class/net` entry.
static IFACE_LINE_RE: LazyLock<Regex> =
  LazyLock::new(|| Regex::new(r"^\d+:\s+([^\s:]+):").expect("valid ip addr regex"));

///
/// ## Get network information
///
/// The interface list and MAC addresses come from sysfs. Addresses and
/// gateways come from the `ip` command of iproute2, which a minimal or
/// sandboxed system may lack; without it the interfaces are still listed,
/// without addresses or gateways.
pub fn get_network_info() -> Result<Vec<NetworkInfo>, String> {
  get_network_info_at(Path::new("/sys"), run_ip)
}

/// Lists the interfaces under `{sysfs}/class/net` and attributes the
/// addresses and default gateways that `run_ip` prints for `ip <args>`.
fn get_network_info_at(
  sysfs: &Path,
  run_ip: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<Vec<NetworkInfo>, String> {
  let mut interfaces = collect_interfaces_with_mac(sysfs)?;
  match run_ip(&["addr"]) {
    Ok(stdout) => parse_ip_addr_output(&stdout, &mut interfaces),
    Err(error) => log_warn!(
      "Failed to read interface addresses",
      "net_sys::get_network_info",
      Some(error)
    ),
  }
  let mut ipv4_gw = get_default_gateways(&run_ip, &["route"]);
  let mut ipv6_gw = get_default_gateways(&run_ip, &["-6", "route"]);

  for (name, net) in &mut interfaces {
    net.default_ipv4_gateway = ipv4_gw.remove(name).unwrap_or_default();
    net.default_ipv6_gateway = ipv6_gw.remove(name).unwrap_or_default();
  }

  Ok(interfaces.into_values().collect())
}

///
/// ## Collect MAC addresses and interface names
///
fn collect_interfaces_with_mac(
  sysfs: &Path,
) -> Result<HashMap<String, NetworkInfo>, String> {
  let mut map = HashMap::new();
  let class_net = sysfs.join("class/net");

  for entry in std::fs::read_dir(&class_net).map_err(|e| e.to_string())? {
    let entry = entry.map_err(|e| e.to_string())?;
    let iface = entry.file_name().into_string().unwrap_or_default();

    let mac_path = class_net.join(&iface).join("address");
    let mac_address = std::fs::read_to_string(mac_path)
      .ok()
      .map(|s| s.trim().to_string());

    map.insert(
      iface.clone(),
      NetworkInfo {
        description: Some(iface),
        mac_address,
        ipv4: vec![],
        ipv6: vec![],
        link_local_ipv6: vec![],
        ip_subnet: vec![],
        default_ipv4_gateway: vec![],
        default_ipv6_gateway: vec![],
        receive_link_speed_bps: None,
        transmit_link_speed_bps: None,
      },
    );
  }

  Ok(map)
}

fn run_ip(args: &[&str]) -> Result<String, String> {
  let output = Command::new("ip")
    .args(args)
    .output()
    .map_err(|e| format!("Failed to run ip {}: {e}", args.join(" ")))?;
  Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The interface an `ip addr` header names. A stacked link is printed as
/// `<name>@<parent>` (`eth0.100@eth0`, `veth1a2b@if4`), but `@` is also
/// legal inside a name, so the whole token is tried first.
fn interface_name<'a>(
  token: &'a str,
  map: &HashMap<String, NetworkInfo>,
) -> Option<&'a str> {
  if map.contains_key(token) {
    return Some(token);
  }
  token
    .rsplit_once('@')
    .map(|(name, _parent)| name)
    .filter(|name| map.contains_key(*name))
}

fn parse_ip_addr_output(stdout: &str, map: &mut HashMap<String, NetworkInfo>) {
  let mut current_iface = None;

  for line in stdout.lines() {
    if let Some(caps) = IFACE_LINE_RE.captures(line) {
      current_iface = interface_name(&caps[1], map).map(str::to_string);
      continue;
    }

    let trimmed = line.trim();
    if let Some(iface) = &current_iface
      && (trimmed.starts_with("inet ") || trimmed.starts_with("inet6 "))
      && let Some(ip_str) = trimmed.split_whitespace().nth(1)
      && let Ok(addr) = ip_str.parse::<ipnet::IpNet>()
      && let Some(iface_entry) = map.get_mut(iface)
    {
      match addr.addr() {
        IpAddr::V4(v4) => {
          iface_entry.ipv4.push(v4.to_string());
          iface_entry.ip_subnet.push(ip_str.to_string());
        }
        IpAddr::V6(v6) => {
          if v6.is_unicast_link_local() {
            iface_entry.link_local_ipv6.push(v6.to_string());
          } else {
            iface_entry.ipv6.push(v6.to_string());
          }
        }
      }
    }
  }
}

///
/// ## Get default gateways, keyed by outgoing interface name
///
/// A failure to run `ip` leaves every interface without a gateway.
fn get_default_gateways(
  run_ip: &impl Fn(&[&str]) -> Result<String, String>,
  args: &[&str],
) -> GatewaysByInterface {
  match run_ip(args) {
    Ok(text) => parse_default_gateways(&text),
    Err(error) => {
      log_warn!(
        "Failed to read default gateways",
        "net_sys::get_default_gateways",
        Some(error)
      );
      GatewaysByInterface::new()
    }
  }
}

type GatewaysByInterface = HashMap<String, Vec<String>>;

/// Read `default via <gateway> ... dev <interface> ...` routes. A default
/// route belongs to the interface it leaves through, not to every interface.
fn parse_default_gateways(text: &str) -> GatewaysByInterface {
  let mut gateways = GatewaysByInterface::new();
  for line in text.lines() {
    let mut tokens = line.split_whitespace();
    if tokens.next() != Some("default") {
      continue;
    }
    let (mut via, mut dev) = (None, None);
    while let Some(token) = tokens.next() {
      match token {
        "via" => via = tokens.next(),
        "dev" => dev = tokens.next(),
        _ => {}
      }
    }
    if let (Some(via), Some(dev)) = (via, dev) {
      gateways
        .entry(dev.to_string())
        .or_default()
        .push(via.to_string());
    }
  }
  gateways
}

#[cfg(test)]
mod tests {
  use super::*;

  // Real output of iproute2 5.15.0 (Ubuntu 22.04, WSL2 kernel
  // 6.18.58.1-microsoft-standard-WSL2) in the user network namespace that
  // testdata/iproute2-5.15-netns-setup.sh builds: a VLAN (`eth0.100@eth0`),
  // a veth pair, a link whose own name holds `@`, and one default route per
  // interface.
  const IP_ADDR: &str = include_str!("testdata/iproute2-5.15-netns-ip-addr.txt");
  const IP_ROUTE: &str = include_str!("testdata/iproute2-5.15-netns-ip-route.txt");
  const IP_6_ROUTE: &str = include_str!("testdata/iproute2-5.15-netns-ip-6-route.txt");
  // `<name> <address> -> <link target>` for each `/sys/class/net` entry of
  // the same namespace.
  const SYS_CLASS_NET: &str =
    include_str!("testdata/iproute2-5.15-netns-sys-class-net.txt");

  /// Rebuilds the captured `/sys/class/net`: each entry is a symlink into
  /// `devices/virtual/net`, as the kernel lays it out.
  fn captured_sysfs() -> tempfile::TempDir {
    let sysfs = tempfile::tempdir().unwrap();
    let class_net = sysfs.path().join("class/net");
    std::fs::create_dir_all(&class_net).unwrap();
    for line in SYS_CLASS_NET.lines() {
      let (name, rest) = line.split_once(' ').unwrap();
      let (address, target) = rest.split_once(" -> ").unwrap();
      let device = class_net.join(target);
      std::fs::create_dir_all(&device).unwrap();
      std::fs::write(device.join("address"), format!("{address}\n")).unwrap();
      std::os::unix::fs::symlink(target, class_net.join(name)).unwrap();
    }
    sysfs
  }

  fn captured_ip(args: &[&str]) -> Result<String, String> {
    match args {
      ["addr"] => Ok(IP_ADDR.to_string()),
      ["route"] => Ok(IP_ROUTE.to_string()),
      ["-6", "route"] => Ok(IP_6_ROUTE.to_string()),
      other => panic!("unexpected `ip {}`", other.join(" ")),
    }
  }

  fn by_name(interfaces: Vec<NetworkInfo>) -> HashMap<String, NetworkInfo> {
    interfaces
      .into_iter()
      .map(|net| (net.description.clone().unwrap(), net))
      .collect()
  }

  fn captured_network_info() -> HashMap<String, NetworkInfo> {
    let sysfs = captured_sysfs();
    by_name(get_network_info_at(sysfs.path(), captured_ip).unwrap())
  }

  #[test]
  fn every_sysfs_interface_is_listed_with_its_mac_address() {
    let interfaces = captured_network_info();

    let mut names: Vec<_> = interfaces.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
      names,
      ["eth0", "eth0.100", "lab@one", "lo", "veth0", "veth1", "wg0"]
    );
    assert_eq!(
      interfaces["eth0"].mac_address.as_deref(),
      Some("52:54:00:12:34:56")
    );
    assert_eq!(
      interfaces["veth0"].mac_address.as_deref(),
      Some("da:10:dd:df:43:ef")
    );
  }

  // #3014: `ip addr` names a stacked link `<name>@<parent>`.
  #[test]
  fn stacked_links_keep_their_own_addresses() {
    let interfaces = captured_network_info();

    assert_eq!(interfaces["eth0.100"].ipv4, ["10.0.100.2"]);
    assert_eq!(interfaces["eth0.100"].ip_subnet, ["10.0.100.2/24"]);
    assert_eq!(interfaces["veth0"].ipv4, ["172.17.0.1"]);
    assert_eq!(
      interfaces["veth1"].link_local_ipv6,
      ["fe80::6cc6:5ff:fe82:4759"]
    );
    // A plain link whose own name contains `@`.
    assert_eq!(interfaces["lab@one"].ipv4, ["10.9.0.1"]);
    // The parent keeps only its own addresses.
    assert_eq!(interfaces["eth0"].ipv4, ["192.168.1.42"]);
  }

  // #2920: a global IPv6 address and a link-local one are kept apart.
  #[test]
  fn ipv6_addresses_are_split_into_global_and_link_local() {
    let interfaces = captured_network_info();

    assert_eq!(interfaces["eth0"].ipv6, ["2001:db8::42"]);
    assert_eq!(
      interfaces["eth0"].link_local_ipv6,
      ["fe80::5054:ff:fe12:3456"]
    );
    assert!(interfaces["eth0.100"].ipv6.is_empty());
    assert_eq!(
      interfaces["eth0.100"].link_local_ipv6,
      ["fe80::5054:ff:fe12:3456"]
    );
  }

  // #3015: a default route belongs to the interface it leaves through.
  #[test]
  fn default_gateways_stay_on_their_outgoing_interface() {
    let interfaces = captured_network_info();

    assert_eq!(interfaces["eth0"].default_ipv4_gateway, ["192.168.1.1"]);
    assert_eq!(interfaces["eth0"].default_ipv6_gateway, ["fe80::1"]);
    assert_eq!(interfaces["eth0.100"].default_ipv4_gateway, ["10.0.100.1"]);
    assert!(interfaces["eth0.100"].default_ipv6_gateway.is_empty());
    // `default dev wg0` has no gateway address.
    assert!(interfaces["wg0"].default_ipv4_gateway.is_empty());
    assert!(interfaces["veth0"].default_ipv4_gateway.is_empty());
    assert!(interfaces["lo"].default_ipv6_gateway.is_empty());
  }

  // #3016: without iproute2 the interfaces are still listed.
  #[test]
  fn interfaces_are_listed_without_the_ip_command() {
    let sysfs = captured_sysfs();

    let interfaces = by_name(
      get_network_info_at(sysfs.path(), |_| {
        Err("Failed to run ip addr: No such file or directory (os error 2)".to_string())
      })
      .unwrap(),
    );

    assert_eq!(interfaces.len(), 7);
    let eth0 = &interfaces["eth0"];
    assert_eq!(eth0.mac_address.as_deref(), Some("52:54:00:12:34:56"));
    assert!(eth0.ipv4.is_empty());
    assert!(eth0.ipv6.is_empty());
    assert!(eth0.default_ipv4_gateway.is_empty());
    assert!(eth0.default_ipv6_gateway.is_empty());
  }

  #[test]
  fn a_sysfs_without_class_net_is_an_error() {
    let sysfs = tempfile::tempdir().unwrap();

    assert!(get_network_info_at(sysfs.path(), captured_ip).is_err());
  }

  /// The Dell Inspiron 5405 capture: Wi-Fi is its only link besides `lo`.
  /// The capture masked the addresses, keeping their family, scope and
  /// prefix length.
  #[test]
  fn a_captured_laptop_lists_its_wifi_link_with_addresses_and_gateways() {
    use crate::infrastructure::providers::linux::captured::{
      Capture, DELL_INSPIRON_5405,
    };

    let capture = Capture::load(DELL_INSPIRON_5405);
    let interfaces = by_name(
      get_network_info_at(&capture.sys(), |args| {
        let argv: Vec<&str> = std::iter::once("ip").chain(args.iter().copied()).collect();
        capture
          .stdout(&argv)
          .ok_or_else(|| format!("no captured `{}`", argv.join(" ")))
      })
      .unwrap(),
    );

    let mut names: Vec<_> = interfaces.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["lo", "wlan0"]);
    let wlan0 = &interfaces["wlan0"];
    assert_eq!(wlan0.mac_address.as_deref(), Some("02:00:00:00:00:01"));
    assert_eq!(wlan0.ipv4, ["192.0.2.2"]);
    assert!(wlan0.ip_subnet.contains(&"192.0.2.2/24".to_string()));
    assert_eq!(wlan0.ipv6, ["2001:db8::2"]);
    assert_eq!(wlan0.link_local_ipv6, ["fe80::3"]);
    assert_eq!(wlan0.default_ipv4_gateway, ["192.0.2.1"]);
    assert_eq!(wlan0.default_ipv6_gateway, ["fe80::2"]);
    assert!(interfaces["lo"].default_ipv4_gateway.is_empty());
  }
}
