# Setup behind the iproute2-5.15-netns-*.txt captures used by net_sys.rs.
#
# Captured on 2026-12-12 with iproute2 5.15.0 (Ubuntu 22.04) on the WSL2
# kernel 6.18.58.1-microsoft-standard-WSL2, inside a user network namespace,
# so no root is needed:
#
#   OUT=<dir> unshare -rnm --propagation private bash iproute2-5.15-netns-setup.sh
#
# eth0, lab@one and wg0 are dummy links named after the kinds they stand
# for; eth0.100 is a VLAN on eth0 and veth0/veth1 a veth pair, so `ip addr`
# prints them as stacked links (`eth0.100@eth0`, `veth0@veth1`).
set -e
mount -t sysfs sysfs /sys
ip link add eth0 type dummy
ip link set eth0 address 52:54:00:12:34:56
ip link add link eth0 name eth0.100 type vlan id 100
ip link add veth0 type veth peer name veth1
ip link add 'lab@one' type dummy
ip link add wg0 type dummy
for i in lo eth0 eth0.100 veth0 veth1 lab@one wg0; do ip link set "$i" up; done
ip addr add 192.168.1.42/24 dev eth0
ip -6 addr add 2001:db8::42/64 dev eth0 nodad
ip addr add 10.0.100.2/24 dev eth0.100
ip addr add 172.17.0.1/16 dev veth0
ip addr add 10.9.0.1/24 dev 'lab@one'
ip addr add 10.66.0.2/24 dev wg0
ip route add default via 192.168.1.1 dev eth0 metric 100
ip route add default via 10.0.100.1 dev eth0.100 metric 600
ip route add default dev wg0 metric 50
ip -6 route add default via fe80::1 dev eth0 metric 1024
sleep 2
ip addr > "$OUT/iproute2-5.15-netns-ip-addr.txt"
ip route > "$OUT/iproute2-5.15-netns-ip-route.txt"
ip -6 route > "$OUT/iproute2-5.15-netns-ip-6-route.txt"
# The sysfs tree the tests rebuild: name, address, and link target.
for i in /sys/class/net/*; do
  echo "$(basename "$i") $(cat "$i/address") -> $(readlink "$i")"
done > "$OUT/iproute2-5.15-netns-sys-class-net.txt"
