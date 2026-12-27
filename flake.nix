{
  description = "gh-review-watcher - TUI app to monitor GitHub PR review requests";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = {
    self,
    nixpkgs,
    flake-utils,
  }:
    flake-utils.lib.eachDefaultSystem (
      system: let
        pkgs = nixpkgs.legacyPackages.${system};
      in {
        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "gh-review-watcher";
          version = "0.1.4";
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          # 画面アプリ (ghrw-gui) は実行時に wayland などを探すので、まだ含めない
          cargoBuildFlags = ["--workspace" "--exclude" "ghrw-gui"];
          cargoTestFlags = ["--workspace" "--exclude" "ghrw-gui"];
          # nix の macOS SDK には libsqlite3 が無いので、 リンク先を明示的に渡す
          # (無いと darwin で `ld: library not found for -lsqlite3` になる)
          buildInputs = [pkgs.sqlite];
          # フックやボタンが使うもの。bin は PATH の最後に足されるので、
          # 自分で入れた gh や jq があればそちらが使われる
          postInstall = ''
            share=$out/share/gh-review-watcher
            bash .github/scripts/copy-scripts.sh $share/scripts
            mkdir -p $share/bin
            ln -s ${pkgs.gh}/bin/gh ${pkgs.jq}/bin/jq $share/bin/
          '';
        };

        devShells.default = pkgs.mkShell {
          buildInputs = with pkgs; [
            cargo
            rustc
            rust-analyzer
            clippy
            rustfmt
          ];
        };
      }
    );
}
