#!/usr/bin/env node
// Turn a Linux hardware capture into a test fixture that every platform can
// check out.
//
//   node scripts/diagnostics/linux-capture-to-fixture.mjs CAPTURE.tar.gz OUT_DIR
//
// CAPTURE.tar.gz is the archived output of capture-linux-dump.sh. It is read
// directly, so the capture never has to be extracted: its sysfs paths contain
// colons and symlinks, which a Windows checkout cannot hold.
//
// OUT_DIR receives:
//   capture.json      the sysfs and procfs files the Linux providers read, as
//                     text keyed by path, the symlinks among them with their
//                     relative targets, the /dev names, and each command with
//                     its argv, exit code and output files.
//   commands/*.stdout the command outputs, and each non-empty *.stderr.
//
// Only the parts the providers read are kept: /sys/class/{drm,hwmon,net,dmi}
// with the devices they link to, and the identity files of every PCI
// function. Read the result before committing it. The capture script masks
// identifiers, and this script only selects; it masks nothing more.
//
// Rust tests rebuild the tree in a temporary directory with
// crate::infrastructure::providers::linux::captured.

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, posix } from "node:path";
import { gunzipSync } from "node:zlib";

const FIXTURE_SCHEMA = "hardwarevisualizer.linux-fixture.v1";
const CAPTURE_SCHEMA = "hardwarevisualizer.linux-dump.v1";

// Subtrees walked in full, following the symlinks in them once.
const ROOTS = [
  "sys/class/drm",
  "sys/class/hwmon",
  "sys/class/net",
  "sys/class/dmi",
];

// Entries that lead away from the device being read: kept when they are
// symlinks, never walked into.
const NOT_WALKED = [
  "subsystem",
  "driver",
  "firmware_node",
  "module",
  "iommu",
  "iommu_group",
  "of_node",
  "ip_discovery",
  "queues",
  "msi_irqs",
  "phy80211",
  "ieee80211",
];
const NOT_WALKED_PREFIXES = ["i2c-", "consumer:", "supplier:"];

// The identity files read from every PCI function under /sys/bus/pci/devices.
const PCI_IDENTITY = [
  "class",
  "vendor",
  "device",
  "subsystem_vendor",
  "subsystem_device",
  "revision",
  "power/runtime_status",
];

const MAX_LINK_HOPS = 40;

// The output files capture-linux-dump.sh names in manifest.json.
const COMMAND_OUTPUT =
  /^commands\/[A-Za-z0-9][A-Za-z0-9._-]*\.(stdout|stderr)$/;

function usage(message) {
  if (message) console.error(message);
  console.error(
    "usage: node scripts/diagnostics/linux-capture-to-fixture.mjs CAPTURE.tar.gz OUT_DIR",
  );
  process.exit(2);
}

/** Read a gzipped tar into a map from path (without the top directory) to entry. */
function readTar(file) {
  const data = gunzipSync(readFileSync(file));
  const entries = new Map();
  let offset = 0;
  let longName = null;
  let longLink = null;
  let pax = {};

  const text = (start, length) => {
    const raw = data.subarray(start, start + length);
    const end = raw.indexOf(0);
    return raw.subarray(0, end === -1 ? raw.length : end).toString("utf8");
  };

  while (offset + 512 <= data.length) {
    const header = data.subarray(offset, offset + 512);
    if (header.every((byte) => byte === 0)) break;

    const start = offset;
    const size = Number.parseInt(text(start + 124, 12).trim() || "0", 8);
    const type = String.fromCharCode(header[156] || 48);
    const body = data.subarray(start + 512, start + 512 + size);
    offset += 512 + Math.ceil(size / 512) * 512;

    if (type === "L") {
      longName = body.toString("utf8").replace(/\0+$/, "");
      continue;
    }
    if (type === "K") {
      longLink = body.toString("utf8").replace(/\0+$/, "");
      continue;
    }
    if (type === "x") {
      pax = parsePax(body);
      continue;
    }
    if (type === "g") continue;

    const prefix = text(start + 345, 155);
    const shortName = text(start, 100);
    const name =
      pax.path ?? longName ?? (prefix ? `${prefix}/${shortName}` : shortName);
    const link = pax.linkpath ?? longLink ?? text(start + 157, 100);
    longName = null;
    longLink = null;
    pax = {};

    // Drop the capture's own top directory.
    const path = name.replace(/\/+$/, "").split("/").slice(1).join("/");
    if (!path) continue;

    if (type === "0" || type === "\0" || type === "7") {
      entries.set(path, { type: "file", content: Buffer.from(body) });
    } else if (type === "2") {
      entries.set(path, { type: "link", target: link });
    } else if (type === "5") {
      entries.set(path, { type: "dir" });
    }
  }
  return entries;
}

function parsePax(body) {
  const records = {};
  let rest = body.toString("utf8");
  while (rest.length > 0) {
    const space = rest.indexOf(" ");
    if (space === -1) break;
    const length = Number.parseInt(rest.slice(0, space), 10);
    if (!length) break;
    const record = rest.slice(space + 1, length - 1);
    const equals = record.indexOf("=");
    records[record.slice(0, equals)] = record.slice(equals + 1);
    rest = rest.slice(length);
  }
  return records;
}

/** Index the children of every directory. */
function childrenOf(entries) {
  const children = new Map();
  for (const path of entries.keys()) {
    const parent = posix.dirname(path);
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent).push(posix.basename(path));
  }
  for (const list of children.values()) list.sort();
  return children;
}

/** Resolve every symlink in `path` within the capture. */
function resolve(entries, path) {
  let parts = path.split("/");
  const resolved = [];
  let hops = 0;
  while (parts.length > 0) {
    const part = parts.shift();
    if (part === "" || part === ".") continue;
    if (part === "..") {
      resolved.pop();
      continue;
    }
    const candidate = [...resolved, part].join("/");
    const entry = entries.get(candidate);
    if (entry?.type === "link") {
      if (++hops > MAX_LINK_HOPS) return null;
      parts = [...entry.target.split("/"), ...parts];
      continue;
    }
    resolved.push(part);
  }
  return resolved.join("/");
}

function isWalked(name) {
  return (
    !NOT_WALKED.includes(name) &&
    !NOT_WALKED_PREFIXES.some((prefix) => name.startsWith(prefix))
  );
}

/**
 * The `device` link of a DRM card is followed: the GPU's vendor, usage, VRAM
 * and hwmon are read through it. Other `device` links lead to parents that
 * the providers do not read.
 */
function followsLink(path) {
  const name = posix.basename(path);
  if (name !== "device") return isWalked(name);
  return /(^|\/)card\d+$/.test(posix.dirname(path));
}

function select(entries) {
  const children = childrenOf(entries);
  const files = new Map();
  const links = new Map();
  const visited = new Set();

  const walk = (path, follow) => {
    if (visited.has(path)) return;
    visited.add(path);
    const entry = entries.get(path);
    if (!entry) return;

    if (entry.type === "file") {
      files.set(path, entry.content);
      return;
    }
    if (entry.type === "link") {
      links.set(path, entry.target);
      if (!follow) return;
      const target = resolve(entries, path);
      if (target && entries.get(target)?.type === "dir") walkDir(target);
      return;
    }
    walkDir(path);
  };

  const walkDir = (path) => {
    if (visited.has(`${path}/`)) return;
    visited.add(`${path}/`);
    for (const name of children.get(path) ?? []) {
      const child = `${path}/${name}`;
      const entry = entries.get(child);
      if (entry?.type === "dir" && !isWalked(name)) continue;
      walk(child, entry?.type === "link" && followsLink(child));
    }
  };

  for (const root of ROOTS) {
    for (const name of children.get(root) ?? []) walk(`${root}/${name}`, true);
  }

  // Every PCI function, for the NVML and lspci lookups by address.
  for (const name of children.get("sys/bus/pci/devices") ?? []) {
    const link = `sys/bus/pci/devices/${name}`;
    const entry = entries.get(link);
    if (entry?.type !== "link") continue;
    links.set(link, entry.target);
    const device = resolve(entries, link);
    if (!device) continue;
    for (const file of PCI_IDENTITY) {
      const path = `${device}/${file}`;
      if (entries.get(path)?.type === "file")
        files.set(path, entries.get(path).content);
    }
    const driver = `${device}/driver`;
    if (entries.get(driver)?.type === "link")
      links.set(driver, entries.get(driver).target);
  }

  if (entries.get("proc/meminfo")?.type === "file") {
    files.set("proc/meminfo", entries.get("proc/meminfo").content);
  }
  return { files, links };
}

/** The file as text, or null when it holds binary data. */
function asText(content) {
  const text = content.toString("utf8");
  if (text.includes("\0") || !Buffer.from(text, "utf8").equals(content))
    return null;
  return text;
}

function sorted(map, value = (v) => v) {
  return Object.fromEntries(
    [...map.keys()].sort().map((key) => [key, value(map.get(key), key)]),
  );
}

function main() {
  const [capture, out] = process.argv.slice(2);
  if (!capture || !out) usage();
  if (existsSync(out)) usage(`${out} already exists`);

  const entries = readTar(capture);
  const manifestEntry = entries.get("manifest.json");
  if (manifestEntry?.type !== "file") usage(`${capture} has no manifest.json`);
  const manifest = JSON.parse(manifestEntry.content.toString("utf8"));
  if (manifest.schema !== CAPTURE_SCHEMA)
    usage(`unsupported capture schema ${manifest.schema}`);

  const { files, links } = select(entries);

  // A binary attribute the capture did not recognize is left out: the
  // providers read none, and it can carry identifiers.
  const texts = new Map();
  const binary = [];
  for (const [path, content] of files) {
    const text = asText(content);
    if (text === null) binary.push(path);
    else texts.set(path, text);
  }
  binary.sort();
  for (const path of binary) console.warn(`left out binary file ${path}`);

  const dev = entries.get("dev-names.txt");
  const devNames =
    dev?.type === "file"
      ? dev.content.toString("utf8").split("\n").filter(Boolean).sort()
      : [];

  mkdirSync(join(out, "commands"), { recursive: true });
  const commands = {};
  for (const command of manifest.commands ?? []) {
    const record = { argv: command.argv, status: command.status };
    if (command.status === "ran") {
      record.exit_code = command.exit_code;
      record.timed_out = command.timed_out;
      for (const stream of ["stdout", "stderr"]) {
        // A capture can come from someone else's machine: write only plain
        // file names under commands/, never a path that leaves OUT_DIR.
        if (command[stream] === undefined) continue;
        if (!COMMAND_OUTPUT.test(command[stream])) {
          usage(`unexpected ${stream} path ${JSON.stringify(command[stream])}`);
        }
        const entry = entries.get(command[stream]);
        if (entry?.type !== "file" || entry.content.length === 0) continue;
        writeFileSync(join(out, command[stream]), entry.content);
        record[stream] = command[stream];
      }
    }
    commands[command.id] = record;
  }

  const fixture = {
    schema: FIXTURE_SCHEMA,
    capture: {
      schema: manifest.schema,
      script_version: manifest.script_version,
      captured_at: manifest.captured_at,
      system: manifest.system,
      tools: manifest.tools,
      masking: manifest.masking?.rules,
    },
    dev: devNames,
    commands,
    binary_left_out: binary,
    links: sorted(links),
    files: sorted(texts),
  };
  writeFileSync(
    join(out, "capture.json"),
    `${JSON.stringify(fixture, null, 2)}\n`,
  );
  console.log(
    `${texts.size} files, ${links.size} links, ${Object.keys(commands).length} commands -> ${out}`,
  );
}

main();
