use std::collections::HashMap;
use std::net::IpAddr;
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;

use crate::log_warn;
use crate::models::hardware::NetworkInfo;

static IFACE_LINE_RE: LazyLock<Regex> =
  LazyLock::new(|| Regex::new(r"^\d+:\s+([\w\-\.@]+):").expect("valid ip addr regex"));

///
/// ## Get network information
///
/// The interface list and MAC addresses come from sysfs. Addresses and
/// gateways come from the `ip` command of iproute2, which a minimal or
/// sandboxed system may lack; without it the interfaces are still listed,
/// without addresses or gateways.
pub fn get_network_info() -> Result<Vec<NetworkInfo>, String> {
  Ok(get_network_info_with(
    collect_interfaces_with_mac()?,
    run_ip,
  ))
}

fn get_network_info_with(
  mut interfaces: HashMap<String, NetworkInfo>,
  run_ip: impl Fn(&[&str]) -> Result<String, String>,
) -> Vec<NetworkInfo> {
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

  interfaces.into_values().collect()
}

///
/// ## Collect MAC addresses and interface names
///
fn collect_interfaces_with_mac() -> Result<HashMap<String, NetworkInfo>, String> {
  let mut map = HashMap::new();

  for entry in std::fs::read_dir("/sys/class/net").map_err(|e| e.to_string())? {
    let entry = entry.map_err(|e| e.to_string())?;
    let iface = entry.file_name().into_string().unwrap_or_default();

    let mac_path = format!("/sys/class/net/{iface}/address");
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

fn parse_ip_addr_output(stdout: &str, map: &mut HashMap<String, NetworkInfo>) {
  let mut current_iface = None;

  for line in stdout.lines() {
    if let Some(caps) = IFACE_LINE_RE.captures(line) {
      let iface = caps[1].to_string();
      current_iface = map.contains_key(&iface).then_some(iface);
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

  #[test]
  fn parse_ip_addr_output_populates_ipv4_ipv6_and_link_local() {
    let mut map = HashMap::from([(
      "eth0".to_string(),
      NetworkInfo {
        description: Some("eth0".to_string()),
        mac_address: Some("aa:bb:cc:dd:ee:ff".to_string()),
        ipv4: vec![],
        ipv6: vec![],
        link_local_ipv6: vec![],
        ip_subnet: vec![],
        default_ipv4_gateway: vec![],
        default_ipv6_gateway: vec![],
        receive_link_speed_bps: None,
        transmit_link_speed_bps: None,
      },
    )]);

    let sample = "\
2: eth0: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500
    link/ether aa:bb:cc:dd:ee:ff brd ff:ff:ff:ff:ff:ff
    inet 192.168.1.42/24 brd 192.168.1.255 scope global eth0
    inet6 2001:db8::42/64 scope global dynamic
    inet6 fe80::a8bb:ccff:fedd:eeff/64 scope link
3: unknown0: <UP> mtu 1500
    inet6 2001:db8::99/64 scope global
";

    parse_ip_addr_output(sample, &mut map);

    let eth0 = &map["eth0"];
    assert_eq!(eth0.ipv4, vec!["192.168.1.42"]);
    assert_eq!(eth0.ip_subnet, vec!["192.168.1.42/24"]);
    assert_eq!(eth0.ipv6, vec!["2001:db8::42"]);
    assert_eq!(eth0.link_local_ipv6, vec!["fe80::a8bb:ccff:fedd:eeff"]);
  }

  #[test]
  fn interfaces_are_listed_without_the_ip_command() {
    let interfaces = HashMap::from([(
      "eth0".to_string(),
      NetworkInfo {
        description: Some("eth0".to_string()),
        mac_address: Some("aa:bb:cc:dd:ee:ff".to_string()),
        ipv4: vec![],
        ipv6: vec![],
        link_local_ipv6: vec![],
        ip_subnet: vec![],
        default_ipv4_gateway: vec![],
        default_ipv6_gateway: vec![],
        receive_link_speed_bps: None,
        transmit_link_speed_bps: None,
      },
    )]);

    let result = get_network_info_with(interfaces, |_| {
      Err("Failed to run ip: No such file or directory".to_string())
    });

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].mac_address.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
    assert!(result[0].ipv4.is_empty());
    assert!(result[0].default_ipv4_gateway.is_empty());
  }

  #[test]
  fn default_gateways_belong_to_their_outgoing_interface() {
    let ipv4 = "\
default via 192.168.1.1 dev wlan0 proto dhcp src 192.168.1.35 metric 600
default via 10.0.0.1 dev eth0 proto static metric 100
default dev wg0 scope link
192.168.1.0/24 dev wlan0 proto kernel scope link src 192.168.1.35 metric 600
";
    let gateways = parse_default_gateways(ipv4);
    assert_eq!(gateways.len(), 2);
    assert_eq!(gateways["wlan0"], vec!["192.168.1.1"]);
    assert_eq!(gateways["eth0"], vec!["10.0.0.1"]);

    let ipv6 = "default via fe80::5651:deff:fe65:4cce dev wlan0 proto ra metric 20600 pref medium\n";
    assert_eq!(
      parse_default_gateways(ipv6)["wlan0"],
      vec!["fe80::5651:deff:fe65:4cce"]
    );
  }
}
