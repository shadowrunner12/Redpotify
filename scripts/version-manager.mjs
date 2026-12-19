#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { execSync } from 'node:child_process';

const rootDir = process.cwd();
const pkgPath = path.join(rootDir, 'package.json');
const tauriConfPath = path.join(rootDir, 'src-tauri', 'tauri.conf.json');
const cargoTomlPath = path.join(rootDir, 'src-tauri', 'Cargo.toml');
const readmePath = path.join(rootDir, 'README.md');

function parseSemver(raw) {
  const clean = String(raw || '').trim().replace(/^[vV]/, '').split('-')[0];
  const parts = clean.split('.').map((n) => Number.parseInt(n, 10));
  if (parts.length !== 3 || parts.some((n) => Number.isNaN(n) || n < 0)) {
    return null;
  }
  return parts;
}

function compareSemver(a, b) {
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] - b[i];
  }
  return 0;
}

function formatSemver([maj, min, pat]) {
  return `${maj}.${min}.${pat}`;
}

function getHighestGitTagVersion() {
  try {
    const out = execSync('git tag -l "v*"', { cwd: rootDir, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
    let best = null;
    for (const line of out.split(/\r?\n/)) {
      const parsed = parseSemver(line);
      if (parsed && (!best || compareSemver(parsed, best) > 0)) {
        best = parsed;
      }
    }
    return best;
  } catch {
    return null;
  }
}

const mode = (process.argv[2] || 'patch').trim().toLowerCase();
const customArg = (process.argv[3] || '').trim();

const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
const tauriConf = JSON.parse(fs.readFileSync(tauriConfPath, 'utf8'));
const cargoToml = fs.readFileSync(cargoTomlPath, 'utf8');

const confVer = parseSemver(tauriConf.version) || parseSemver(pkg.version) || [1, 0, 0];
const tagVer = getHighestGitTagVersion();
const baseVer = tagVer && compareSemver(tagVer, confVer) > 0 ? tagVer : confVer;

let nextTuple;
if (mode === 'patch') {
  nextTuple = [baseVer[0], baseVer[1], baseVer[2] + 1];
} else if (mode === 'minor') {
  nextTuple = [baseVer[0], baseVer[1] + 1, 0];
} else if (mode === 'major') {
  nextTuple = [baseVer[0] + 1, 0, 0];
} else if (mode === 'current') {
  nextTuple = confVer;
} else if (mode === 'custom') {
  nextTuple = parseSemver(customArg);
  if (!nextTuple) {
    console.error(`Invalid custom version '${customArg}'. Expected X.Y.Z (e.g. 1.2.0).`);
    process.exit(1);
  }
} else {
  nextTuple = parseSemver(mode);
  if (!nextTuple) {
    console.error(`Unknown bump mode '${mode}'. Use patch, minor, major, current, or X.Y.Z.`);
    process.exit(1);
  }
}

const nextVersion = formatSemver(nextTuple);

pkg.version = nextVersion;
fs.writeFileSync(pkgPath, JSON.stringify(pkg, null, 2) + '\n', 'utf8');

tauriConf.version = nextVersion;
fs.writeFileSync(tauriConfPath, JSON.stringify(tauriConf, null, 2) + '\n', 'utf8');

const updatedCargo = cargoToml.replace(
  /(\[package\][\s\S]*?\nversion\s*=\s*")([^"]+)(")/,
  `$1${nextVersion}$3`
);
fs.writeFileSync(cargoTomlPath, updatedCargo, 'utf8');

if (fs.existsSync(readmePath)) {
  const readme = fs.readFileSync(readmePath, 'utf8');
  const updatedReadme = readme.replace(/^#\s*Redpotify\s+v[0-9]+\.[0-9]+\.[0-9]+/m, `# Redpotify v${nextVersion}`);
  fs.writeFileSync(readmePath, updatedReadme, 'utf8');
}

console.log(nextVersion);
