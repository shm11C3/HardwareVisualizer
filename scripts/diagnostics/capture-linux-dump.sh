#!/bin/sh
# Capture the Linux inputs that HardwareVisualizer's providers read, masked so
# that the capture can become a fixture in the public repository.
#
# Run from the repository root on the Linux machine to capture:
#
#   sh scripts/diagnostics/capture-linux-dump.sh
#   sudo sh scripts/diagnostics/capture-linux-dump.sh   # adds dmidecode and smartctl
#
# Options:
#   --output DIR   Write the capture to DIR. Default: tmp/linux-dump-<UTC time>.
#                  DIR must not exist yet.
#   --with-root    Run the root-only commands (dmidecode, smartctl) without
#                  being root, for an account that has been given access.
#   -h, --help     Print this text.
#
# What it captures. Each path and command is one that a provider under
# hardviz/core/src/infrastructure/providers/linux/ reads or runs:
#   sys/           /sys/class/{hwmon,drm,net,dmi}, the devices and drivers of
#                  /sys/bus/{pci,platform,hid,wmi,i2c}, and the devices,
#                  drivers and modules those link to. Symlinks keep their
#                  relative targets. PCI power/runtime_status is read first,
#                  because reading other attributes can resume a device.
#   proc/meminfo
#   dev-names.txt  the names in /dev, which smart.rs filters for disks
#   commands/      stdout and stderr of: lspci -vmm -D; ip addr; ip route;
#                  ip -6 route; and, as root, dmidecode --type memory
#                  --type 127; smartctl --scan-open -j; smartctl -a -j
#                  [-d TYPE] DEVICE for each scanned device and each /dev
#                  candidate.
#   manifest.json  distro, kernel, tool and script versions; each command's
#                  argv, exit code and output files; sysfs files that could not
#                  be read; and the masking rules.
#
# What it masks. The same value gets the same placeholder throughout one
# capture:
#   - MAC and other colon-separated hardware addresses -> 02:00:..:00:NN:NN
#     (all-zero and broadcast addresses are kept), and interface names that
#     embed a MAC (enx/wlx/wwx + 12 hex digits) -> the masked MAC's digits;
#   - IPv4 addresses in ip output -> 169.254.0.N when link-local, otherwise
#     192.0.2.N, 198.51.100.N or 203.0.113.N; IPv6 addresses -> fe80::N when
#     link-local, fd00:db8::N when unique local, otherwise 2001:db8::N.
#     Loopback, unspecified, multicast and 255.255.255.255 are kept, and so is
#     every prefix length. Subnet membership is not kept;
#   - sysfs attributes whose name contains serial, wwid, eui or nguid ->
#     MASKED-SERIAL-N, asset_tag -> MASKED-ASSET-N, uuid -> a UUID-shaped
#     placeholder; uevent keys containing SERIAL, UNIQ or UUID likewise;
#   - dmidecode Serial Number, Asset Tag and UUID;
#   - smartctl serial_number, logical_unit_id, wwn.id and eui64.ext_id;
#   - the hostname, as a whole word in contents, paths and link targets,
#     -> masked-host.
# Values that identify nothing, such as "Not Specified" or "To Be Filled By
# O.E.M.", are kept.
#
# What it refuses to do:
#   - run sudo, pkexec or any other privilege escalation;
#   - write to /sys, /proc or /dev, or open a device except through smartctl;
#   - read binary attributes (config, rom, vpd, eeprom, nvmem, edid, ...),
#     which can carry serial numbers; they are kept as empty files;
#   - read write-only attributes (bind, unbind, remove, rescan, reset, ...);
#   - write into an output directory that already exists.
# The unmasked capture only exists in a private temporary directory, which is
# removed when the script exits.

set -u

SCRIPT_VERSION=1
SCHEMA=hardwarevisualizer.linux-dump.v1
ATTR_TIMEOUT_SECONDS=2
ATTR_MAX_BYTES=65536
COMMAND_TIMEOUT_SECONDS=120
SYSFS_BUSES="pci platform hid wmi i2c"
SYSFS_CLASSES="hwmon drm net dmi"

say() {
  printf '%s\n' "$*"
}

warn() {
  printf 'warning: %s\n' "$*" >&2
}

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

usage() {
  sed -n '2,/^$/s/^# \{0,1\}//p' "$0"
}

OUTPUT=""
WITH_ROOT=0
while [ $# -gt 0 ]; do
  case $1 in
    --output)
      [ $# -ge 2 ] || die "--output needs a directory"
      OUTPUT=$2
      shift 2
      ;;
    --output=*)
      OUTPUT=${1#--output=}
      shift
      ;;
    --with-root)
      WITH_ROOT=1
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      die "unknown option: $1 (see --help)"
      ;;
  esac
done

[ "$(uname -s)" = Linux ] || die "run this on the Linux machine to capture"
for tool in awk find head readlink sed sort timeout tr; do
  command -v "$tool" > /dev/null 2>&1 || die "$tool is required"
done

if [ -z "$OUTPUT" ]; then
  OUTPUT=tmp/linux-dump-$(date -u +%Y%m%d-%H%M%S)
fi
if [ -e "$OUTPUT" ] || [ -L "$OUTPUT" ]; then
  die "$OUTPUT already exists; pass a new --output directory"
fi
PARENT=$(dirname "$OUTPUT")
if [ ! -d "$PARENT" ]; then
  # Under sudo, a parent this run creates (the default tmp/) goes to the
  # invoking user, so that the next capture does not need sudo.
  mkdir -p "$PARENT" || die "cannot create $PARENT"
  if [ "$(id -u)" -eq 0 ] && [ -n "${SUDO_UID:-}" ]; then
    chown "$SUDO_UID:${SUDO_GID:-$SUDO_UID}" "$PARENT"
  fi
fi
mkdir "$OUTPUT" || die "cannot create $OUTPUT"

if [ "$(id -u)" -eq 0 ]; then
  ROOT_PARTS=ran
  ROOT_REASON="running as root"
elif [ "$WITH_ROOT" -eq 1 ]; then
  ROOT_PARTS=ran
  ROOT_REASON="--with-root"
else
  ROOT_PARTS=skipped
  ROOT_REASON="not root and --with-root not given"
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/hardviz-linux-dump.XXXXXX") ||
  die "cannot create a temporary directory"
trap 'rm -rf "$WORK"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
RAW=$WORK/raw
mkdir -p "$RAW/commands" "$RAW/meta"
: > "$WORK/visited"
: > "$WORK/commands.jsonl"
for list in unreadable timed_out placeholders; do
  : > "$RAW/meta/$list"
done

json_str() {
  printf '"%s"' "$(printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' -e 's/	/\\t/g')"
}

# Prints the lines of a file as a JSON array.
json_lines() {
  sort -u "$1" | awk '
    { gsub(/\\/, "\\\\"); gsub(/"/, "\\\""); items[NR] = $0 }
    END {
      if (NR == 0) { printf "[]"; exit }
      printf "["
      for (i = 1; i <= NR; i++) printf "%s\n      \"%s\"", (i > 1 ? "," : ""), items[i]
      printf "\n    ]"
    }'
}

# --- sysfs -----------------------------------------------------------------

# Copies one attribute into the raw tree. Each attribute is read at most once:
# a later visit skips one that was captured or that failed.
copy_attr() {
  dest=$RAW$1
  if [ -e "$dest" ] ||
    grep -qxF "$1" "$RAW/meta/timed_out" "$RAW/meta/unreadable"; then
    return 0
  fi
  case ${1##*/} in
    bind | unbind | new_id | remove_id | remove | rescan | reset | reset_method | \
      reset_subordinate)
      return 0
      ;;
    config | rom | vpd | eeprom | nvmem | edid | bmof | gpu_metrics | \
      report_descriptor | descriptors | resource[0-9]*)
      : > "$dest"
      printf '%s\n' "$1" >> "$RAW/meta/placeholders"
      return 0
      ;;
  esac
  timeout "$ATTR_TIMEOUT_SECONDS" head -c "$ATTR_MAX_BYTES" "$1" > "$dest" 2> /dev/null
  status=$?
  if [ "$status" -eq 0 ]; then
    return 0
  fi
  rm -f "$dest"
  if [ "$status" -eq 124 ]; then
    printf '%s\n' "$1" >> "$RAW/meta/timed_out"
  else
    printf '%s\n' "$1" >> "$RAW/meta/unreadable"
  fi
}

# Recreates a symlink with the same (relative) target text.
recreate_link() {
  if [ -L "$RAW$1" ]; then
    return 0
  fi
  mkdir -p "$RAW${1%/*}"
  ln -s "$(readlink "$1")" "$RAW$1"
}

is_visited() {
  grep -qxF "$1" "$WORK/visited"
}

# Copies a directory's attributes and links, and its subdirectories down to
# the given depth. A child device has its own subsystem link and is captured
# from the class or bus that lists it, not as part of its parent. Runs in a
# subshell because sh has no local variables.
grab_dir() (
  dir=$1
  depth=$2
  # A link that stopped resolving gives an empty path: never walk from /.
  case $dir in
    /sys/?*) ;;
    *) exit 0 ;;
  esac
  if is_visited "$dir"; then
    exit 0
  fi
  printf '%s\n' "$dir" >> "$WORK/visited"
  mkdir -p "$RAW$dir"
  for entry in "$dir"/*; do
    if [ -L "$entry" ]; then
      recreate_link "$entry"
    elif [ -d "$entry" ]; then
      if [ "$depth" -gt 0 ] && [ ! -L "$entry/subsystem" ]; then
        grab_dir "$entry" $((depth - 1))
      fi
    elif [ -f "$entry" ]; then
      copy_attr "$entry"
    fi
  done
)

# Captures a device directory, its driver and the driver's module, and the
# device its `device` link names (a hwmon or DRM node's parent).
capture_device() (
  dev=$1
  case $dev in
    /sys/?*) ;;
    *) exit 0 ;;
  esac
  if is_visited "$dev"; then
    exit 0
  fi
  grab_dir "$dev" 1
  if [ -L "$dev/driver" ]; then
    grab_dir "$(readlink -f "$dev/driver")" 0
    if [ -L "$dev/driver/module" ]; then
      grab_dir "$(readlink -f "$dev/driver/module")" 0
    fi
  fi
  if [ -L "$dev/device" ]; then
    capture_device "$(readlink -f "$dev/device")"
  fi
)

# Captures every device a class or bus directory lists.
capture_listing() {
  for listed in "$1"/*; do
    if [ -L "$listed" ]; then
      recreate_link "$listed"
      target=$(readlink -f "$listed")
      if [ -d "$target" ]; then
        capture_device "$target"
      fi
    elif [ -f "$listed" ]; then
      mkdir -p "$RAW$1"
      copy_attr "$listed"
    fi
  done
}

capture_sysfs() {
  # Runtime power state first: reading another attribute of a suspended
  # device can resume it.
  for listed in /sys/bus/pci/devices/*; do
    if [ -L "$listed" ]; then
      dev=$(readlink -f "$listed")
      if [ -f "$dev/power/runtime_status" ]; then
        mkdir -p "$RAW$dev/power"
        copy_attr "$dev/power/runtime_status"
      fi
    fi
  done

  for bus in $SYSFS_BUSES; do
    if [ -d "/sys/bus/$bus" ]; then
      capture_listing "/sys/bus/$bus/devices"
      grab_dir "/sys/bus/$bus/drivers" 1
    fi
  done
  for class in $SYSFS_CLASSES; do
    if [ -d "/sys/class/$class" ]; then
      capture_listing "/sys/class/$class"
    fi
  done

  # Give each link whose target was not captured an empty target directory,
  # so that links still resolve, as the providers' checks expect.
  find "$RAW/sys" -type l | while IFS= read -r link; do
    if [ ! -e "$link" ]; then
      target=$(readlink -f "${link#"$RAW"}")
      case $target in
        /sys/*)
          if [ -d "$target" ]; then
            mkdir -p "$RAW$target"
          fi
          ;;
      esac
    fi
  done
}

# --- commands --------------------------------------------------------------

record_cmd() {
  id=$1
  status=$2
  code=$3
  shift 3
  argv=""
  for arg in "$@"; do
    argv="$argv${argv:+, }$(json_str "$arg")"
  done
  case $status in
    ran)
      timed_out=false
      if [ "$code" -eq 124 ]; then
        timed_out=true
      fi
      printf '{"id": "%s", "argv": [%s], "status": "ran", "exit_code": %s, "timed_out": %s, "stdout": "commands/%s.stdout", "stderr": "commands/%s.stderr"}\n' \
        "$id" "$argv" "$code" "$timed_out" "$id" "$id"
      ;;
    missing)
      printf '{"id": "%s", "argv": [%s], "status": "missing", "reason": "command not found"}\n' \
        "$id" "$argv"
      ;;
    skipped)
      printf '{"id": "%s", "argv": [%s], "status": "skipped", "reason": "needs root; run as root or pass --with-root"}\n' \
        "$id" "$argv"
      ;;
  esac >> "$WORK/commands.jsonl"
}

# run_cmd ID ARGV...: runs ARGV with a timeout and records it under ID.
run_cmd() {
  id=$1
  shift
  if [ -e "$RAW/commands/$id.stdout" ]; then
    return 0
  fi
  if ! command -v "$1" > /dev/null 2>&1; then
    record_cmd "$id" missing 0 "$@"
    return 0
  fi
  timeout "$COMMAND_TIMEOUT_SECONDS" "$@" < /dev/null \
    > "$RAW/commands/$id.stdout" 2> "$RAW/commands/$id.stderr"
  record_cmd "$id" ran "$?" "$@"
}

slug() {
  printf '%s' "$1" | tr -c 'A-Za-z0-9._' '-' | sed 's/^-*//'
}

# Prints "name<TAB>type" for each device of a smartctl --scan-open -j output.
smartctl_scan_devices() {
  awk '
    function value(line) {
      sub(/^[^:]*:[ \t]*"/, "", line)
      sub(/".*$/, "", line)
      return line
    }
    /"devices"[ \t]*:/ { inside = 1 }
    inside && /"name"[ \t]*:/ { name = value($0) }
    inside && /"type"[ \t]*:/ {
      if (name != "") print name "\t" value($0)
      name = ""
    }
  ' "$1"
}

# Prints "name<TAB>type" for each /dev name smart.rs falls back to.
dev_candidates() {
  awk '
    /^sd[a-z]+$/ || /^hd[a-z]$/ || /^mmcblk[0-9]+$/ { print "/dev/" $0 "\t" }
    /^nvme[0-9]+n[0-9]+$/ { print "/dev/" $0 "\tnvme" }
  ' "$1"
}

run_smartctl_devices() {
  tab=$(printf '\t')
  while IFS=$tab read -r name type; do
    if [ -n "$type" ]; then
      run_cmd "smartctl-a-$(slug "$name")-d-$(slug "$type")" smartctl -a -j -d "$type" "$name"
    else
      run_cmd "smartctl-a-$(slug "$name")" smartctl -a -j "$name"
    fi
  done
}

capture_commands() {
  run_cmd lspci lspci -vmm -D
  run_cmd ip-addr ip addr
  run_cmd ip-route ip route
  run_cmd ip-6-route ip -6 route

  if [ "$ROOT_PARTS" != ran ]; then
    record_cmd dmidecode-memory skipped 0 dmidecode --type memory --type 127
    record_cmd smartctl-scan-open skipped 0 smartctl --scan-open -j
    return 0
  fi
  run_cmd dmidecode-memory dmidecode --type memory --type 127
  run_cmd smartctl-scan-open smartctl --scan-open -j
  if [ -e "$RAW/commands/smartctl-scan-open.stdout" ]; then
    smartctl_scan_devices "$RAW/commands/smartctl-scan-open.stdout" > "$WORK/smartctl-devices"
    run_smartctl_devices < "$WORK/smartctl-devices"
    dev_candidates "$RAW/dev-names.txt" > "$WORK/smartctl-candidates"
    run_smartctl_devices < "$WORK/smartctl-candidates"
  fi
}

# --- masking ---------------------------------------------------------------

# One awk process masks every captured file, path and link target, so that a
# value gets the same placeholder everywhere. Input lines, in this order:
#   D<TAB>raw path                directory
#   L<TAB>raw path<TAB>link text  symbolic link
#   F<TAB>raw path                regular file
cat > "$WORK/mask.awk" << 'EOF'
BEGIN {
  FS = "\t"
  HH = "[0-9A-Fa-f][0-9A-Fa-f]"
  IFNAME = "(en|wl|ww)x"
  for (i = 0; i < 12; i++) IFNAME = IFNAME "[0-9a-f]"
  n = split("not specified|unknown|none|to be filled by o.e.m.|default string|not applicable|n/a|0|00000000", kept, "|")
  for (i = 1; i <= n; i++) KEEP[kept[i]] = 1
  host = tolower(host)
  if (host == "localhost") host = ""
}

function q(s,   r, i) {
  r = ""
  while ((i = index(s, "'")) > 0) {
    r = r substr(s, 1, i - 1) "'\"'\"'"
    s = substr(s, i + 1)
  }
  return "'" r s "'"
}

function keep(v) {
  return v == "" || (tolower(v) in KEEP)
}

function placeholder(kind, value,   key, n, p, groups, i) {
  key = kind SUBSEP value
  if (key in MAP) return MAP[key]
  n = ++COUNT[kind]
  if (kind == "hwaddr") {
    groups = split(value, unused, ":")
    p = "02"
    for (i = 2; i <= groups - 2; i++) p = p ":00"
    p = p sprintf(":%02x:%02x", int(n / 256) % 256, n % 256)
  } else if (kind == "ipv4") {
    if (n <= 254) p = "192.0.2." n
    else if (n <= 508) p = "198.51.100." (n - 254)
    else if (n <= 762) p = "203.0.113." (n - 508)
    else p = "10.255." int(n / 254) "." (n % 254 + 1)
  } else if (kind == "ipv4-link-local") {
    p = "169.254." int((n - 1) / 254) "." ((n - 1) % 254 + 1)
  } else if (kind == "ipv6-link-local") {
    p = sprintf("fe80::%x", n)
  } else if (kind == "ipv6-unique-local") {
    p = sprintf("fd00:db8::%x", n)
  } else if (kind == "ipv6") {
    p = sprintf("2001:db8::%x", n)
  } else if (kind == "serial") {
    p = "MASKED-SERIAL-" n
  } else if (kind == "asset") {
    p = "MASKED-ASSET-" n
  } else if (kind == "uuid") {
    p = sprintf("00000000-0000-4000-8000-%012d", n)
  } else if (kind == "smartctl-id") {
    p = "" (100000 + n)
  } else {
    p = "masked-host"
  }
  MAP[key] = p
  return p
}

function hexval(s,   v, i) {
  s = tolower(s)
  v = 0
  for (i = 1; i <= length(s); i++) v = v * 16 + index("0123456789abcdef", substr(s, i, 1)) - 1
  return v
}

function last_char(s) {
  return substr(s, length(s), 1)
}

function trivial_hwaddr(m) {
  m = tolower(m)
  gsub(/:/, "", m)
  return m ~ /^0+$/ || m ~ /^f+$/
}

# Colon-separated hardware addresses of six or more octets.
function mask_hwaddrs(s,   r, m, pre, post, groups) {
  r = ""
  while (match(s, HH "(:" HH ")+")) {
    m = substr(s, RSTART, RLENGTH)
    pre = RSTART > 1 ? substr(s, RSTART - 1, 1) : last_char(r)
    post = substr(s, RSTART + RLENGTH, 1)
    groups = split(m, unused, ":")
    if (pre !~ /[0-9A-Fa-f:]/ && post !~ /[0-9A-Fa-f:]/ && groups >= 6 && !trivial_hwaddr(m))
      m = placeholder("hwaddr", tolower(m))
    r = r substr(s, 1, RSTART - 1) m
    s = substr(s, RSTART + RLENGTH)
  }
  return r s
}

# Interface names that systemd builds from the MAC (enx001122334455).
function mask_ifnames(s,   r, m, pre, post, hex, mac, i) {
  r = ""
  while (match(s, IFNAME)) {
    m = substr(s, RSTART, RLENGTH)
    pre = RSTART > 1 ? substr(s, RSTART - 1, 1) : last_char(r)
    post = substr(s, RSTART + RLENGTH, 1)
    if (pre !~ /[A-Za-z0-9_]/ && post !~ /[A-Za-z0-9_]/) {
      hex = substr(m, 4)
      mac = substr(hex, 1, 2)
      for (i = 3; i < 12; i += 2) mac = mac ":" substr(hex, i, 2)
      mac = placeholder("hwaddr", mac)
      gsub(/:/, "", mac)
      m = substr(m, 1, 3) mac
    }
    r = r substr(s, 1, RSTART - 1) m
    s = substr(s, RSTART + RLENGTH)
  }
  return r s
}

function is_ipv4(a,   o, i) {
  if (a !~ /^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$/) return 0
  split(a, o, ".")
  for (i = 1; i <= 4; i++) if (o[i] + 0 > 255) return 0
  return 1
}

function is_ipv6(a,   g, n, i, groups, double) {
  if (a !~ /^[0-9A-Fa-f:.]+$/ || a !~ /:.*:/) return 0
  double = index(a, "::")
  if (double && index(substr(a, double + 2), "::")) return 0
  n = split(a, g, ":")
  groups = 0
  for (i = 1; i <= n; i++) {
    if (g[i] == "") continue
    if (i == n && index(g[i], ".")) {
      if (!is_ipv4(g[i])) return 0
      groups += 2
      continue
    }
    if (g[i] !~ /^[0-9A-Fa-f]+$/ || length(g[i]) > 4) return 0
    groups++
  }
  return double ? groups <= 7 : groups == 8
}

function mask_ipv4(a,   o) {
  split(a, o, ".")
  if (a == "0.0.0.0" || o[1] == 127 || (o[1] >= 224 && o[1] <= 239) || a == "255.255.255.255") return a
  if (o[1] == 169 && o[2] == 254) return placeholder("ipv4-link-local", a)
  return placeholder("ipv4", a)
}

function mask_ipv6(a,   l, first) {
  l = tolower(a)
  if (l == "::" || l == "::1") return a
  first = substr(l, 1, 2) == "::" ? 0 : hexval(substr(l, 1, index(l, ":") - 1))
  if (first >= 65280) return a
  if (first >= 65152 && first <= 65215) return placeholder("ipv6-link-local", l)
  if (first >= 64512 && first <= 65023) return placeholder("ipv6-unique-local", l)
  return placeholder("ipv6", l)
}

function mask_ip(tok,   addr, suffix, i) {
  addr = tok
  suffix = ""
  if ((i = index(addr, "/")) > 0) {
    suffix = substr(addr, i)
    addr = substr(addr, 1, i - 1)
    if (suffix !~ /^\/[0-9]+$/) return tok
  }
  if (is_ipv4(addr)) return mask_ipv4(addr) suffix
  if (is_ipv6(addr)) return mask_ipv6(addr) suffix
  return tok
}

function mask_ip_tokens(s,   r) {
  r = ""
  while (match(s, /[^ \t]+/)) {
    r = r substr(s, 1, RSTART - 1) mask_ip(substr(s, RSTART, RLENGTH))
    s = substr(s, RSTART + RLENGTH)
  }
  return r s
}

function mask_host(s,   r, i, pre, post, len) {
  r = ""
  len = length(host)
  while ((i = index(tolower(s), host)) > 0) {
    pre = i > 1 ? substr(s, i - 1, 1) : last_char(r)
    post = substr(s, i + len, 1)
    if (pre !~ /[A-Za-z0-9_.-]/ && post !~ /[A-Za-z0-9_-]/)
      r = r substr(s, 1, i - 1) placeholder("host", host)
    else
      r = r substr(s, 1, i - 1 + len)
    s = substr(s, i + len)
  }
  return r s
}

# The value after "key: " or "key=", masked unless it identifies nothing.
function mask_value(line, keylen, kind,   v) {
  v = substr(line, keylen + 1)
  sub(/[ \t]+$/, "", v)
  if (keep(v)) return line
  return substr(line, 1, keylen) placeholder(kind, v)
}

function mask_smartctl(line,   m, pre, rest, num, v) {
  if (line ~ /"(wwn|eui64)"[ \t]*:[ \t]*\{/) {
    IN_ID = 1
    return line
  }
  if (IN_ID) {
    if (match(line, /"(id|ext_id)"[ \t]*:[ \t]*[0-9]+/)) {
      pre = substr(line, 1, RSTART - 1)
      m = substr(line, RSTART, RLENGTH)
      rest = substr(line, RSTART + RLENGTH)
      num = m
      sub(/^.*:[ \t]*/, "", num)
      line = pre substr(m, 1, length(m) - length(num)) placeholder("smartctl-id", num) rest
    }
    if (index(line, "}")) IN_ID = 0
    return line
  }
  # The whole JSON string, escaped quotes included.
  if (match(line, /"(serial_number|logical_unit_id)"[ \t]*:[ \t]*"([^"\\]|\\.)*"/)) {
    pre = substr(line, 1, RSTART - 1)
    m = substr(line, RSTART, RLENGTH)
    rest = substr(line, RSTART + RLENGTH)
    v = m
    sub(/^[^:]*:[ \t]*"/, "", v)
    sub(/"$/, "", v)
    if (!keep(v)) line = pre substr(m, 1, length(m) - length(v) - 1) placeholder("serial", v) "\"" rest
  }
  return line
}

function mask_line(line, kind, keyed, base,   v, k) {
  if (keyed != "") {
    v = line
    sub(/^[ \t]+/, "", v)
    sub(/[ \t]+$/, "", v)
    if (!keep(v)) line = placeholder(keyed, v)
  } else if (base == "uevent" && match(line, /^[A-Z_]*(SERIAL|UNIQ|UUID)[A-Z_]*=/)) {
    k = substr(line, 1, RLENGTH)
    line = mask_value(line, RLENGTH, index(k, "UUID") ? "uuid" : "serial")
  } else if (kind == "dmidecode" && match(line, /^[ \t]*(Serial Number|Asset Tag|UUID):[ \t]*/)) {
    k = substr(line, 1, RLENGTH)
    line = mask_value(line, RLENGTH, index(k, "UUID") ? "uuid" : (index(k, "Asset") ? "asset" : "serial"))
  } else if (kind == "smartctl") {
    line = mask_smartctl(line)
  }
  if (kind == "ip") line = mask_ip_tokens(line)
  line = mask_ifnames(line)
  line = mask_hwaddrs(line)
  if (host != "") line = mask_host(line)
  return line
}

# Names in paths and link targets get the same mappings as file contents.
function mask_name(s) {
  s = mask_ifnames(s)
  if (host != "") s = mask_host(s)
  return s
}

function relative(p) {
  return substr(p, length(raw) + 2)
}

function out_path(p) {
  return out "/" mask_name(relative(p))
}

function flush_tree() {
  flushed = 1
  close(script)
  if (system("sh " q(script)) != 0) {
    print "error: could not create the output tree" > "/dev/stderr"
    failed = 1
    exit 1
  }
}

function mask_file(p,   rel, base, kind, keyed, dest, line, rc) {
  rel = relative(p)
  base = rel
  sub(/.*\//, "", base)
  kind = "text"
  keyed = ""
  if (rel ~ /^sys\//) {
    kind = "sysfs"
    if (base ~ /uuid/) keyed = "uuid"
    else if (base ~ /serial|wwid|eui|nguid/) keyed = "serial"
    else if (base ~ /asset_tag/) keyed = "asset"
  } else if (rel ~ /^commands\/ip-/) {
    kind = "ip"
  } else if (rel ~ /^commands\/dmidecode/) {
    kind = "dmidecode"
  } else if (rel ~ /^commands\/smartctl/) {
    kind = "smartctl"
  }
  IN_ID = 0
  dest = out_path(p)
  printf "" > dest
  while ((rc = (getline line < p)) > 0) print mask_line(line, kind, keyed, base) > dest
  close(p)
  close(dest)
  if (rc < 0) {
    print "error: could not read " p > "/dev/stderr"
    failed = 1
  }
}

$1 == "D" { print "mkdir -p " q(out_path($2)) > script; next }
$1 == "L" { print "ln -s " q(mask_name($3)) " " q(out_path($2)) > script; next }
$1 == "F" {
  if (!flushed) flush_tree()
  mask_file($2)
}

END {
  if (!flushed) flush_tree()
  for (kind in COUNT) print kind "\t" COUNT[kind] > counts
  close(counts)
  exit failed
}
EOF

mask_capture() {
  host_name=$(uname -n 2> /dev/null || true)
  {
    find "$RAW" -mindepth 1 -type d -exec printf 'D\t%s\n' {} +
    find "$RAW" -type l -exec sh -c 'for l do printf "L\t%s\t%s\n" "$l" "$(readlink "$l")"; done' sh {} +
    find "$RAW" -type f -exec printf 'F\t%s\n' {} +
  } | awk -v raw="$RAW" -v out="$OUTPUT" -v host="$host_name" \
    -v script="$WORK/tree.sh" -v counts="$WORK/mask-counts" \
    -f "$WORK/mask.awk"
}

# --- manifest --------------------------------------------------------------

tool_version() {
  if command -v "$1" > /dev/null 2>&1; then
    json_str "$(timeout 10 "$@" 2>&1 | head -n 1)"
  else
    printf 'null'
  fi
}

os_release_field() {
  if [ -r /etc/os-release ]; then
    # shellcheck disable=SC1091
    json_str "$(. /etc/os-release && eval "printf '%s' \"\${$1:-}\"")"
  else
    printf 'null'
  fi
}

mask_counts() {
  sort "$WORK/mask-counts" | awk -F '\t' '
    { items[NR] = sprintf("\"%s\": %s", $1, $2) }
    END {
      printf "{"
      for (i = 1; i <= NR; i++) printf "%s\n      %s", (i > 1 ? "," : ""), items[i]
      printf "%s}", (NR > 0 ? "\n    " : "")
    }'
}

write_manifest() {
  commands=$(awk '{ printf "%s\n    %s", (NR > 1 ? "," : ""), $0 }' "$WORK/commands.jsonl")
  cat << EOF
{
  "schema": "$SCHEMA",
  "script_version": $SCRIPT_VERSION,
  "captured_at": "$(date -u +%Y-%m-%dT%H:%M:%SZ)",
  "root_parts": {"status": "$ROOT_PARTS", "reason": "$ROOT_REASON"},
  "system": {
    "os_release": {
      "id": $(os_release_field ID),
      "version_id": $(os_release_field VERSION_ID),
      "pretty_name": $(os_release_field PRETTY_NAME)
    },
    "kernel": {
      "release": $(json_str "$(uname -r)"),
      "version": $(json_str "$(uname -v)"),
      "machine": $(json_str "$(uname -m)")
    }
  },
  "tools": {
    "lspci": $(tool_version lspci --version),
    "ip": $(tool_version ip -V),
    "dmidecode": $(tool_version dmidecode --version),
    "smartctl": $(tool_version smartctl --version)
  },
  "files": {
    "sysfs_root": "sys",
    "meminfo": "proc/meminfo",
    "dev_names": "dev-names.txt"
  },
  "sysfs": {
    "attribute_timeout_seconds": $ATTR_TIMEOUT_SECONDS,
    "attribute_max_bytes": $ATTR_MAX_BYTES,
    "unreadable": $(json_lines "$OUTPUT/meta/unreadable"),
    "timed_out": $(json_lines "$OUTPUT/meta/timed_out"),
    "binary_kept_empty": $(json_lines "$OUTPUT/meta/placeholders")
  },
  "commands": [$commands
  ],
  "masking": {
    "rules": [
      "colon-separated hardware addresses of 6+ octets -> 02:00:..:NN:NN; all-zero and broadcast kept",
      "interface names enx/wlx/wwx + 12 hex digits -> the masked MAC's digits",
      "IPv4 in ip output -> 169.254.0.N (link-local) or 192.0.2.N, 198.51.100.N, 203.0.113.N; loopback, 0.0.0.0, multicast and 255.255.255.255 kept; prefix length kept",
      "IPv6 in ip output -> fe80::N (link-local), fd00:db8::N (unique local) or 2001:db8::N; ::, ::1 and multicast kept; prefix length kept",
      "sysfs attributes named *serial*, *wwid*, *eui*, *nguid* -> MASKED-SERIAL-N; *asset_tag* -> MASKED-ASSET-N; *uuid* -> 00000000-0000-4000-8000-NNNNNNNNNNNN",
      "uevent keys containing SERIAL, UNIQ or UUID",
      "dmidecode Serial Number, Asset Tag and UUID",
      "smartctl serial_number, logical_unit_id, wwn.id and eui64.ext_id",
      "hostname as a whole word in contents, paths and link targets -> masked-host"
    ],
    "kept_values": ["", "Not Specified", "Unknown", "None", "To Be Filled By O.E.M.", "Default string", "Not Applicable", "N/A", "0", "00000000"],
    "distinct_values_masked": $(mask_counts)
  }
}
EOF
}

# --- main ------------------------------------------------------------------

say "Capturing sysfs..."
capture_sysfs
mkdir -p "$RAW/proc"
head -c 1048576 /proc/meminfo > "$RAW/proc/meminfo"
for entry in /dev/*; do
  if [ -e "$entry" ] || [ -L "$entry" ]; then
    printf '%s\n' "${entry##*/}"
  fi
done > "$RAW/dev-names.txt"

say "Running commands..."
capture_commands

say "Masking..."
mask_capture || die "masking failed; $OUTPUT is incomplete"
write_manifest > "$OUTPUT/manifest.json" ||
  die "could not write manifest.json; $OUTPUT is incomplete"
rm -rf "$OUTPUT/meta"

if [ "$(id -u)" -eq 0 ] && [ -n "${SUDO_UID:-}" ]; then
  chown -R "$SUDO_UID:${SUDO_GID:-$SUDO_UID}" "$OUTPUT"
fi

say "Wrote the Linux capture to $OUTPUT"
if [ "$ROOT_PARTS" != ran ]; then
  warn "dmidecode and smartctl were skipped. Re-run with sudo to capture them."
fi
say "Review the capture before committing it: masking covers only the values listed in manifest.json."
