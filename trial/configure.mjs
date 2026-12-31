// Makes this build trust the key of the trial, and allows an address without TLS.
import { readFileSync, writeFileSync } from "node:fs";
const path = "hardviz/app/tauri.conf.json";
const config = JSON.parse(readFileSync(path, "utf8"));
config.plugins.updater.pubkey = readFileSync(process.argv[2], "utf8").trim();
config.plugins.updater.dangerousInsecureTransportProtocol = true;
writeFileSync(path, JSON.stringify(config, null, 2));
