#!/usr/bin/env bash
set -euo pipefail

usage() {
    printf 'Usage: ./build.sh [desktop]\n\nBuilds local desktop release artifacts; does not install, sign, publish or deploy.\n'
}
if [[ $# -gt 1 ]]; then usage >&2; exit 2; fi
case "${1-desktop}" in
    -h|--help) usage; exit 0 ;;
    desktop) ;;
    *) usage >&2; exit 2 ;;
esac

root="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd -- "$root"
case "${CARGO_BUILD_TARGET:-}" in
    *-windows-*) platform=Windows ;;
    *-apple-darwin) platform=Darwin ;;
    *-linux-*) platform=Linux ;;
    '') if [[ ${OS:-} == Windows_NT ]]; then platform=Windows; else platform=$(uname -s); fi ;;
    *) printf 'Unsupported desktop build target.\n' >&2; exit 2 ;;
esac
suffix=''
programs=(heresia heresia-ui heresia-wasm-host heresia-wasm-canvas-host heresia-native-host heresia-store-fetch)
packages=(-p heresia-app -p heresia-ui -p heresia-store-fetch)
case "$platform" in
    Windows) programs+=(heresia-open-key); suffix='.exe' ;;
    Linux) programs+=(heresia-diag); packages+=(-p heresia-diag) ;;
    Darwin) ;;
    *) printf 'Unsupported desktop build host.\n' >&2; exit 2 ;;
esac
bins=()
for program in "${programs[@]}"; do
    bins+=(--bin "$program")
done
CARGO_ENCODED_RUSTFLAGS="$(python3 scripts/release_paths.py)"
export CARGO_ENCODED_RUSTFLAGS
cargo build --release --locked "${packages[@]}" "${bins[@]}"

output="${CARGO_TARGET_DIR:-${CARGO_BUILD_TARGET_DIR:-target}}"
case "$output" in
    /*|[[:alpha:]]:/*|[[:alpha:]]:\\*) ;;
    *) output="$root/$output" ;;
esac
if [[ -n ${CARGO_BUILD_TARGET:-} ]]; then
    target="${CARGO_BUILD_TARGET##*/}"
    output="${output%/}/${target%.json}"
fi
for program in "${programs[@]}"; do
    printf '%s/release/%s%s\n' "${output%/}" "$program" "$suffix"
done
