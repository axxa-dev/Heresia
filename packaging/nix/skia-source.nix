# Offline source tree for the bindings' SKIA_SOURCE_DIR entry point.
{ pkgs, lockFile }:
let
  pins = builtins.fromJSON (builtins.readFile lockFile);
  fetch = name: pin: pkgs.fetchzip {
    url = pin.archive;
    inherit (pin) hash;
    name = "${name}-${builtins.substring 0 12 pin.rev}";
    stripRoot = pin.stripComponents == 1;
    extension = "tar.gz";
  };
  main = fetch "skia" pins.source;
  extract = path: pin: let
    name = builtins.baseNameOf path;
    download = fetch name pin;
  in ''
    mkdir -p "$out/${path}"
    cp -R ${download}/. "$out/${path}/"
  '';
in pkgs.runCommand "skia-source-${builtins.substring 0 12 pins.source.rev}" {} ''
  mkdir -p "$out"
  cp -R ${main}/. "$out/"
  chmod -R u+w "$out"
  echo '${pins.depsSha256}  '"$out/DEPS" | sha256sum -c -
  ${pkgs.lib.concatStringsSep "\n" (pkgs.lib.mapAttrsToList extract pins.externals)}
''
