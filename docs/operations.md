# Recado 运维、接入与迁移

## 环境和访问边界

构建与必填变量见 [README](../README.md)。一个进程服务同源管理台、公开 API 和 Worker。通过 HTTPS 反代到 `RECADO_BIND`（默认 `127.0.0.1:3000`）。保持路径不变，转发正确的 Host 和 Origin，禁用含令牌路径、Cookie、评论正文、访客资料及请求体的访问日志，特别是 `/api/v1/auth/callback` 和 `/unsubscribe/`。不要为管理接口添加宽松 CORS。运行环境不要暴露数据库凭证给前端。

| 变量 | 含义与默认值 |
| --- | --- |
| `RECADO_TRUSTED_PROXIES` | 逗号分隔的代理 CIDR，默认空。只信任自己控制且会正确清理转发头的代理，如 `127.0.0.1/32,::1/128`。 |
| `RECADO_IP_HEADER` | 默认 `x-forwarded-for`，可指定 `forwarded`、`x-real-ip`、`cf-connecting-ip` 等。由直连地址向前回溯到第一个非可信代理。 |
| `RECADO_READ_PER_MINUTE` | 单站点、单 IP 每分钟读请求上限，默认 120，批量计数按读计费。 |
| `RECADO_WRITE_PER_MINUTE` / `RECADO_WRITE_PER_HOUR` | 默认 5 / 30。全实例统一配置，每值 1–10000。内存配额重启即重置，不是跨副本全局配额。 |
| `RECADO_MASTER_KEY` | 32 字节随机值的标准 Base64 编码。用于保护 SMTP、Webhook、反垃圾和退订令牌。不要与 OIDC 密钥共用。丢失会导致已有配置和退订链接无法解密；升级时保留原值。 |
| `RECADO_OUTBOUND_ALLOW` | 仅运维人员可指定的私网目标例外，逗号分隔精确的 `IP:端口`，IPv6 用 `[地址]:端口`。默认拒绝内网。授权会影响所有站点，请配合网络出口防火墙。 |
| `RECADO_SMTP_CA` / `RECADO_HTTP_CA` | 私有部署额外信任的 PEM 根证书路径，前者仅 SMTP，后者用于 Webhook 和反垃圾。不要关闭证书检查。 |
| `RECADO_TEMPLATE_DIR` | 可选，程序启动时读取纯文本模板，没有相应文件则用内置正文。 |
| `RECADO_TURNSTILE_ENDPOINT` / `RECADO_AKISMET_ENDPOINT` | 仅受信任的实例运维人员可替换上游 HTTPS 地址，默认使用官方端点。替换意味着将该服务凭证和待检数据发给新目标。 |

站点允许来源填写规范化 Origin，如 `https://*.example.org` 只含子域，不含根域。如需两者请分行填写。无 Origin 请求允许，因此 CORS 不能证明请求身份。默认邮箱必填、首次评论待审核。可设置全部待审或直接发布。审核相关角色均可看完整访客资料；邮箱绑定只用于动态标签及相关通知，不用它推导权限。邀请链接 24 小时有效，可撤销；在聊天或邮件中仅分享给预期领取人。

## 评论隐私与本地地址库

在「站点设置 → 评论隐私」中，站主可独立设置四项策略。新站和升级后的旧站默认继续保存原始 IP 和 User-Agent，但不默认公开任何摘要。审核员能在评论作者的访客资料中查看已保存的值，不能修改策略或批量维护。

| 站点设置 | 默认 | 行为 |
| --- | --- | --- |
| `saveDevice` | 开 | 保存 UA 和识别出的设备信息。关闭后新评论和导入不保存这两项。 |
| `saveLocation` | 开 | 保存 IP、归属地和 ISP。未配置库时仍保存 IP；不想保存 IP 请关闭此项。 |
| `publicDevice` | 关 | 返回已保存的 `device.os` 和 `device.browser`，各自包含名称和可选的主版本字符串。 |
| `publicLocation` | 关 | 返回 `location`，例如 `中国 · 浙江`。只显示已知的国家或地区和一级行政区，去重并省略缺失项。 |

保存与公开独立：停止保存不自动删除或隐藏历史摘要；需要立即隐藏时同时关闭公开。公开 API 从不返回原始 IP、UA、城市或 ISP。设备版本只是 UA 声明的值，可能被浏览器冻结或伪造。关闭保存不禁用可信代理解析、IP 规则、限流或已经配置的反垃圾服务；外部反垃圾服务仍可能接收原值。限流只在进程内记录，读窗口 60 秒、写窗口最长一小时，每分钟清理过期记录。不保存 IP 时无邮箱评论不按 IP 去重。

### 默认离线数据源

**使用本项目的 Nix 包时，不需要额外配置地址库。** 保留原有数据库连接、OIDC 等必需配置即可。`recado serve` 和 `recado import` 均默认使用同一组 IPv4 / IPv6 数据。Nix 用 `fetchurl` 固定[上游快照](https://github.com/lionsoul2014/ip2region/tree/f8b0792b0cd729f5b2593f690aeed225e49c1967/data)和 SHA-256；二进制只引用独立的 Nix store 目录，不内嵌数据。两份 XDB 合计约 48.4 MB，随包交付[原始许可](https://github.com/lionsoul2014/ip2region/blob/f8b0792b0cd729f5b2593f690aeed225e49c1967/LICENSE.md)（Apache-2.0 OR MIT）。运行时离线查询，不会自动下载更新。更新默认数据需一起更新 Nix 中的版本和校验值，重建后再部署。

服务启动时一次性读取并校验索引，查询使用可信代理规则得到的 IP。非公网地址不定位。缺失字段（空或 `0`）省略；名称、精度和 ISP 覆盖依赖快照，运营商有时为云网络名称。与旧版一样，解析结果随评论保存，更新地址库不会改写历史评论。用「补齐历史信息」可按当前数据源补缺，不覆盖已保存结果。

### 可选覆盖

| `services.recado` 选项 | 环境变量 | 作用 |
| --- | --- | --- |
| `ip2region.enable` | `RECADO_XDB_ENABLED` | 默认 `true`。设为 `false` 可停用 XDB，只使用配置的 MMDB；不会自动关闭 IP 保存。 |
| `ip2region.ipv4Database` / `ip2region.ipv6Database` | `RECADO_XDB_V4` / `RECADO_XDB_V6` | 分别替换对应地址族的 XDB。需使用 v3 向量索引、4 字节指针、国家／省州／城市／ISP／国家代码五列布局。 |
| `geoipDatabase` | `RECADO_GEOIP_DATABASE` | 以 GeoLite2 或 GeoIP2 的 City/Country MMDB 取代 XDB 的地理字段；优先简体中文，其次英文。 |
| `ispDatabase` | `RECADO_ISP_DATABASE` | 以 GeoIP2 ISP MMDB 取代 XDB 的运营商字段；不支持用 ASN 组织名替代。 |

```nix
# 只覆盖地理信息，运营商仍由随包的 XDB 提供。
services.recado.geoipDatabase = "/var/lib/geoip/GeoLite2-City.mmdb";
```

各类 MMDB 独立优先，即使未命中也不混入 XDB 的同类字段。两份 MMDB 都配置时不加载 XDB。自备文件请遵守数据许可，使用服务可读、位于用户主目录之外的路径；替换后重启。启用的库路径错误或文件格式不支持会导致启动失败。非 Nix 的普通 Cargo 构建不带数据，可用上述环境变量指定文件。CLI 导入要显式传入与服务一致的自定义配置，不继承 systemd 设置；导入站点设置不覆盖目标站的四个隐私开关。

历史处理只针对本站，含待审核、垃圾与回收站。先保存设置，再按类别预检。**清理不可撤销**，需输入站点名称，清除对应原值和摘要（IP 组包含 ISP），保留正文、邮箱和回复关系。已导出的文件、备份、在途数据和第三方副本不受影响。回填只使用尚存且允许保存的原值，按当前库补缺失字段，不覆盖已有结果。两种操作均不触发通知。

管理 API：向 `POST /api/v1/admin/sites/{site}/privacy` 发送 `{"action":"backfill","device":true,"location":true}` 预检。操作可选 `backfill` 或 `clear`，至少选择一组。确认时发送相同内容并附上返回的 `token`，清理还要提供 `confirmation`（当前站点名称）。两次请求都需要站主会话及 CSRF 头。预检不写入，返回 `affected`、各类计数和库可用状态。评论、策略变更或进程重启后，原令牌可能失效；收到 `409 STALE_PRIVACY_PREVIEW` 应重新预检。大站建议低峰期操作，处理时会暂时阻塞本站评论写入。

## OIDC

Recado 在启动时获取签名公钥集（JWKS）。登录时若找不到匹配公钥，会从启动时发现的 `jwks_uri` 刷新，使用同一个 ID Token 重新执行一次完整校验，不会重复兑换授权码。并发请求共用刷新结果，每个进程 30 秒内最多发起一次刷新。已有匹配公钥但签名无效时，仍拒绝登录，不触发刷新。

出现 `OIDC_VERIFICATION_FAILED` 时，查看 `journalctl -u recado` 的 `reason`。`jwks_refresh_failed` / `jwks_empty` 表示公钥获取失败或无可用公钥，检查提供方及网络；`jwks_refresh_limited` 表示正在限频，待 30 秒后重新发起登录；`jwks_no_matching_key` 表示刷新后仍无匹配公钥。更换 `jwks_uri`、签名算法元数据或客户端配置后需要重启。不要分享令牌或带查询参数的回调地址。

所有模式都使用授权码流程。按提供方为客户端注册的令牌端点认证方式选择配置：

| 认证方式 | `oidc.clientSecretFile` / `RECADO_CLIENT_SECRET` | `oidc.pkce` / `RECADO_PKCE` |
| --- | --- | --- |
| 公开客户端 `none` | 省略密钥，交换时在表单中发送 `client_id` | 必须为 `true`（默认），使用 S256 |
| 机密客户端 `client_secret_basic` | 提供密钥 | `true`（默认），同时使用 S256 |
| 仅支持 Basic 的旧提供方 | 提供密钥 | `false`，授权和交换均不发送 PKCE 参数 |

关闭 PKCE 会失去授权码与本次登录验证器的绑定，仅用于兼容旧提供方。Recado 不会在登录失败时自动降级。无密钥且关闭 PKCE、密钥为空或开关不是 `true` / `false` 时，服务拒绝启动。更改配置后重启服务。

### ZITADEL 与多受众 ID Token

默认只信任 Recado 的 Client ID。[ZITADEL 的 `aud`](https://zitadel.com/docs/apis/openidoauth/claims#standard-claims) 默认可能还包含 Project ID 和同项目的其他客户端 ID。只把确实受信任且出现在 ID Token 中的额外 ID 加入列表。例如，项目中只有 Recado 一个应用时：

```nix
# 替换成 ZITADEL 控制台里的 Project ID，不是 Recado 的 Client ID。
services.recado.oidc.trustedAudiences = [ "123456789012345678" ];
```

非 NixOS 部署使用 `RECADO_TRUSTED_AUDIENCES`，多个 ID 用英文逗号分隔，不加空格；不要使用空项或 `*`。默认每个额外受众都必须精确匹配。

如果多个应用共用一个 ZITADEL 项目，不希望新增应用时维护列表，可以显式开启：

```nix
services.recado.oidc.allowAdditionalAudiences = true;
```

对应环境变量为 `RECADO_ALLOW_ADDITIONAL_AUDIENCES`，只接受 `true` 或 `false`，默认 `false`。**开启后接受任意额外受众，不限于当前项目**，原有 `trustedAudiences` 不再限制额外受众，可以移除。仅在信任提供方签发的其他受众时开启；否则保留默认值并使用精确列表。

`aud` 仍须包含 Recado 的 Client ID。多受众时必须提供 `azp`，且只要存在 `azp` 就必须等于该 Client ID。公开客户端继续使用 PKCE，无需密钥。回调返回 `OIDC_VERIFICATION_FAILED` 时查看 `journalctl -u recado` 中的 `reason`：`audience` 表示 Client ID 缺失或有未信任的受众，`missing_azp` / `azp_mismatch` 表示授权方缺失或不匹配，`token_rejected` 表示提供方拒绝换取令牌。日志只记录错误类别，不要粘贴令牌或完整回调 URL。

## NixOS

将 Recado 作为系统 flake 的输入，例如 `inputs.recado.url = "github:Allenyou1126/recado";`（所选版本须包含 flake）。本地测试可用 `git+file:///绝对路径/recado`，只带入 Git 已跟踪的文件；不要用 `path:` 指向含私有文件的工作目录，Nix 会先复制整个输入到 store。在 `outputs` 中将 `recado` 加入参数，再把以下两项加入目标主机的 `nixpkgs.lib.nixosSystem` 的 `modules` 列表：

```nix
recado.nixosModules.default
{
  services.recado = {
    enable = true;
    origin = "https://comments.example.org";
    databaseUrlFile = "/run/secrets/recado-db-url";
    masterKeyFile = "/run/secrets/recado-master-key"; # 使用外发集成时设置
    oidc = {
      issuer = "https://id.example.org";
      clientId = "recado";
      clientSecretFile = "/run/secrets/recado-oidc-secret"; # 公开客户端删除此行
      pkce = true; # 仅兼容不支持 PKCE 的 Basic 提供方时设为 false
      createClaim = "groups";
      createValue = "recado-creators";
    };
    listenAddress = "127.0.0.1";
    port = 3000;
    rateLimit = { readPerMinute = 120; writePerMinute = 5; writePerHour = 30; };
  };
}
```

**机密文件只写值，不加变量名、等号前缀或引号。** `databaseUrlFile` 填完整 PostgreSQL URL，`oidc.clientSecretFile` 填客户端密钥，`masterKeyFile` 填稳定的 32 字节密钥的 Base64 编码（见[首次启动](../README.md#首次启动)）。未使用外发集成时可以省略 `masterKeyFile`。每个路径都用引号包围的绝对路径字符串，文件放在 Nix store 和 Git 之外，建议由 root 持有、权限 `0600`。systemd 通过 `LoadCredential` 交给启动脚本，脚本在运行时转成进程变量。轮换后执行 `sudo systemctl restart recado`。

除上述必填的 `origin`、数据库和 OIDC 选项，其他设置可按需覆盖：

| `services.recado` 选项 | 类型与约束 |
| --- | --- |
| `listenAddress`、`port` | IPv4 或不带方括号的 IPv6 地址，端口为 1–65535 的整数。默认值见示例。 |
| `trustedProxies`、`ipHeader` | CIDR 列表和请求头名。默认 `[]`、`"x-forwarded-for"`。仅当本机反代会清理转发头时才设为 `[ "127.0.0.1/32" "::1/128" ]`。 |
| `rateLimit` | 三项均为 1–10000 的整数，可单独设置，默认值见示例。 |
| `outbound.allow` | 默认 `[]`。仅在确需访问内网时添加精确地址，例如 `[ { address = "10.0.0.2"; port = 443; } ]`，对所有站点生效。 |
| `outbound.httpCA`、`smtpCA`、`templateDir` | 可选的 PEM 证书路径和模板目录。 |
| `antispam.turnstileEndpoint`、`antispam.akismetEndpoint` | 可选 HTTPS 地址，不设置则使用官方端点。 |

旧配置可继续使用 `environmentFile`（systemd 的 `KEY=value` 格式）和 `environment`。同名值优先级从高到低：单独的机密文件、`environmentFile`、旧 `environment`、类型化选项。使用 `environmentFile` 时，模块无法静态检查文件内容，缺失的必填项会在启动时报错。不要在 `environment` 中放机密。

模块使用动态用户运行 `recado serve`，不创建数据库、不配置 OIDC、反代或防火墙。确保模板和自定义 CA 对服务可读，且不在用户主目录中。`services.recado.package` 可替换默认软件包。切换配置后用 `systemctl status recado` 和 `curl -fsS http://127.0.0.1:3000/healthz` 核对启动状态。

## 通知与集成

1. 站主在「站点设置」填写 SMTP 主机、端口和发件邮箱。465 通常直接 TLS，587 通常勾选 STARTTLS，按服务商要求配置。用户名与密码同时提供或同时省略。保存会替换整份配置，不会发送验证邮件。未配置时本站不发信。每位成员在「个人设置」绑定邮箱，再在站点选择收件地址并保存通知偏好。站主默认开启，审核员默认关闭，未选地址时不投递管理邮件。
2. 访客填邮箱默认接收直接回复。单条和本站退订独立，站点级退订会阻止以后重新填写该地址自动订阅。仅打开邮件链接不会退订，必须确认提交。编辑作者邮箱会停止该评论的后续回复通知。退订不影响主动选择的站点管理通知。站点应公开告知访客此行为以及外部头像、反垃圾服务的隐私处理方式。
3. 默认 SMTP 用纯文本。`reply.txt`、`pending-comment.txt`、`new-comment.txt` 可独立覆盖，UTF-8、每个文件不超过 64 KiB、非空。占位符 `{{site}}`、`{{title}}`、`{{author}}`、`{{content}}`、`{{original}}` 只替换一遍，摘要最多 400 个字符。退订或管理链接由系统追加。原文地址必须由接入方显式提供且来源匹配。
4. 站主在「外部集成」配置 Turnstile、Akismet。保存会替换两项配置。启用 Turnstile 前应先在博客集成挑战组件并通过 `comments.create({ ..., turnstileToken })` 传递令牌。验证失败拒绝；服务不可用时拒绝。启用 Akismet 需填站点首页，它会接收昵称、IP、UA、正文及评论类型；服务失败进入待审，垃圾隔离，公开接口不会区分待审与垃圾。
5. 每站可添加多个 Webhook，目标固定为 HTTPS，不跟随重定向。保存创建时仅显示一次签名密钥。更换 URL 或密钥应新建订阅并移除旧目标。事件以 `comment.` 为前缀：`created`、`pending`、`published`、`hidden`、`spam`、`updated`、`deleted`、`restored`、`purged`。创建和初始状态会产生两种事件。事件体含 `id`、`type`、`version`、`occurredAt`、`site` 和 `data.comment`。原文按 Markdown 传递；仅显式授权才附加邮箱、IP、UA，清理事件的评论只含 ID。
6. 接收端以签名密钥的 UTF-8 字节为 key，计算 `HMAC-SHA256(key, timestamp + "." + 原始 HTTP 请求体字节)`，将 `sha256=` 加上小写十六进制结果与 `X-Recado-Signature` 做恒定时间比较。`X-Recado-Timestamp` 是 Unix 秒，限制允许的时钟偏差并校准系统时间；核对 `X-Recado-Event`、`X-Recado-Delivery` 与签名正文中的 `type`、`id` 一致。对稳定事件 ID 去重，成功后返回 2xx。不要对重序列化后的 JSON 验签。
7. PostgreSQL 队列至少一次投递，极端情况下可能重复。临时错误（含 429、5xx）约在 30 秒、2 分钟、10 分钟、1 小时、6 小时后重试，带抖动。永久错误和耗尽重试的任务进入失败列表；站主可在设置中手动重试。成功任务保留约一天，失败任务约 30 天。维护任务每五分钟处理部分过期记录，批量积压时清理可能延迟。

## 从 Waline 切换

先备份 Waline，保持旧库只读导出。**不要把生产数据库 URL 交给开发测试脚本。** 命令行数据交换直接使用 `DATABASE_URL`，仅供有目标数据库操作权限的运维人员使用，无需 OIDC 参数。先在目标服务初始化数据库、创建站点并记下 UUID。CLI 不自动执行 Schema 升级。将所有导出视作含个人信息的私有文件，尤其是 Waline 原始导出可能还包含账号信息。使用独立限制权限的目录，不要放入 Git 或公开站点。

```sh
umask 077
# 在项目根执行；请替换输入输出路径和源实例标识。输出文件须为全新路径。
node tools/waline-migration/cli.mjs --source my-old-blog --map pages.json < waline.json > converted.json 2> conversion-report.json
recado import --site "$SITE_ID" --input converted.json --dry-run
recado import --site "$SITE_ID" --input converted.json
recado import --site "$SITE_ID" --input converted.json --dry-run
recado export --site "$SITE_ID" --output after.json --include-deleted --include-spam --include-rules --include-settings
```

- 输入须为 Waline v1 `data.Comment` 导出；未知版本先在脱敏副本上比对。若无需映射就省略 `--map pages.json`。映射为旧值到新值的 JSON 对象，如 `{"/posts/first/":"article-1"}`。保留大小写和路径原值；不允许两个页面静默合并。旧回复先识别 `pid` 和 `rid`，将可识别的旧回复锚点转为普通提及，优先保留 Markdown 原文。原始 HTML、时区或引用不明确的记录要人工复核。详见 [转换约定](../tools/waline-migration/README.md)。
- 页面键在站点内唯一。首次使用合成数据不证明实际博客兼容。先核对脱敏样本的时间、状态、页面和多级回复。转换和导入均默认严格，可用 `--tolerant` 明确跳过异常与依赖条目，逐项检查报告；格式版本、设置、退订异常等文件级错误仍会终止。试导或严格失败时 `committed=false`，`added` 代表计划新增，并非实际写入。试导不会写数据库；实际写入仍受约束、权限和可用空间影响。
- CLI 支持 `--input -` 或 `--output -` 使用标准流。默认导出省略 IP/UA、垃圾、已删除内容和站点选项。可增加 `--include-network`、`--include-spam`、`--include-deleted`、`--include-settings`、`--include-rules`。跨站恢复配置与规则也须在导入命令显式提供后两项。前者替换业务配置（包含允许来源），后者合并，均不包含私密连接凭证。保留回复所需的已清理父评论仅导出匿名占位。
- 管理台「数据迁移」仅限站主，导入请求体上限 16 MiB，大文件请用 CLI。文件在内存中处理，需预留内存与数据库写入空间。文件或选项变化后重新试导。导入不会补发邮件或逐条 Webhook，所有历史评论关闭访客回复通知，站点邮箱退订独立合并。来源身份是目标站点、来源类型、稳定实例名和旧 ID；不要为重复导入更换来源实例名。已存在的映射不会覆盖本地修改、同步旧站删除或重新生成已清理的评论。不要把新来源的全量快照回灌到非空原站点。
- 切换前暂停旧站写入，按同一标识处理末次导出；核对来源总数、各页主评论数/公开总数、状态、时间与回复链，确认异常处理完毕、重跑零新增、没有意外投递，再由部署者切换博客。保留旧服务及备份。回退时先暂停新站写入，导出新评论和退订差异，再恢复旧站配置并人工补录差异。不要双写。

## 发布 TypeScript SDK

公开包名为 `@allenyou/recado-sdk`。只有推送与 [SDK 版本](../packages/sdk/package.json) 完全一致的稳定版标签 `sdk-vX.Y.Z` 才会尝试发布到 `https://registry.npmjs.org/`。普通分支推送不触发发布。可在 GitHub Actions → **Publish SDK to npm** → **Run workflow** 手动演练：检查、构建、测试、打包并安装归档，运行 `npm publish --dry-run`，不会发布或使用发布密钥。

1. 首次建包需要 `@allenyou` 范围的发布权限。可在 GitHub 仓库 Settings → Secrets and variables → Actions 新建短期 `NPM_TOKEN`（npm 细粒度令牌，限目标范围读写，允许直接发布和 Bypass 2FA）。只在发布步骤读取，切勿写入仓库或聊天。也可在本地登录后手动首发，再为后续版本配置 OIDC。
2. 包存在后，推荐改用 [npm Trusted Publishing](https://docs.npmjs.com/trusted-publishers/)。包 Settings → Trusted Publisher → GitHub Actions：用户 `Allenyou1126`，仓库 `recado`，工作流文件名 `publish-sdk.yml`，Environment 留空，允许 `npm publish`。删除仓库的 `NPM_TOKEN` 并撤销临时令牌。在下次发布前再绑定，以免首次验证超时。建议在 GitHub 限制 `sdk-v*` 标签的创建和修改权限。
3. 首次版本为 `0.1.0`，后续先递增 SDK 版本并提交。确认待发布提交已推送且包含[发布工作流](../.github/workflows/publish-sdk.yml)，再执行：

```sh
version=$(node -p "require('./packages/sdk/package.json').version")
git tag "sdk-v$version" && git push origin "refs/tags/sdk-v$version"
```

发布作业只下载本次构建验证过的归档，不重新安装依赖或执行生命周期脚本。npm 版本不可覆盖。若只是认证失败，修复授权后在 Actions 重跑失败的作业，不要移动已推送的标签。

本地打包预检：

```sh
pnpm --filter @allenyou/recado-sdk --fail-if-no-match test
npm pack ./packages/sdk --dry-run
```

## 备份与升级

使用 PostgreSQL 19 的 `pg_dump -Fc` 做完整逻辑备份，另存实例密钥、服务环境配置和模板；在隔离的空库用 `pg_restore` 验证可恢复性，并在验证环境禁用真实网络投递。升级时停止写入和 Worker，先备份，再替换二进制；启动自动执行迁移，失败时不会继续提供服务。若需回退，优先在新库恢复升级前备份并配合原版本二进制，核实后再切换连接，严禁未备份直接覆盖原库。还原队列时检查已投递事件，避免重新发送。
