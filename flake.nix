{
  description = "Zed's editor in a terminal";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs [
          "x86_64-linux"
          "aarch64-linux"
          "aarch64-darwin"
        ] (system: f nixpkgs.legacyPackages.${system});
    in
    {
      # The released binary, as building it means compiling most of Zed.
      packages.x86_64-linux.default =
        let
          pkgs = nixpkgs.legacyPackages.x86_64-linux;
        in
        pkgs.stdenv.mkDerivation (finalAttrs: {
          pname = "paned";
          version = "0.1.0";
          src = pkgs.fetchurl {
            url = "https://github.com/jordandelbar/paned/releases/download/v${finalAttrs.version}/paned-v${finalAttrs.version}-x86_64-linux.tar.xz";
            hash = "sha256-UPTDFV1YtNwZYJYQvuUHJPVA22fKAaMrfkbQT8oie4Q=";
          };
          nativeBuildInputs = [ pkgs.autoPatchelfHook ];
          buildInputs = [ pkgs.stdenv.cc.cc.lib ];
          installPhase = "install -Dm755 paned $out/bin/paned";
          doInstallCheck = true;
          installCheckPhase = "$out/bin/paned --help >/dev/null";
          meta = {
            description = "Zed's editor in a terminal";
            homepage = "https://github.com/jordandelbar/paned";
            license = pkgs.lib.licenses.gpl3Plus;
            mainProgram = "paned";
            platforms = [ "x86_64-linux" ];
          };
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
