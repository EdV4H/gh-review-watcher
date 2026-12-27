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
        inherit (pkgs.stdenv) isLinux;
        # 画面アプリ (ghrw-gui) は Linux 用。macOS のものは gui/macos にある
        crates = ["--workspace"] ++ pkgs.lib.optionals (!isLinux) ["--exclude" "ghrw-gui"];
      in {
        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "gh-review-watcher";
          version = "0.1.4";
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = crates;
          cargoTestFlags = crates;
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
          '' + pkgs.lib.optionalString isLinux ''
            app=packaging/linux/io.github.edv4h.gh-review-watcher
            install -Dm644 $app.desktop -t $out/share/applications
            install -Dm644 $app.svg -t $out/share/icons/hicolor/scalable/apps
          '';
          # 画面アプリはデスクトップのライブラリを実行時に探すので、場所を書いておく
          postFixup = pkgs.lib.optionalString isLinux ''
            patchelf --add-rpath ${pkgs.lib.makeLibraryPath (with pkgs; [
              wayland
              libxkbcommon
              libx11
              libxcb
              libxcursor
              libxi
            ])} $out/bin/gh-review-watcher-gui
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
