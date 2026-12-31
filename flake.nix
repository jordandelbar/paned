{
  description = "Zed's editor in a terminal";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      # The released binary, as building it means compiling most of Zed.
      packages = forAllSystems (pkgs: {
        default = pkgs.stdenv.mkDerivation (finalAttrs: {
          pname = "paned";
          version = "0.1.0";
          src =
            let
              inherit (pkgs.stdenv.hostPlatform) system;
              hashes = {
                x86_64-linux = "sha256-UPTDFV1YtNwZYJYQvuUHJPVA22fKAaMrfkbQT8oie4Q=";
                # From the next release on, which fills these in.
                aarch64-linux = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
                aarch64-darwin = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
              };
            in
            pkgs.fetchurl {
              url = "https://github.com/jordandelbar/paned/releases/download/v${finalAttrs.version}/paned-v${finalAttrs.version}-${system}.tar.xz";
              hash = hashes.${system};
            };
          nativeBuildInputs = pkgs.lib.optional pkgs.stdenv.hostPlatform.isLinux pkgs.autoPatchelfHook;
          buildInputs = pkgs.lib.optional pkgs.stdenv.hostPlatform.isLinux pkgs.stdenv.cc.cc.lib;
          # It already is, and doing it again would break the signature that macOS asks for.
          dontStrip = true;
          installPhase = "install -Dm755 paned $out/bin/paned";
          doInstallCheck = true;
          installCheckPhase = "$out/bin/paned --help >/dev/null";
          meta = {
            description = "Zed's editor in a terminal";
            homepage = "https://github.com/jordandelbar/paned";
            license = pkgs.lib.licenses.gpl3Plus;
            mainProgram = "paned";
            platforms = systems;
          };
        });
      });

      devShells = forAllSystems (pkgs: {
        # Rust and the C compiler stay the system's: rustup follows rust-toolchain.toml, and a
        # binary linked in a nix shell only runs where that nix store exists.
        default = pkgs.mkShellNoCC {
          packages = with pkgs; [
            jujutsu
            just
            tmux
            lefthook
            actionlint
            gitleaks
            shellcheck
            nixfmt
            python3Packages.pre-commit-hooks
          ];
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
