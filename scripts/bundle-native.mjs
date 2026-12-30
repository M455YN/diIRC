// Builds the native client and puts it where `src-tauri/tauri.native.conf.json` takes it from.
// Run by `npm run tauri build -- --config src-tauri/tauri.native.conf.json`.
import { execFileSync } from 'child_process';
import { copyFileSync, mkdirSync } from 'fs';

const triple = process.env.TAURI_ENV_TARGET_TRIPLE;
if (!triple) throw new Error('Run this through `tauri build`, which tells for which system it builds.');
const exe = triple.includes('windows') ? '.exe' : '';
execFileSync('cargo', ['build', '--release', '--manifest-path', 'native/Cargo.toml'], { stdio: 'inherit' });
mkdirSync('src-tauri/binaries', { recursive: true });
copyFileSync(`native/target/release/luna-native${exe}`, `src-tauri/binaries/luna-native-${triple}${exe}`);
