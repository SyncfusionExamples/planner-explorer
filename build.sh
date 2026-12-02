#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Planner Explorer build script. Runs on macOS, Linux, and Windows under Git Bash (MSVC Rust toolchain).
# ./build.sh --help for usage.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

usage() {
  cat <<'EOF'
Usage: ./build.sh <command> [options]

Commands:
  core        Build the Rust core (and Swift bindings on macOS)
  mac         Build the macOS app            (macOS host only)
  windows     Build the Windows app          (Windows host only)
  tui         Build the terminal app for the host, or --target
  all         Build everything the host can build
  test        Run core, front-end unit tests and UI tests the host supports
  selftest    Run --selftest of every front end built for the host
  icons       Regenerate PNG/ICNS/ICO from assets/icon/icon.svg
  licenses    Regenerate THIRD_PARTY_LICENSES.md and run cargo deny
  clean       Remove build outputs and dist/

Options:
  --debug | --release   Build profile (default: --debug)
  --arch <x64|arm64>    Windows/Linux architecture (default: host)
  --target <triple>     Explicit Rust target for tui
  --open                Open/launch the result after building
  -h, --help            Show this help

Examples:
  ./build.sh core                       Build the core for the host
  ./build.sh mac --release --open       Build Planner Explorer.app (zipped in dist/) and launch it
  ./build.sh windows --arch arm64       Build the Windows app for Arm64 (on Windows)
  ./build.sh tui --target aarch64-unknown-linux-gnu
  ./build.sh test                       Run every test the host supports, plus cargo deny
  ./build.sh selftest                   Build and run each front end's --selftest

Outputs go to dist/<platform>-<arch>-<debug|release>/.
EOF
}

die() { echo "error: $*" >&2; exit 1; }
info() { echo "==> $*"; }

# ---------------------------------------------------------------------------------------------------------------
# Arguments

COMMAND=""
PROFILE="debug"
ARCH=""
TARGET=""
OPEN=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --debug) PROFILE="debug" ;;
    --release) PROFILE="release" ;;
    --arch) shift; ARCH="${1:-}"; [[ "$ARCH" == "x64" || "$ARCH" == "arm64" ]] || die "--arch takes x64 or arm64" ;;
    --target) shift; TARGET="${1:-}"; [[ -n "$TARGET" ]] || die "--target needs a Rust target triple" ;;
    --open) OPEN=1 ;;
    core|core-swift|mac|windows|tui|all|test|selftest|icons|licenses|clean)
      [[ -z "$COMMAND" ]] || die "only one command at a time (got $COMMAND and $1)"
      COMMAND="$1" ;;
    *) echo "Unknown argument: $1" >&2; echo >&2; usage >&2; exit 1 ;;
  esac
  shift
done
[[ -n "$COMMAND" ]] || { usage; exit 1; }

# ---------------------------------------------------------------------------------------------------------------
# Host

case "$(uname -s)" in
  Darwin) HOST="macos" ;;
  Linux) HOST="linux" ;;
  MINGW*|MSYS*|CYGWIN*) HOST="windows" ;;
  *) die "unsupported host $(uname -s)" ;;
esac
case "$(uname -m)" in
  arm64|aarch64) HOST_ARCH="arm64" ;;
  x86_64|amd64) HOST_ARCH="x64" ;;
  *) HOST_ARCH="$(uname -m)" ;;
esac
# Git Bash on Windows on Arm reports x86_64 when it runs emulated; trust PROCESSOR_ARCHITECTURE there.
if [[ "$HOST" == "windows" && "${PROCESSOR_ARCHITECTURE:-}" == "ARM64" ]]; then HOST_ARCH="arm64"; fi
ARCH="${ARCH:-$HOST_ARCH}"
CARGO_PROFILE_FLAG=()
[[ "$PROFILE" == "release" ]] && CARGO_PROFILE_FLAG=(--release)
EXE=""
[[ "$HOST" == "windows" ]] && EXE=".exe"

dist_dir() { echo "$ROOT/dist/$1-$2-$PROFILE"; }

need() {
  # need <command> <install hint>
  command -v "$1" >/dev/null 2>&1 || { echo "error: $1 is missing. Install it with:" >&2; echo "  $2" >&2; exit 1; }
}

need_target() {
  rustup target list --installed 2>/dev/null | grep -qx "$1" || { echo "error: the Rust target $1 is missing. Install it with:" >&2; echo "  rustup target add $1" >&2; exit 1; }
}

triple_for() {
  # triple_for <platform> <arch>
  case "$1-$2" in
    macos-arm64) echo "aarch64-apple-darwin" ;;
    macos-x64) echo "x86_64-apple-darwin" ;;
    windows-x64) echo "x86_64-pc-windows-msvc" ;;
    windows-arm64) echo "aarch64-pc-windows-msvc" ;;
    linux-x64) echo "x86_64-unknown-linux-gnu" ;;
    linux-arm64) echo "aarch64-unknown-linux-gnu" ;;
    *) die "no target for $1 $2" ;;
  esac
}

platform_of() {
  case "$1" in
    *apple-darwin) echo "macos" ;;
    *windows*) echo "windows" ;;
    *linux*) echo "linux" ;;
    *) die "unknown platform for $1" ;;
  esac
}

arch_of() {
  case "$1" in
    aarch64*) echo "arm64" ;;
    x86_64*) echo "x64" ;;
    *) die "unknown architecture for $1" ;;
  esac
}

# The cargo command that can build for a target from this host: plain cargo for the host's own platform,
# cargo-xwin for Windows from macOS/Linux, cargo-zigbuild for Linux from macOS.
cargo_for() {
  local triple="$1" plat; plat="$(platform_of "$triple")"
  if [[ "$plat" == "$HOST" ]]; then echo "cargo build"; return; fi
  case "$plat" in
    windows)
      need cargo-xwin "cargo install --locked cargo-xwin"
      # ring compiles its C code with clang (not clang-cl) on Arm64 Windows, so xwin must set clang-style flags.
      if [[ "$triple" == aarch64-* ]]; then echo "cargo xwin build --cross-compiler clang"; else echo "cargo xwin build"; fi ;;
    linux) need cargo-zigbuild "cargo install --locked cargo-zigbuild && brew install zig"; echo "cargo zigbuild" ;;
    *) die "can't build for $triple on a $HOST host" ;;
  esac
}

# ---------------------------------------------------------------------------------------------------------------
# Commands

build_core() {
  need cargo "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
  info "Building the Rust core ($PROFILE)"
  cargo build -p planner-core ${CARGO_PROFILE_FLAG[@]+"${CARGO_PROFILE_FLAG[@]}"}
  if [[ "$HOST" == "macos" ]]; then build_swift_bindings; fi
}

# The core as a static library with UniFFI Swift bindings, packaged as core/build/PlannerCoreFFI.xcframework.
build_swift_bindings() {
  need xcodebuild "xcode-select --install   (and install Xcode 26 or later from the App Store)"
  need_target aarch64-apple-darwin
  info "Building the core for Swift (UniFFI bindings, xcframework)"
  local target_dir="$ROOT/target/aarch64-apple-darwin/$PROFILE"
  (
    # Xcode's build environment can point the C compiler (used by ring) at the wrong SDK; use the macOS SDK.
    unset SDKROOT CFLAGS CPPFLAGS LDFLAGS
    SDKROOT="$(env -i PATH=/usr/bin:/bin /usr/bin/xcrun --sdk macosx --show-sdk-path)"
    export SDKROOT
    export MACOSX_DEPLOYMENT_TARGET=26.0
    cargo build -p planner-core --features ffi --lib --target aarch64-apple-darwin ${CARGO_PROFILE_FLAG[@]+"${CARGO_PROFILE_FLAG[@]}"}
    cargo run -q -p planner-core --features bindgen --bin uniffi-bindgen -- \
      generate --library "$target_dir/libplanner_core.dylib" --language swift --out-dir "$ROOT/core/build/gen" >/dev/null
  )
  local stage="$ROOT/core/build/stage"
  rm -rf "$stage"; mkdir -p "$stage/headers" "$ROOT/mac/Sources/Generated"
  cp "$ROOT/core/build/gen/planner_coreFFI.h" "$stage/headers/"
  cp "$ROOT/core/build/gen/planner_coreFFI.modulemap" "$stage/headers/module.modulemap"
  xcodebuild -create-xcframework -library "$target_dir/libplanner_core.a" -headers "$stage/headers" \
    -output "$stage/PlannerCoreFFI.xcframework" >/dev/null
  cmp -s "$ROOT/core/build/gen/planner_core.swift" "$ROOT/mac/Sources/Generated/PlannerCore.swift" \
    || cp "$ROOT/core/build/gen/planner_core.swift" "$ROOT/mac/Sources/Generated/PlannerCore.swift"
  local xcf="$ROOT/core/build/PlannerCoreFFI.xcframework"
  if [[ -d "$xcf" ]] && diff -rq "$stage/PlannerCoreFFI.xcframework" "$xcf" >/dev/null; then
    :
  else
    rm -rf "$xcf.old"; [[ -d "$xcf" ]] && mv "$xcf" "$xcf.old"
    mv "$stage/PlannerCoreFFI.xcframework" "$xcf"; rm -rf "$xcf.old"
  fi
  rm -rf "$stage"
}

mac_app_name() { [[ "$PROFILE" == "debug" ]] && echo "Planner Explorer Debug" || echo "Planner Explorer"; }

build_mac() {
  [[ "$HOST" == "macos" ]] || die "the macOS app can only be built on macOS (this host is $HOST)."
  need xcodegen "brew install xcodegen"
  need xcodebuild "xcode-select --install   (and install Xcode 26 or later from the App Store)"
  build_swift_bindings
  info "Generating the Xcode project"
  (cd "$ROOT/mac" && xcodegen generate -q)
  local config; [[ "$PROFILE" == "debug" ]] && config="Debug" || config="Release"
  info "Building the macOS app ($config)"
  mkdir -p "$ROOT/mac/build"
  set +e
  xcodebuild -project "$ROOT/mac/PlannerExplorer.xcodeproj" -scheme PlannerExplorer -configuration "$config" \
    -derivedDataPath "$ROOT/mac/build/DD" -destination 'platform=macOS,arch=arm64' build > "$ROOT/mac/build/xcodebuild.log" 2>&1
  local status=$?
  set -e
  if [[ $status -ne 0 ]]; then
    grep -E "error:|\*\* BUILD" "$ROOT/mac/build/xcodebuild.log" | sort -u | head -60 >&2
    die "the macOS build failed (full log: mac/build/xcodebuild.log)"
  fi
  local name; name="$(mac_app_name)"
  local out; out="$(dist_dir macos arm64)"
  mkdir -p "$out"
  rm -rf "$out/$name.app"
  ditto "$ROOT/mac/build/DD/Build/Products/$config/$name.app" "$out/$name.app"
  if [[ "$PROFILE" == "release" ]]; then
    rm -f "$out/$name.zip"
    (cd "$out" && ditto -c -k --keepParent "$name.app" "$name.zip")
    info "Built $out/$name.app and $out/$name.zip"
  else
    info "Built $out/$name.app"
  fi
  [[ $OPEN -eq 1 ]] && open "$out/$name.app"
  return 0
}

build_windows() {
  local triple; triple="$(triple_for windows "$ARCH")"
  if [[ "$HOST" != "windows" && "${PLANNER_EXPLORER_CROSS:-}" != "1" ]]; then
    die "the Windows app can only be built on Windows (this host is $HOST). Contributors can set PLANNER_EXPLORER_CROSS=1 to cross-compile with cargo-xwin."
  fi
  need_target "$triple"
  info "Building the Windows app for $triple ($PROFILE)"
  # shellcheck disable=SC2046
  $(cargo_for "$triple") -p planner-explorer-win --target "$triple" ${CARGO_PROFILE_FLAG[@]+"${CARGO_PROFILE_FLAG[@]}"}
  local out; out="$(dist_dir windows "$ARCH")"
  mkdir -p "$out"
  cp "$ROOT/target/$triple/$PROFILE/planner-explorer-win.exe" "$out/"
  # Copy the WebView2 loader next to the exe if the build produced one (it is linked statically by default).
  if [[ -f "$ROOT/target/$triple/$PROFILE/WebView2Loader.dll" ]]; then cp "$ROOT/target/$triple/$PROFILE/WebView2Loader.dll" "$out/"; fi
  info "Built $out/planner-explorer-win.exe"
  if [[ $OPEN -eq 1 && "$HOST" == "windows" ]]; then "$out/planner-explorer-win.exe" & fi
  return 0
}

build_tui() {
  local triple="${TARGET:-}"
  if [[ -z "$triple" ]]; then
    if [[ "$HOST" == "macos" ]]; then triple="aarch64-apple-darwin"; else triple="$(triple_for "$HOST" "$ARCH")"; fi
  fi
  need_target "$triple"
  local plat arch; plat="$(platform_of "$triple")"; arch="$(arch_of "$triple")"
  info "Building the terminal app for $triple ($PROFILE)"
  # shellcheck disable=SC2046
  $(cargo_for "$triple") -p planner-explorer-cli --target "$triple" ${CARGO_PROFILE_FLAG[@]+"${CARGO_PROFILE_FLAG[@]}"}
  local ext=""; [[ "$plat" == "windows" ]] && ext=".exe"
  local out; out="$(dist_dir "$plat" "$arch")"
  mkdir -p "$out"
  cp "$ROOT/target/$triple/$PROFILE/planner-explorer$ext" "$out/"
  info "Built $out/planner-explorer$ext"
  if [[ $OPEN -eq 1 && "$plat" == "$HOST" ]]; then "$out/planner-explorer$ext"; fi
  return 0
}

build_all() {
  build_core
  [[ "$HOST" == "macos" ]] && build_mac
  [[ "$HOST" == "windows" ]] && build_windows
  build_tui
  if [[ "$HOST" == "linux" ]] && rustup target list --installed | grep -qx aarch64-unknown-linux-gnu && [[ "$HOST_ARCH" == "x64" ]]; then
    TARGET="aarch64-unknown-linux-gnu" build_tui
  fi
  return 0
}

run_deny() {
  need cargo-deny "cargo install --locked cargo-deny"
  info "Checking licenses (cargo deny)"
  cargo deny check licenses bans sources
}

run_tests() {
  need cargo "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
  info "Core tests"
  cargo test -p planner-core
  info "Terminal app tests"
  cargo test -p planner-explorer-cli
  if [[ "$HOST" == "windows" ]]; then
    info "Windows app tests (unit and UI Automation)"
    build_windows
    PLANNER_EXPLORER_WIN_EXE="$(dist_dir windows "$ARCH")/planner-explorer-win.exe" cargo test -p planner-explorer-win --target "$(triple_for windows "$ARCH")" -- --test-threads=1
  fi
  if [[ "$HOST" == "macos" ]]; then
    info "MarkdownCore Swift tests"
    (cd "$ROOT/mac" && swift test 2>&1 | tail -5)
    build_swift_bindings
    need xcodegen "brew install xcodegen"
    (cd "$ROOT/mac" && xcodegen generate -q)
    info "macOS unit tests and UI tests (XCUITest)"
    mkdir -p "$ROOT/mac/build"
    set +e
    xcodebuild -project "$ROOT/mac/PlannerExplorer.xcodeproj" -scheme PlannerExplorer -configuration Debug \
      -derivedDataPath "$ROOT/mac/build/DD" -destination 'platform=macOS,arch=arm64' test > "$ROOT/mac/build/xcodebuild-test.log" 2>&1
    local status=$?
    set -e
    grep -E "Test Suite '.*' (passed|failed)|error:|\*\* TEST" "$ROOT/mac/build/xcodebuild-test.log" | tail -20
    [[ $status -eq 0 ]] || die "macOS tests failed (full log: mac/build/xcodebuild-test.log)"
  fi
  run_deny
}

run_selftests() {
  local failed=0
  info "Self-test: terminal app"
  build_tui
  local triple; if [[ "$HOST" == "macos" ]]; then triple="aarch64-apple-darwin"; else triple="$(triple_for "$HOST" "$ARCH")"; fi
  "$(dist_dir "$(platform_of "$triple")" "$(arch_of "$triple")")/planner-explorer$EXE" selftest || failed=1
  if [[ "$HOST" == "macos" ]]; then
    info "Self-test: macOS app"
    build_mac
    local name; name="$(mac_app_name)"
    "$(dist_dir macos arm64)/$name.app/Contents/MacOS/$name" --selftest || failed=1
  fi
  if [[ "$HOST" == "windows" ]]; then
    info "Self-test: Windows app"
    build_windows
    "$(dist_dir windows "$ARCH")/planner-explorer-win.exe" --selftest || failed=1
  fi
  [[ $failed -eq 0 ]] || die "a self-test failed"
  info "All self-tests passed"
}

make_icons() {
  need rsvg-convert "brew install librsvg   (Linux: sudo apt install librsvg2-bin; Windows: pacman -S mingw-w64-x86_64-librsvg)"
  need python3 "install Python 3 from https://www.python.org/downloads/"
  local src="$ROOT/assets/icon/icon.svg" small="$ROOT/assets/icon/icon-small.svg" out="$ROOT/assets/icon"
  [[ -f "$src" ]] || die "$src is missing"
  local set="$ROOT/mac/Resources/Assets.xcassets/AppIcon.appiconset"
  mkdir -p "$set" "$out/png"
  info "Rendering PNGs"
  for s in 16 20 24 32 40 48 64 128 256 512 1024; do
    if [[ $s -le 32 && -f "$small" ]]; then rsvg-convert -w $s -h $s "$small" -o "$out/png/icon_$s.png"
    else rsvg-convert -w $s -h $s "$src" -o "$out/png/icon_$s.png"; fi
  done
  cp "$out/png/icon_512.png" "$out/icon-512.png"
  for s in 16 32 64 128 256 512 1024; do cp "$out/png/icon_$s.png" "$set/icon_$s.png"; done
  cat > "$set/Contents.json" <<'JSON'
{
  "images" : [
    { "idiom" : "mac", "scale" : "1x", "size" : "16x16", "filename" : "icon_16.png" },
    { "idiom" : "mac", "scale" : "2x", "size" : "16x16", "filename" : "icon_32.png" },
    { "idiom" : "mac", "scale" : "1x", "size" : "32x32", "filename" : "icon_32.png" },
    { "idiom" : "mac", "scale" : "2x", "size" : "32x32", "filename" : "icon_64.png" },
    { "idiom" : "mac", "scale" : "1x", "size" : "128x128", "filename" : "icon_128.png" },
    { "idiom" : "mac", "scale" : "2x", "size" : "128x128", "filename" : "icon_256.png" },
    { "idiom" : "mac", "scale" : "1x", "size" : "256x256", "filename" : "icon_256.png" },
    { "idiom" : "mac", "scale" : "2x", "size" : "256x256", "filename" : "icon_512.png" },
    { "idiom" : "mac", "scale" : "1x", "size" : "512x512", "filename" : "icon_512.png" },
    { "idiom" : "mac", "scale" : "2x", "size" : "512x512", "filename" : "icon_1024.png" }
  ],
  "info" : { "author" : "xcode", "version" : 1 }
}
JSON
  info "Packing ICO and ICNS"
  python3 - "$out" <<'PY'
import struct, sys, os
out = sys.argv[1]
png = lambda s: open(os.path.join(out, "png", f"icon_{s}.png"), "rb").read()
# ICO with PNG-compressed entries (Windows Vista and later).
sizes = [16, 20, 24, 32, 40, 48, 64, 256]
data = [png(s) for s in sizes]
header = struct.pack("<HHH", 0, 1, len(sizes))
offset = 6 + 16 * len(sizes)
entries = b""
for s, d in zip(sizes, data):
    entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(d), offset)
    offset += len(d)
open(os.path.join(out, "icon.ico"), "wb").write(header + entries + b"".join(data))
# ICNS with PNG entries.
types = [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64), (b"ic13", 256), (b"ic14", 512)]
body = b"".join(t + struct.pack(">I", 8 + len(png(s))) + png(s) for t, s in types)
open(os.path.join(out, "icon.icns"), "wb").write(b"icns" + struct.pack(">I", 8 + len(body)) + body)
PY
  info "Icons written to assets/icon/ and mac/Resources/Assets.xcassets/AppIcon.appiconset/"
}

make_licenses() {
  need cargo-about "cargo install --locked cargo-about --features cli"
  info "Generating THIRD_PARTY_LICENSES.md"
  cargo about generate --workspace --features planner-core/ffi -c about.toml about.hbs -o THIRD_PARTY_LICENSES.md
  run_deny
}

clean() {
  info "Cleaning"
  cargo clean || true
  rm -rf "$ROOT/dist" "$ROOT/build" "$ROOT/core/build" "$ROOT/mac/build" "$ROOT/mac/PlannerExplorer.xcodeproj"
}

case "$COMMAND" in
  core) build_core ;;
  core-swift) [[ "$HOST" == "macos" ]] || die "core-swift is for macOS"; build_swift_bindings ;;  # Xcode's pre-build phase
  mac) build_mac ;;
  windows) build_windows ;;
  tui) build_tui ;;
  all) build_all ;;
  test) run_tests ;;
  selftest) run_selftests ;;
  icons) make_icons ;;
  licenses) make_licenses ;;
  clean) clean ;;
esac
