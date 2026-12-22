# Repackage the audited Linux files staged by dev.sh; not a build from source.
{ pkgs, sourceRoot, artifactRoot }:
let
  libraries = with pkgs; [ stdenv.cc.cc.lib openssl dbus fontconfig freetype libGL vulkan-loader
    wayland libxkbcommon libx11 libxcursor libxi libxrandr libxcb ];
  installDesktop = import ./install-desktop.nix { inherit sourceRoot; };
  version = (builtins.fromTOML (builtins.readFile (sourceRoot + "/Cargo.toml"))).workspace.package.version;
in pkgs.stdenvNoCC.mkDerivation {
  pname = "heresia";
  inherit version;
  src = artifactRoot;
  nativeBuildInputs = with pkgs; [ autoPatchelfHook makeWrapper ];
  buildInputs = libraries;
  dontConfigure = true;
  dontBuild = true;
  installPhase = ''
    runHook preInstall
    for program in heresia heresia-ui heresia-diag heresia-store-fetch heresia-wasm-host heresia-wasm-canvas-host heresia-native-host; do
      test -f "$program" && test -x "$program" && test ! -L "$program" || exit 1
      install -Dm755 "$program" "$out/bin/$program"
    done
    ${installDesktop}
    cmp heresia.svg "$out/share/icons/hicolor/scalable/apps/io.github.DarkPhilosophy.Heresia.svg"
    wrapProgram "$out/bin/heresia-ui" --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath libraries}
    runHook postInstall
  '';
  meta = {
    description = "Heresia Linux build repackaged with Nix runtime libraries";
    license = pkgs.lib.licenses.asl20;
    platforms = pkgs.lib.platforms.linux;
    mainProgram = "heresia";
  };
}
