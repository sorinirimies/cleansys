# CleanSys for Nix: the TUI/CLI, GUI and web binaries from one workspace build.
# The flake at the repository root builds it from the checkout; a nixpkgs copy
# would swap `src` for fetchFromGitHub and `cargoLock` for `cargoHash`.
{
  lib,
  stdenv,
  rustPlatform,
  pkg-config,
  perl,
  openssl,
  sqlite,
  zlib,
  fontconfig,
  libxkbcommon,
  wayland,
  vulkan-loader,
  libGL,
  libx11,
  libxcursor,
  libxi,
  libxrandr,
  src,
  version,
}:

let
  # dlopen()ed at run time by the GUI (winit, wgpu), so they go on its RUNPATH.
  runtimeLibs = [
    wayland
    libxkbcommon
    vulkan-loader
    libGL
    libx11
    libxcursor
    libxi
    libxrandr
  ];
in
rustPlatform.buildRustPackage {
  pname = "cleansys";
  inherit version src;

  cargoLock.lockFile = "${src}/Cargo.lock";

  cargoBuildFlags = [
    "-p" "cleansys"
    "-p" "cleansys-gui"
    "-p" "cleansys-web"
  ];

  nativeBuildInputs = [ pkg-config perl ];
  buildInputs = [ openssl sqlite zlib fontconfig ]
    ++ lib.optionals stdenv.hostPlatform.isLinux [ libxkbcommon wayland libx11 ];

  # Link the system OpenSSL instead of building the vendored copy.
  env.OPENSSL_NO_VENDOR = "1";

  # The test suite runs in CI; it needs writable homes.
  doCheck = false;

  postInstall = ''
    install -Dm644 packaging/linux/io.github.sorinirimies.CleanSys.desktop -t $out/share/applications
    install -Dm644 packaging/linux/io.github.sorinirimies.CleanSys.metainfo.xml -t $out/share/metainfo
    install -Dm644 assets/icons/cleansys.svg $out/share/icons/hicolor/scalable/apps/io.github.sorinirimies.CleanSys.svg
    for n in 16 22 24 32 48 64 96 128 256 512; do
      install -Dm644 assets/icons/cleansys-$n.png $out/share/icons/hicolor/''${n}x''${n}/apps/io.github.sorinirimies.CleanSys.png
    done
  '';

  postFixup = lib.optionalString stdenv.hostPlatform.isLinux ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/cleansys-gui
  '';

  meta = {
    description = "System cleaner for caches, build output and disk hogs: terminal UI, desktop GUI, web UI";
    homepage = "https://github.com/sorinirimies/cleansys";
    license = lib.licenses.gpl3Plus;
    mainProgram = "cleansys";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
}
