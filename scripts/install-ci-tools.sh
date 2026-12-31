#!/bin/sh
set -eu
# Installs the named Cargo tools on a hosted runner from the archives their projects publish, each compared with the digest
# pinned here before it is unpacked. Compiling them took seven of the ten minutes of the Linux gate. A tool's version and
# digest change here and nowhere else.
case $(uname -s) in
  Linux) system=linux ;;
  Darwin) system=macos ;;
  MINGW*|MSYS*) system=windows ;;
  *) echo "install-ci-tools: unsupported system" >&2; exit 1 ;;
esac
bin=$HOME/.cargo/bin
mkdir -p "$bin"
for tool in "$@"; do
  nextest=https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.140/cargo-nextest-0.9.140
  case $tool:$system in
    cargo-audit:linux) # 0.22.2
      url=https://github.com/rustsec/rustsec/releases/download/cargo-audit%2Fv0.22.2/cargo-audit-x86_64-unknown-linux-gnu-v0.22.2.tgz
      digest=ab28a1bdb54db4d5d8ad5981cf1f959410370b3d28250dbd35f6a44248620e39 ;;
    cargo-deny:linux) # 0.20.2
      url=https://github.com/EmbarkStudios/cargo-deny/releases/download/0.20.2/cargo-deny-0.20.2-x86_64-unknown-linux-musl.tar.gz
      digest=9f12ed4c49936e09b48bf862b595cde2fe64fcbd9d74dfacac6131ca824c8d5f ;;
    cargo-ndk:linux) # 4.1.2
      url=https://github.com/bbqsrc/cargo-ndk/releases/download/v4.1.2/cargo-ndk-x86_64-unknown-linux-gnu-v4.1.2.tgz
      digest=9451622c4567e8abb2c8005001855e32901c0b716ccdd3a173a4375fd03426e1 ;;
    cargo-nextest:linux) # 0.9.140
      url=$nextest-x86_64-unknown-linux-gnu.tar.gz
      digest=4ee9aaa0d0171a985a5d0eb735b87355894c1c455972e9674fb9fdbd1387c9a3 ;;
    cargo-nextest:macos)
      url=$nextest-universal-apple-darwin.tar.gz
      digest=58e0a722f9444078fab447783f322acf15a2a771ba785b3fbbe8bacda31c3df9 ;;
    cargo-nextest:windows)
      url=$nextest-x86_64-pc-windows-msvc.tar.gz
      digest=b75c287b89df1fbfe033a98df058a94cd1f5119dab6ff56e4916e5a1597c7ac9 ;;
    *) echo "install-ci-tools: no pinned archive of $tool for $system" >&2; exit 1 ;;
  esac
  program=$tool
  if [ "$system" = windows ]; then program=$tool.exe; fi
  folder=$(mktemp -d)
  curl --fail --location --silent --show-error --retry 3 --output "$folder/archive" "$url"
  if command -v sha256sum >/dev/null; then sum=$(sha256sum < "$folder/archive"); else sum=$(shasum -a 256 < "$folder/archive"); fi
  [ "${sum%% *}" = "$digest" ] || { echo "install-ci-tools: $tool does not have the pinned digest" >&2; exit 1; }
  tar -xzf "$folder/archive" -C "$folder"
  find "$folder" -type f -name "$program" -exec cp {} "$bin/$program" \;
  chmod 755 "$bin/$program"
  # cargo-ndk is several programs, which call each other.
  if [ "$tool" = cargo-ndk ]; then find "$folder" -type f -name 'cargo-ndk-*' -perm -u+x -exec install -m 755 {} "$bin/" \;; fi
  rm -rf "$folder"
done
