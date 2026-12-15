{
  lib,
  rustPlatform,
  stdenvNoCC,
  nodejs_24,
  pnpm_12,
  fetchPnpmDeps,
  pnpmConfigHook,
}:
let
  inherit ((builtins.fromTOML (builtins.readFile ../Cargo.toml)).workspace.package) version;
  source =
    paths:
    lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions paths;
    };

  admin = stdenvNoCC.mkDerivation (finalAttrs: {
    pname = "recado-admin";
    inherit version;
    src = source [
      ../package.json
      ../pnpm-lock.yaml
      ../pnpm-workspace.yaml
      ../apps/admin/app
      ../apps/admin/package.json
      ../apps/admin/react-router.config.ts
      ../apps/admin/tsconfig.json
      ../apps/admin/vite.config.ts
      ../packages/api-client/package.json
      ../packages/api-client/src
      ../packages/api-client/tsconfig.json
      ../packages/sdk/package.json
      ../tools/markdown-reference/package.json
      ../tools/waline-migration/package.json
    ];

    nativeBuildInputs = [
      nodejs_24
      pnpm_12
      pnpmConfigHook
    ];
    pnpmWorkspaces = [ "@recado/admin..." ];
    pnpmDeps = fetchPnpmDeps {
      inherit (finalAttrs) pname src pnpmWorkspaces;
      pnpm = pnpm_12;
      fetcherVersion = 5;
      hash = "sha256-17Gbw3qyfCFzemHR06Oty6vTf/CPWUfJUnt+aUJULRg=";
    };
    buildPhase = ''
      runHook preBuild
      pnpm --filter @recado/admin build
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      cp -r apps/admin/build/client "$out"
      runHook postInstall
    '';
  });
in
rustPlatform.buildRustPackage {
  pname = "recado";
  inherit version;
  src = source [
    ../Cargo.toml
    ../Cargo.lock
    ../crates
    ../migrations
    ../.sqlx
  ];
  cargoHash = "sha256-KbewDxEbUjlqRh20qOVicSmm9nw1d5zOlwV/R540GKI=";
  env.SQLX_OFFLINE = "true";
  preBuild = ''
    mkdir -p apps/admin/build
    cp -r ${admin} apps/admin/build/client
  '';

  # Database and HTTP integration tests need the external test harness.
  cargoTestFlags = [
    "--lib"
    "--test"
    "render"
  ];
  passthru = { inherit admin; };
  meta = {
    description = "Multi-site comment server with an embedded admin console";
    mainProgram = "recado";
    platforms = lib.platforms.linux;
  };
}
