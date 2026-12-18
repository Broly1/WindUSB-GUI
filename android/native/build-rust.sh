#!/usr/bin/env bash
# Cross-compiles the Rust core (android/core) into libwindusb.so for each ABI
# and puts it where Gradle packs it: app/build/rustJniLibs/<abi>/.
#
# Needs the NDK (ANDROID_NDK_HOME, or found under ANDROID_HOME/ndk, or /opt/android-ndk)
# and Rust. With rustup: `rustup target add aarch64-linux-android armv7-linux-androideabi
# x86_64-linux-android i686-linux-android`. Without rustup (distro Rust + rust-src),
# the standard library is built from source automatically (-Zbuild-std).
#
# Usage: native/build-rust.sh [release|debug] [abi ...]
set -euo pipefail

PROFILE="${1:-release}"
shift || true
ABIS=("$@")
[[ ${#ABIS[@]} -eq 0 ]] && ABIS=(arm64-v8a armeabi-v7a x86_64 x86)
MIN_API=28

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(dirname "$HERE")"
CORE="$ROOT/core"
OUT="$ROOT/app/build/rustJniLibs"

NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [[ -z "$NDK" ]]; then
    for c in "${ANDROID_HOME:-$HOME/Android/Sdk}/ndk/"* /opt/android-ndk; do
        [[ -d "$c/toolchains/llvm" ]] && NDK="$c"
    done
fi
[[ -d "$NDK/toolchains/llvm" ]] || { echo "NDK not found: set ANDROID_NDK_HOME" >&2; exit 1; }
TOOLCHAIN=$(echo "$NDK"/toolchains/llvm/prebuilt/*)


SYSROOT_LIB="$(rustc --print sysroot)/lib/rustlib"

for ABI in "${ABIS[@]}"; do
    case "$ABI" in
        arm64-v8a)   TRIPLE=aarch64-linux-android;   CLANG=aarch64-linux-android ;;
        armeabi-v7a) TRIPLE=armv7-linux-androideabi; CLANG=armv7a-linux-androideabi ;;
        x86_64)      TRIPLE=x86_64-linux-android;    CLANG=x86_64-linux-android ;;
        x86)         TRIPLE=i686-linux-android;      CLANG=i686-linux-android ;;
        *) echo "unknown ABI $ABI" >&2; exit 1 ;;
    esac
    ENVT=$(echo "$TRIPLE" | tr 'a-z-' 'A-Z_')
    export "CARGO_TARGET_${ENVT}_LINKER=$TOOLCHAIN/bin/${CLANG}${MIN_API}-clang"
    export "CC_${TRIPLE//-/_}=$TOOLCHAIN/bin/${CLANG}${MIN_API}-clang"
    export "AR_${TRIPLE//-/_}=$TOOLCHAIN/bin/llvm-ar"

    ARGS=(build --manifest-path "$CORE/Cargo.toml" --lib --target "$TRIPLE")
    [[ "$PROFILE" == release ]] && ARGS+=(--release)
    if [[ ! -d "$SYSROOT_LIB/$TRIPLE" ]]; then
        echo "== $ABI: no prebuilt std for $TRIPLE, building it from source"
        export RUSTC_BOOTSTRAP=1
        ARGS+=(-Zbuild-std=std,panic_unwind)
    fi
    echo "== cargo $ABI ($PROFILE)"
    cargo "${ARGS[@]}"
    mkdir -p "$OUT/$ABI"
    cp "$CORE/target/$TRIPLE/$PROFILE/libwindusb.so" "$OUT/$ABI/"
done
echo "Done: $OUT"
