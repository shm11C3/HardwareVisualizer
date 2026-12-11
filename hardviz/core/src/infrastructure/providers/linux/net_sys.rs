use std::collections::HashMap;
use std::net::IpAddr;
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;

use crate::models::hardware::NetworkInfo;

// `ip addr` writes a stacked link as `name@parent` (`eth0.100@eth0`,
// `veth1a2b@if4`); only `name` is the `/sys/class/net` entry.
static IFACE_LINE_RE: LazyLock<Regex> =
  LazyLock::new(|| Regex::new(r"^\d+:\s+([^\s:]+):").expect("valid ip addr regex"));

///
/// ## Get network information
///
pub fn get_network_info() -> Result<Vec<NetworkInfo>, String> {
  let mut interfaces = collect_interfaces_with_mac()?;
  populate_ip_addresses(&mut interfaces)?;
  let (mut ipv4_gw, mut ipv6_gw) = get_default_gateways()?;

  for (name, net) in &mut interfaces {
    net.default_ipv4_gateway = ipv4_gw.remove(name).unwrap_or_default();
    net.default_ipv6_gateway = ipv6_gw.remove(name).unwrap_or_default();
  }

  Ok(interfaces.into_values().collect())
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

///
/// ## Collect IP addresses, subnets, and link-local IPv6
///
fn populate_ip_addresses(map: &mut HashMap<String, NetworkInfo>) -> Result<(), String> {
  let output = Command::new("ip")
    .arg("addr")
    .output()
    .map_err(|e| format!("Failed to run ip addr: {e}"))?;

  let stdout = String::from_utf8_lossy(&output.stdout);
  parse_ip_addr_output(&stdout, map);
  Ok(())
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
/// ## Get default gateways (IPv4 & IPv6), keyed by outgoing interface name
///
fn get_default_gateways() -> Result<(GatewaysByInterface, GatewaysByInterface), String> {
  let ipv4_gw = get_default_gateways_by_interface(&["route"])?;
  let ipv6_gw = get_default_gateways_by_interface(&["-6", "route"])?;
  Ok((ipv4_gw, ipv6_gw))
}

type GatewaysByInterface = HashMap<String, Vec<String>>;

fn get_default_gateways_by_interface(
  args: &[&str],
) -> Result<GatewaysByInterface, String> {
  let output = Command::new("ip")
    .args(args)
    .output()
    .map_err(|e| e.to_string())?;

  Ok(parse_default_gateways(&String::from_utf8_lossy(
    &output.stdout,
  )))
}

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
  fn parse_ip_addr_output_attributes_stacked_links_to_their_own_name() {
    let mut map: HashMap<String, NetworkInfo> = ["eth0.100", "veth1a2b", "lab@one"]
      .into_iter()
      .map(|name| {
        (
          name.to_string(),
          NetworkInfo {
            description: Some(name.to_string()),
            mac_address: None,
            ipv4: vec![],
            ipv6: vec![],
            link_local_ipv6: vec![],
            ip_subnet: vec![],
            default_ipv4_gateway: vec![],
            default_ipv6_gateway: vec![],
            receive_link_speed_bps: None,
            transmit_link_speed_bps: None,
          },
        )
      })
      .collect();

    let sample = "\
3: eth0.100@eth0: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500
    inet 10.0.100.2/24 brd 10.0.100.255 scope global eth0.100
5: veth1a2b@if4: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500
    inet 172.17.0.1/16 brd 172.17.255.255 scope global veth1a2b
6: lab@one: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500
    inet 10.9.0.1/24 brd 10.9.0.255 scope global lab@one
";

    parse_ip_addr_output(sample, &mut map);

    assert_eq!(map["eth0.100"].ipv4, vec!["10.0.100.2"]);
    assert_eq!(map["veth1a2b"].ipv4, vec!["172.17.0.1"]);
    // A plain link whose own name contains `@`.
    assert_eq!(map["lab@one"].ipv4, vec!["10.9.0.1"]);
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
