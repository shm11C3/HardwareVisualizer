use std::collections::HashMap;
use std::net::IpAddr;
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;

use crate::models::hardware::NetworkInfo;

// `ip addr` writes a stacked link as `name@parent` (`eth0.100@eth0`,
// `veth1a2b@if4`); only `name` is the `/sys/class/net` entry.
static IFACE_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
  Regex::new(r"^\d+:\s+([^\s:@]+)(?:@[^\s:]+)?:").expect("valid ip addr regex")
});

///
/// ## Get network information
///
pub fn get_network_info() -> Result<Vec<NetworkInfo>, String> {
  let mut interfaces = collect_interfaces_with_mac()?;
  populate_ip_addresses(&mut interfaces)?;
  let (ipv4_gw, ipv6_gw) = get_default_gateways()?;

  for net in interfaces.values_mut() {
    net.default_ipv4_gateway = ipv4_gw.clone();
    net.default_ipv6_gateway = ipv6_gw.clone();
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
/// ## Get default gateways (IPv4 & IPv6)
///
fn get_default_gateways() -> Result<(Vec<String>, Vec<String>), String> {
  let ipv4_gw = get_default_gateway("ip route", 2)?;
  let ipv6_gw = get_default_gateway("ip -6 route", 2)?;
  Ok((ipv4_gw, ipv6_gw))
}

fn get_default_gateway(cmd: &str, ip_pos: usize) -> Result<Vec<String>, String> {
  let parts: Vec<&str> = cmd.split_whitespace().collect();
  let output = Command::new(parts[0])
    .args(&parts[1..])
    .output()
    .map_err(|e| e.to_string())?;

  let text = String::from_utf8_lossy(&output.stdout);
  Ok(
    text
      .lines()
      .filter(|l| l.starts_with("default via "))
      .filter_map(|line| line.split_whitespace().nth(ip_pos))
      .map(|s| s.to_string())
      .collect(),
  )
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
    let mut map: HashMap<String, NetworkInfo> = ["eth0.100", "veth1a2b"]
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
";

    parse_ip_addr_output(sample, &mut map);

    assert_eq!(map["eth0.100"].ipv4, vec!["10.0.100.2"]);
    assert_eq!(map["veth1a2b"].ipv4, vec!["172.17.0.1"]);
  }
}
