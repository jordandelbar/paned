{
  description = "Development tooling for paned";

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
      devShells = forAllSystems (pkgs: {
        # Rust and the C compiler stay the system's: rustup follows rust-toolchain.toml, and a
        # binary linked in a nix shell only runs where that nix store exists.
        default = pkgs.mkShellNoCC {
          packages = with pkgs; [
            jujutsu
            just
            tmux
            lefthook
            commitlint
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
