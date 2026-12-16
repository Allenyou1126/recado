{
  lib,
  rustPlatform,
  stdenvNoCC,
  fetchurl,
  runCommand,
  nodejs_24,
  pnpm_12,
  fetchPnpmDeps,
  pnpmConfigHook,
}:
let
  inherit ((builtins.fromTOML (builtins.readFile ../Cargo.toml)).workspace.package) version;
  # The same unmodified five-field snapshots as ip2region npm 4.0.1.
  # Keep the two data files and the upstream license pinned together.
  revision = "f8b0792b0cd729f5b2593f690aeed225e49c1967";
  snapshot =
    file: hash:
    fetchurl {
      url = "https://raw.githubusercontent.com/lionsoul2014/ip2region/${revision}/${file}";
      inherit hash;
    };
  ipv4 = snapshot "data/ip2region_v4.xdb" "sha256-J+y6jJptXjsoCu2+fuFcZTcrF5+9Da04RdjGCPL8rOE=";
  ipv6 = snapshot "data/ip2region_v6.xdb" "sha256-k59rRr0ri+w898XOuLp4Imaumx81tbp5FnAN7At1Bu0=";
  license = snapshot "LICENSE.md" "sha256-/gHy+Pyq+sU5FU5qqAsLf4r1TgHcTVIyL3KXGZHGKA4=";
  ip2region =
    runCommand "recado-ip2region-${builtins.substring 0 12 revision}"
      {
        meta.license = [
          lib.licenses.mit
          lib.licenses.asl20
        ];
      }
      ''
        mkdir -p "$out"
        ln -s ${ipv4} "$out/ip2region_v4.xdb"
        ln -s ${ipv6} "$out/ip2region_v6.xdb"
        ln -s ${license} "$out/LICENSE.md"
      '';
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
  cargoHash = "sha256-fhr98crm8MsD7smyEs9KefgFj4+QjmVHobKIZpNRcfI=";
  env.SQLX_OFFLINE = "true";
  # Only the store path is compiled into Recado. Both serve and import use it.
  env.RECADO_BUNDLED_XDB = "${ip2region}";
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
  passthru = { inherit admin ip2region; };
  meta = {
    description = "Multi-site comment server with an embedded admin console";
    mainProgram = "recado";
    platforms = lib.platforms.linux;
  };
}
