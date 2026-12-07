#!/usr/bin/env node
// Checks that every file a release commit bumps names the same version.
// The v0.1.53 release left package-lock.json at 0.1.52: nothing updated it,
// and the next unrelated `npm install` carried the fix. Run with
// `npm run check:versions`; release.yml runs it before building a tag.
//
// It reads Cargo.toml as text, within its [workspace.package] table only,
// so a reshaped file fails loudly rather than matching a crate's version.

import { readFileSync } from "node:fs";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const json = (path) => JSON.parse(read(path));

const pkg = json("package.json");
const lock = json("package-lock.json");
const tauri = json("src-tauri/tauri.conf.json");
const cargo = read("src-tauri/Cargo.toml");

// The [workspace.package] table runs to the next table header.
const table = cargo.match(/^\[workspace\.package\]\n((?:(?!\[).*\n)*)/m)?.[1];
const cargoVersion = table?.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
if (!cargoVersion) {
  console.error("check-versions: found no version in src-tauri/Cargo.toml's [workspace.package]");
  process.exit(2);
}

const fields = [
  ["package.json", "version", pkg.version],
  ["package-lock.json", "version", lock.version],
  ["package-lock.json", 'packages[""].version', lock.packages?.[""]?.version],
  ["src-tauri/tauri.conf.json", "version", tauri.version],
  ["src-tauri/Cargo.toml", "[workspace.package] version", cargoVersion],
];

const versions = new Set(fields.map(([, , value]) => value));
if (versions.size === 1) {
  console.log(`versions agree: ${fields[0][2]}`);
  process.exit(0);
}
console.error("Versions disagree:");
for (const [file, field, value] of fields) console.error(`  ${file} ${field}: ${value}`);
process.exit(1);
