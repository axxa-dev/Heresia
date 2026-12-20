{ pkgs, sourceRoot, skiaPins }:
let
  rustEnvironment = pkgs.rust.override {
    stdenv = pkgs.clangStdenv;
    pkgsBuildHost = pkgs.buildPackages // { stdenv = pkgs.clangStdenv; };
  };
  rustPlatform = (pkgs.makeRustPlatform {
    inherit (pkgs) rustc cargo;
    stdenv = pkgs.clangStdenv;
  }).overrideScope (_: _: pkgs.callPackages
    (pkgs.path + "/pkgs/build-support/rust/hooks") {
      stdenv = pkgs.clangStdenv;
      rust = rustEnvironment;
    });
  skia = import ./skia-source.nix { inherit pkgs; lockFile = skiaPins; };
  installDesktop = import ./install-desktop.nix { inherit sourceRoot; };
  programs = [ "heresia" "heresia-ui" "heresia-diag" "heresia-store-fetch"
    "heresia-wasm-host" "heresia-wasm-canvas-host" "heresia-native-host" ];
in rustPlatform.buildRustPackage {
  pname = "heresia";
  version = (builtins.fromTOML (builtins.readFile (sourceRoot + "/Cargo.toml"))).workspace.package.version;
  src = pkgs.lib.fileset.toSource {
    root = sourceRoot;
    fileset = pkgs.lib.fileset.unions (map (name: sourceRoot + ("/" + name))
      [ "Cargo.toml" "Cargo.lock" "rust-toolchain.toml" "assets/icon" "build-support" "crates" "vendor"
        "xtask" ".cargo" "languages" "LICENSE" "NOTICE" ]);
  };
  cargoLock.lockFile = sourceRoot + "/Cargo.lock";
  cargoBuildFlags = [ "-p" "heresia-app" "-p" "heresia-ui" "-p" "heresia-diag" "-p" "heresia-store-fetch" ]
    ++ pkgs.lib.concatMap (program: [ "--bin" program ]) programs;
  # Full tests use host tools and fixtures; run them through the native quality gate.
  doCheck = false;
  dontUseNinjaBuild = true;
  dontUseNinjaInstall = true;
  dontUseCmakeConfigure = true;
  nativeBuildInputs = with pkgs; [ pkg-config rustPlatform.bindgenHook llvmPackages.lld python3 gn ninja cmake makeWrapper ];
  buildInputs = with pkgs; [ openssl dbus fontconfig freetype libGL vulkan-loader wayland libxkbcommon
    libx11 libxcursor libxi libxrandr libxcb ];
  SKIA_GN_COMMAND = "${pkgs.gn}/bin/gn";
  SKIA_NINJA_COMMAND = "${pkgs.ninja}/bin/ninja";
  SKIA_SOURCE_DIR = skia;
  postInstall = ''
    for program in ${pkgs.lib.escapeShellArgs programs}; do
      test -x "$out/bin/$program"
    done
    ${installDesktop}
    wrapProgram "$out/bin/heresia-ui" --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath [ pkgs.libGL pkgs.vulkan-loader ]}
  '';
  meta = {
    description = "Native system process and performance workbench";
    license = pkgs.lib.licenses.asl20;
    platforms = pkgs.lib.platforms.linux;
    mainProgram = "heresia";
  };
}
