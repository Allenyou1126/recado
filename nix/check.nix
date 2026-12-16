{
  self,
  nixpkgs,
  system,
}:
let
  pkgs = nixpkgs.legacyPackages.${system};
  package = self.packages.${system}.default;
  evaluateConfig =
    settings:
    (nixpkgs.lib.nixosSystem {
      modules = [
        self.nixosModules.default
        {
          nixpkgs.hostPlatform = system;
          system.stateVersion = "26.11";
          boot.isContainer = true;
          services.recado = settings;
        }
      ];
    }).config;
  evaluate = settings: (evaluateConfig settings).systemd.services;
  valid = settings: builtins.all (a: a.assertion) (evaluateConfig settings).assertions;
  enabled = {
    enable = true;
    environmentFile = "/run/secrets/recado.env";
    environment.RECADO_BIND = "127.0.0.1:8090";
  };
  legacy = (evaluate enabled).recado;
  typed = {
    enable = true;
    origin = "https://comments.example.org";
    databaseUrlFile = "/run/secrets/database";
    masterKeyFile = "/run/secrets/master";
    geoipDatabase = "/var/lib/geo/City.mmdb";
    ispDatabase = "/var/lib/geo/ISP.mmdb";
    ip2region = {
      enable = false;
      ipv4Database = "/var/lib/geo/custom-v4.xdb";
      ipv6Database = "/var/lib/geo/custom-v6.xdb";
    };
    oidc = {
      issuer = "https://id.example.org/realms/blog";
      clientId = "recado";
      clientSecretFile = "/run/secrets/oidc";
      createClaim = "groups";
      createValue = "authors";
    };
    listenAddress = "::1";
    port = 8090;
    trustedProxies = [
      "127.0.0.1/32"
      "::1/128"
    ];
    ipHeader = "x-real-ip";
    rateLimit.writePerHour = 42;
    outbound.allow = [
      {
        address = "fd00::a";
        port = 443;
      }
    ];
    smtpCA = "/etc/recado/smtp.pem";
    templateDir = "/etc/recado/mail";
  };
  service = (evaluate typed).recado;
  public = typed // {
    oidc = removeAttrs typed.oidc [ "clientSecretFile" ] // {
      allowAdditionalAudiences = true;
      trustedAudiences = [
        "project"
        "other-app"
      ];
    };
  };
  basic = typed // {
    oidc = typed.oidc // {
      pkce = false;
    };
  };
  publicService = (evaluate public).recado;
  # Exercise the generated launcher with synthetic credentials and no network.
  probe = pkgs.writeShellScriptBin "recado" ''
    set -eu
    touch "$TMPDIR/started"
    test "$1" = serve
    test "$DATABASE_URL" = 'postgres://localhost/test'
    test "$RECADO_CLIENT_SECRET" = 'a $literal; secret'
    test "$RECADO_MASTER_KEY" = 'key=='
  '';
  launcher = (evaluate (typed // { package = probe; })).recado.serviceConfig.ExecStart;
  rejects =
    overrides:
    let
      invalid = (evaluate (enabled // overrides)).recado;
    in
    !(builtins.tryEval (builtins.deepSeq [ invalid.serviceConfig invalid.environment ] true)).success;
in
assert !(evaluate { } ? recado);
assert legacy.serviceConfig.ExecStart == "${package}/bin/recado serve";
assert legacy.serviceConfig.EnvironmentFile == enabled.environmentFile;
assert legacy.environment.RECADO_BIND == enabled.environment.RECADO_BIND;
assert !(legacy.environment ? RECADO_GEOIP_DATABASE);
assert !(legacy.environment ? RECADO_ISP_DATABASE);
assert legacy.environment.RECADO_XDB_ENABLED == "true";
assert !(legacy.environment ? RECADO_XDB_V4);
assert !(legacy.environment ? RECADO_XDB_V6);
assert service.environment.RECADO_XDB_ENABLED == "false";
assert service.environment.RECADO_XDB_V4 == typed.ip2region.ipv4Database;
assert service.environment.RECADO_XDB_V6 == typed.ip2region.ipv6Database;
assert service.environment.RECADO_GEOIP_DATABASE == typed.geoipDatabase;
assert service.environment.RECADO_ISP_DATABASE == typed.ispDatabase;
assert !(service.serviceConfig ? EnvironmentFile);
assert valid public;
assert publicService.environment.RECADO_PKCE == "true";
assert publicService.environment.RECADO_ALLOW_ADDITIONAL_AUDIENCES == "true";
assert service.environment.RECADO_ALLOW_ADDITIONAL_AUDIENCES == "false";
assert publicService.environment.RECADO_TRUSTED_AUDIENCES == "project,other-app";
assert !(service.environment ? RECADO_TRUSTED_AUDIENCES);
assert
  !(builtins.any (nixpkgs.lib.hasPrefix "RECADO_CLIENT_SECRET:") publicService.serviceConfig.LoadCredential);
assert service.environment.RECADO_PKCE == "true";
assert valid basic;
assert (evaluate basic).recado.environment.RECADO_PKCE == "false";
assert
  !(valid (
    public
    // {
      oidc = public.oidc // {
        pkce = false;
      };
    }
  ));
assert rejects { oidc.pkce = "false"; };
assert rejects { oidc.allowAdditionalAudiences = "true"; };
assert rejects { oidc.trustedAudiences = [ "project,other-app" ]; };
assert rejects { oidc.trustedAudiences = [ "*" ]; };
assert builtins.elem "RECADO_CLIENT_SECRET:/run/secrets/oidc" service.serviceConfig.LoadCredential;
assert !(service.environment ? RECADO_CLIENT_SECRET);
assert service.environment.RECADO_BIND == "[::1]:8090";
assert service.environment.RECADO_ISSUER == typed.oidc.issuer;
assert service.environment.RECADO_CREATE_VALUE == "authors";
assert service.environment.RECADO_TRUSTED_PROXIES == "127.0.0.1/32,::1/128";
assert service.environment.RECADO_IP_HEADER == "x-real-ip";
assert service.environment.RECADO_WRITE_PER_HOUR == "42";
assert service.environment.RECADO_READ_PER_MINUTE == "120";
assert service.environment.RECADO_OUTBOUND_ALLOW == "[fd00::a]:443";
assert service.environment.RECADO_SMTP_CA == typed.smtpCA;
assert service.environment.RECADO_TEMPLATE_DIR == typed.templateDir;
assert !(service.environment ? RECADO_HTTP_CA);
assert !(rejects { });
assert !(rejects { origin = "http://[::1]:3000"; });
assert rejects { port = 65536; };
assert rejects { rateLimit.readPerMinute = 0; };
assert rejects { rateLimit.writePerMinute = 10001; };
assert rejects { trustedProxies = [ "127.0.0.1/33" ]; };
assert rejects { trustedProxies = [ "::1/129" ]; };
assert rejects {
  outbound.allow = [
    {
      address = "example.org";
      port = 443;
    }
  ];
};
assert rejects { antispam.akismetEndpoint = "http://example.org"; };
assert rejects { origin = "https://example.org/path"; };
assert rejects { oidc.issuer = "http://id.example.org"; };
assert rejects { oidc.clientSecretFile = "${self}/unsafe"; };
assert rejects { environmentFile = "${self}/unsafe.env"; };
assert rejects { environment.RECADO_CLIENT_SECRET = "not-a-real-secret"; };
pkgs.runCommand "recado-check" { } ''
  test -s ${package.ip2region}/ip2region_v4.xdb
  test -s ${package.ip2region}/ip2region_v6.xdb
  test -s ${package.ip2region}/LICENSE.md
  test "$(${package}/bin/recado --version)" = "recado ${package.version}"
  export CREDENTIALS_DIRECTORY="$TMPDIR/credentials"
  mkdir "$CREDENTIALS_DIRECTORY"
  cd "$CREDENTIALS_DIRECTORY"
  echo 'postgres://localhost/test' > DATABASE_URL
  echo 'a $literal; secret' > RECADO_CLIENT_SECRET
  if ${launcher} 2>/dev/null; then echo 'Missing credential accepted' >&2; exit 1; fi
  : > RECADO_MASTER_KEY
  if ${launcher} 2>/dev/null; then echo 'Empty credential accepted' >&2; exit 1; fi
  test ! -e "$TMPDIR/started"
  echo 'key==' > RECADO_MASTER_KEY
  ${launcher}
  touch "$out"
''
