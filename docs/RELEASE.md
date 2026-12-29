# Release Build & Local Install

How to produce and install the macOS release build. This is the local, single-machine
workflow; it is not a public distribution process.

**Status:** verified and installed locally on 2026-12-06 (version 0.1.0, Apple Silicon).
The latest rebuild includes PLAN-V2 (follow-up conversation, rich live context, optional
Codex/Claude Code providers, OpenRouter OAuth, shared web research).

## Artifacts

| Artifact | Path |
| --- | --- |
| App bundle | `src-tauri/target/release/bundle/macos/OnlyLeague.app` |
| Disk image | `src-tauri/target/release/bundle/dmg/OnlyLeague_0.1.0_aarch64.dmg` |
| Installed app | `/Applications/OnlyLeague.app` |

- Bundle ID: `com.onlyleague.app`
- Architecture: `arm64` (Apple Silicon, thin binary — not universal)
- Signing: ad-hoc (`Signature=adhoc`, `TeamIdentifier=not set`)
- Approx. sizes: app 6.9 MiB, DMG 2.8 MiB

## Build

Prerequisites: macOS, Xcode Command Line Tools, a Rust stable toolchain, Node.js + `pnpm`.

```bash
pnpm install
pnpm app:build
```

`app:build` runs `PATH="$HOME/.cargo/bin:$PATH" tauri build`. Tauri first runs
`beforeBuildCommand` (`pnpm build`, i.e. `tsc && vite build`), then compiles the Rust release
binary and bundles the `.app` and `.dmg`. First release compile is roughly 3 minutes on this
machine; later builds are much faster.

### Known build warning

The release link step prints:

```
warning: stripping debug info with `rust-objcopy` failed: signal: 6 (SIGABRT)
Library not loaded: @rpath/libLLVM.dylib
```

This is a toolchain warning (the installed `rust-objcopy` cannot locate `libLLVM.dylib`), not an
app failure. The binary still links, bundles, and runs. The only effect is that debug info is
not stripped, so the binary is slightly larger. There is no functional impact for local testing.

## Install / update

Quit the running copy first, then replace and re-sign:

```bash
APP="src-tauri/target/release/bundle/macos/OnlyLeague.app"

pkill -f "OnlyLeague.app/Contents/MacOS/onlyleague" 2>/dev/null || true
rm -rf "/Applications/OnlyLeague.app"
ditto "$APP" "/Applications/OnlyLeague.app"
codesign --force --deep --sign - "/Applications/OnlyLeague.app"
xattr -dr com.apple.quarantine "/Applications/OnlyLeague.app" 2>/dev/null || true
open "/Applications/OnlyLeague.app"
```

`ditto` preserves the bundle structure and metadata better than `cp -R`. The ad-hoc
`codesign` replaces whatever signature Tauri produced.

## Verify

```bash
pgrep -fl "OnlyLeague.app/Contents/MacOS/onlyleague"   # process is alive
codesign -dv "/Applications/OnlyLeague.app" 2>&1 | head  # Signature=adhoc
file "/Applications/OnlyLeague.app/Contents/MacOS/onlyleague"  # Mach-O arm64
security find-generic-password -a openrouter -s onlyleague >/dev/null && echo key-present
```

`spctl --assess --type execute "/Applications/OnlyLeague.app"` reports **rejected** for an
ad-hoc signature. That is expected and not a failure: the app was built locally and has no
quarantine attribute, so Gatekeeper does not block it on this machine.

## Runtime behavior

- The release build starts **hidden in the menu bar** (`visible: false`, `skipTaskbar: true`).
  Show the panel with the tray icon or **⌘⇧L**.
- It uses the **same bundle ID** as the dev build, so it shares
  `~/Library/Application Support/com.onlyleague.app/` (settings, caches) and the Keychain entry
  (`service: onlyleague`, `account: openrouter`). No re-connect is needed if the key is present.
- The configured model comes from `settings.json`; it may differ from the code default
  (`deepseek/deepseek-v4.1-flash-1017`). Check **Settings** after installing. Web search is a
  model-agnostic OpenRouter server tool, but the default DeepSeek model is the one exercised by
  the live tests. Optional providers (ChatGPT/Codex, Claude Code) use their installed local
  logins and do not need a key in the app.
- Quit from the menu-bar menu, or `pkill -f "OnlyLeague.app/Contents/MacOS/onlyleague"`.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| Nothing appears after launch | Look for the menu-bar icon or press ⌘⇧L; confirm the process with `pgrep` |
| Finder says the app is damaged/blocked | Right-click → **Open**, or re-run the ad-hoc `codesign` and `xattr -dr com.apple.quarantine` steps |
| Old build still running | `pkill -f "OnlyLeague.app/Contents/MacOS/onlyleague"` before replacing |
| AI requests fail | Settings → AI provider status; verify the key/login and model slug |
| `ditto`/`open` permission errors | Ensure `/Applications` is writable; the admin user normally has write access |

## Distribution caveat

Ad-hoc signing is suitable **only for this Mac**. Public distribution would require a Developer
ID certificate, notarization, and stapling. The DMG is produced for convenience, but it is not
notarized. See [COMPLIANCE.md §9](COMPLIANCE.md#9-distribution).
