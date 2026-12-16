self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib) mkOption types;
  cfg = config.services.recado;
  option =
    type: default: description:
    mkOption { inherit type default description; };
  optional = type: option (types.nullOr type) null;
  text = types.addCheck types.singleLineStr (s: lib.trim s != "");
  port = types.ints.between 1 65535;
  limit = option (types.ints.between 1 10000);
  credential = optional types.externalPath;

  # Match the server's HTTPS policy, including HTTP for local OIDC development.
  authority = "(https://[^/@?#[:space:]:]+|https://[[][0-9a-fA-F:]+[]]|http://(localhost|127[.]0[.]0[.]1|[[]::1[]]))(:[0-9]+)?";
  endpoint = types.strMatching "https://[^/@?#[:space:]]+(/[^#[:space:]]*)?";
  octet = "(0|[1-9][0-9]?|1[0-9]{2}|2[0-4][0-9]|25[0-5])";
  ipv4 = ''${octet}(\.${octet}){3}'';
  # Check the group count on both sides of a single optional IPv6 compression.
  isIPv6 =
    value:
    let
      sides = lib.splitString "::" value;
      groups = lib.concatMap (side: if side == "" then [ ] else lib.splitString ":" side) sides;
      count = builtins.length groups;
    in
    (if builtins.length sides == 1 then count == 8 else builtins.length sides == 2 && count < 8)
    && lib.all (g: builtins.match "[0-9a-fA-F]{1,4}" g != null) groups;
  isIPv4 = s: builtins.match ipv4 s != null;
  address = types.addCheck types.str (s: isIPv4 s || isIPv6 s);
  cidr = types.addCheck types.str (
    s:
    let
      parts = builtins.match "([^/]+)/(0|[1-9][0-9]{0,2})" s;
      ip = builtins.head parts;
      prefix = lib.toInt (builtins.elemAt parts 1);
    in
    parts != null && (if isIPv4 ip then prefix <= 32 else isIPv6 ip && prefix <= 128)
  );
  socket = ip: p: (if lib.hasInfix ":" ip then "[${ip}]" else ip) + ":${toString p}";
  target = types.submodule {
    options = {
      address = mkOption {
        type = address;
        description = "Numeric IPv4 or IPv6 address, without brackets.";
      };
      port = mkOption {
        type = port;
        description = "Allowed destination port.";
      };
    };
  };

  required = {
    RECADO_ORIGIN = cfg.origin;
    RECADO_ISSUER = cfg.oidc.issuer;
    RECADO_CLIENT_ID = cfg.oidc.clientId;
    RECADO_CREATE_CLAIM = cfg.oidc.createClaim;
    RECADO_CREATE_VALUE = cfg.oidc.createValue;
  };
  nonNull = lib.filterAttrs (_: value: value != null);
  # Preserve store references for Nix path literals (public CAs and templates).
  environment =
    lib.mapAttrs (_: value: if builtins.isPath value then "${value}" else toString value)
      (
        nonNull (
          required
          // {
            RECADO_BIND = socket cfg.listenAddress cfg.port;
            RECADO_PKCE = lib.boolToString cfg.oidc.pkce;
            RECADO_ALLOW_ADDITIONAL_AUDIENCES = lib.boolToString cfg.oidc.allowAdditionalAudiences;
            RECADO_TRUSTED_AUDIENCES =
              if cfg.oidc.trustedAudiences == [ ] then
                null
              else
                lib.concatStringsSep "," cfg.oidc.trustedAudiences;
            RECADO_TRUSTED_PROXIES = lib.concatStringsSep "," cfg.trustedProxies;
            RECADO_IP_HEADER = cfg.ipHeader;
            RECADO_GEOIP_DATABASE = cfg.geoipDatabase;
            RECADO_ISP_DATABASE = cfg.ispDatabase;
            RECADO_XDB_ENABLED = lib.boolToString cfg.ip2region.enable;
            RECADO_XDB_V4 = cfg.ip2region.ipv4Database;
            RECADO_XDB_V6 = cfg.ip2region.ipv6Database;
            RECADO_READ_PER_MINUTE = cfg.rateLimit.readPerMinute;
            RECADO_WRITE_PER_MINUTE = cfg.rateLimit.writePerMinute;
            RECADO_WRITE_PER_HOUR = cfg.rateLimit.writePerHour;
            RECADO_OUTBOUND_ALLOW = lib.concatMapStringsSep "," (t: socket t.address t.port) cfg.outbound.allow;
            RECADO_HTTP_CA = cfg.outbound.httpCA;
            RECADO_SMTP_CA = cfg.smtpCA;
            RECADO_TEMPLATE_DIR = cfg.templateDir;
            RECADO_TURNSTILE_ENDPOINT = cfg.antispam.turnstileEndpoint;
            RECADO_AKISMET_ENDPOINT = cfg.antispam.akismetEndpoint;
          }
        )
      );
  secretFiles = {
    DATABASE_URL = cfg.databaseUrlFile;
    RECADO_CLIENT_SECRET = cfg.oidc.clientSecretFile;
    RECADO_MASTER_KEY = cfg.masterKeyFile;
  };
  credentials = nonNull secretFiles;
  serve = "${lib.getExe' cfg.package "recado"} serve";
  # Only fixed credential names enter the script; secret values never enter the store or argv.
  launcher = pkgs.writeShellScript "recado-start" ''
    set -eu
    ${lib.concatMapStringsSep "\n" (name: ''
      value=$(<"$CREDENTIALS_DIRECTORY/${name}")
      test -n "$value" || { echo 'Empty credential: ${name}' >&2; exit 1; }
      export ${name}="$value"
    '') (builtins.attrNames credentials)}
    exec ${serve}
  '';
in
{
  options.services.recado = {
    enable = lib.mkEnableOption "the Recado comment server";
    package = mkOption {
      type = types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.recado;
      defaultText = lib.literalExpression "recado.packages.\${pkgs.stdenv.hostPlatform.system}.recado";
      description = "Recado package to run.";
    };
    listenAddress = option address "127.0.0.1" "IPv4 or IPv6 listen address, without brackets.";
    port = option port 3000 "TCP port on which Recado listens.";
    origin = optional (types.strMatching "${authority}/?") "Public HTTPS origin without a path, e.g. https://comments.example.org.";
    databaseUrlFile = credential "Absolute path to a file containing the PostgreSQL connection URL.";
    ip2region = {
      enable = option types.bool true "Use offline ip2region XDBs for fields not overridden by an MMDB.";
      ipv4Database = optional types.path "Override the bundled IPv4 database with a five-field v3 XDB.";
      ipv6Database = optional types.path "Override the bundled IPv6 database with a five-field v3 XDB.";
    };
    geoipDatabase = optional types.externalPath "Override XDB geography with a GeoIP2 or GeoLite2 City/Country MMDB.";
    ispDatabase = optional types.externalPath "Override XDB operator names with a GeoIP2 ISP MMDB (admin only).";
    masterKeyFile = credential "File containing the stable base64-encoded 32-byte instance key used by outbound integrations.";
    oidc = {
      issuer = optional (types.strMatching "${authority}(/[^?#[:space:]]*)?") "OIDC issuer URL, including any realm path.";
      clientId = optional text "OIDC client identifier.";
      allowAdditionalAudiences = option types.bool false ''
        Accept any additional ID token audience instead of restricting them to trustedAudiences.
        The client ID must still be in aud, and multi-audience tokens require matching azp.
      '';
      trustedAudiences =
        option (types.listOf (types.addCheck (types.strMatching "[^,[:space:]]+") (id: id != "*"))) [ ]
          "Exact additional ID token audiences to trust. Multi-audience tokens must identify this client in azp.";
      clientSecretFile = credential "File containing the OIDC client secret for HTTP Basic. Omit for a public client using S256 PKCE.";
      pkce =
        option types.bool true
          "Use S256 PKCE. Disable only for confidential clients with a Basic-only provider.";
      createClaim = optional text "ID token claim authorizing site creation, e.g. groups.";
      createValue = optional text "Required value or array member of the site creation claim.";
    };
    trustedProxies =
      option (types.listOf cidr) [ ]
        "Trusted reverse proxy CIDRs. Empty means ignore forwarded addresses.";
    ipHeader =
      option (types.strMatching "[a-zA-Z0-9_-]+") "x-forwarded-for"
        "Client IP header set by trusted proxies.";
    rateLimit = {
      readPerMinute = limit 120 "Reads per site and IP per minute.";
      writePerMinute = limit 5 "Writes per site and IP per minute.";
      writePerHour = limit 30 "Writes per site and IP per hour.";
    };
    outbound = {
      allow =
        option (types.listOf target) [ ]
          "Exact private-network destinations allowed for all sites.";
      httpCA = optional types.path "Additional PEM CA for webhooks and antispam requests.";
    };
    smtpCA = optional types.path "Additional PEM CA for SMTP connections.";
    templateDir = optional types.path "Directory containing notification templates.";
    antispam = {
      turnstileEndpoint = optional endpoint "Override the Turnstile HTTPS verification URL.";
      akismetEndpoint = optional endpoint "Override the Akismet HTTPS comment check URL.";
    };
    environmentFile = credential "Optional legacy systemd EnvironmentFile. Individual credential files take precedence.";
    environment = mkOption {
      type = types.addCheck (types.attrsOf types.str) (env: lib.intersectAttrs secretFiles env == { });
      default = { };
      visible = false;
      description = "Legacy non-secret environment overrides. Prefer typed options.";
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = lib.optionals (cfg.environmentFile == null) [
      {
        assertion = lib.all (name: environment ? ${name} || cfg.environment ? ${name}) (
          builtins.attrNames required
        );
        message = "services.recado requires origin and oidc.{issuer, clientId, createClaim, createValue} unless supplied by environmentFile.";
      }
      {
        assertion = cfg.databaseUrlFile != null;
        message = "Set services.recado.databaseUrlFile or provide an environmentFile.";
      }
      {
        assertion = cfg.oidc.pkce || cfg.oidc.clientSecretFile != null;
        message = "Disabling services.recado.oidc.pkce requires oidc.clientSecretFile or a client secret in environmentFile.";
      }
    ];
    warnings =
      lib.optional (cfg.environment != { })
        "services.recado.environment overrides typed options; migrate to services.recado's typed settings.";
    systemd.services.recado = {
      description = "Recado comment server";
      wantedBy = [ "multi-user.target" ];
      wants = [ "network-online.target" ];
      after = [
        "network-online.target"
        "postgresql.service"
      ];
      environment = environment // cfg.environment;
      serviceConfig = {
        ExecStart = if credentials == { } then serve else toString launcher;
        EnvironmentFile = lib.mkIf (cfg.environmentFile != null) cfg.environmentFile;
        LoadCredential = lib.mapAttrsToList (name: path: "${name}:${path}") credentials;
        KillSignal = "SIGINT";
        Restart = "on-failure";
        RestartSec = "5s";
        DynamicUser = true;
        NoNewPrivileges = true;
        PrivateTmp = true;
        PrivateDevices = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        RestrictAddressFamilies = [
          "AF_UNIX"
          "AF_INET"
          "AF_INET6"
        ];
      };
    };
  };
}
