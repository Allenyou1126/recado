# Recado

面向静态博客的多站点评论服务。一个 Rust 可执行文件内含简体中文管理台、API 和后台任务。需要 PostgreSQL 19 与外置 OIDC。博客使用 [TypeScript SDK](packages/sdk/README.md) 或 [公开 API](openapi/public.json) 自行渲染评论；不附带访客 UI。

## 构建

本地验证环境：Linux x86-64、Rust 1.95（含 rustfmt、clippy）、Node 24、pnpm 12.22。构建使用仓库内 SQLx 元数据，不需要连接生产数据库。

```sh
pnpm install --frozen-lockfile --ignore-scripts
pnpm -r build
SQLX_OFFLINE=true cargo build --locked --release
target/release/recado --version
```

发布只需 `target/release/recado`，目标主机需兼容构建系统的动态链接环境。管理台由 React Router 以 SPA 模式生成，正式编译前必须构建前端；调试构建在未构建 SPA 时仅提供 API。后台不运行 Node。SDK 独立[打包与发布](docs/operations.md#发布-typescript-sdk)。Waline 转换程序独立运行。

### Nix Flake

启用 `nix-command` 和 `flakes` 后，可在 `x86_64-linux` 或 `aarch64-linux` 上直接构建，不需要预装 Rust、Node 或 pnpm：

```sh
nix build .#recado       # 等同于 nix build，生成 result/bin/recado
nix run . -- --version
nix flake check
```

NixOS 可导入 `nixosModules.default`（别名 `nixosModules.recado`），用 `services.recado` 的[类型化选项](docs/operations.md#nixos)设置监听地址、OIDC、代理与限流。密钥按文件提供，无需手写环境变量。仍需下方的数据库、OIDC 和 HTTPS 反代。

## 首次启动

1. 创建独立的 PostgreSQL 19 数据库和应用角色，授予该库目标 schema 建表、索引和迁移所需权限。不要授予超级用户。升级前备份数据库。
2. 在外部 OIDC 注册支持授权码和 discovery 的客户端。默认使用 PKCE S256；机密客户端同时使用 HTTP Basic，公开客户端请省略 `RECADO_CLIENT_SECRET`（不要设为空串）。只有不支持 PKCE 的机密客户端才应设置 `RECADO_PKCE=false`，详见 [OIDC 模式](docs/operations.md#oidc)。回调地址精确填写 `https://comments.example.org/api/v1/auth/callback`（按实际域名替换）。让提供方在签名 ID Token 返回用于建站的字符串或字符串数组，如 `groups` 包含 `recado-creators`。请求范围为 `openid profile`。不匹配的用户可接受站主邀请，但不能新建站点。
3. 将下列变量交给进程管理器或密钥服务。示例只列字段，**不会自动读取 .env**。域名、客户端和凭证均须替换。若使用 SMTP、Webhook 或外部反垃圾，用 `openssl rand -base64 32` 生成一次实例密钥并单独安全保存；重启不能重新生成。

```ini
DATABASE_URL=postgres://recado:REPLACE_ME@127.0.0.1:5432/recado
RECADO_BIND=127.0.0.1:3000
RECADO_ORIGIN=https://comments.example.org
RECADO_ISSUER=https://id.example.org
RECADO_CLIENT_ID=recado
RECADO_CLIENT_SECRET=REPLACE_ME
RECADO_PKCE=true
RECADO_CREATE_CLAIM=groups
RECADO_CREATE_VALUE=recado-creators
RECADO_MASTER_KEY=REPLACE_WITH_STABLE_BASE64_KEY
```

4. 通过 HTTPS 反向代理转发整个根路径，不只转发 `/api`。地址不能含路径前缀。启动 `recado serve`，自动迁移后发现 OIDC 并开始监听；`GET /healthz` 是进程存活检查，不代表所有外部依赖正常。OIDC 签名密钥轮换后如找不到匹配公钥，服务会[自动刷新公钥](docs/operations.md#oidc)。Discovery 地址或元数据、客户端密钥或实例配置变化后仍需重启。管理会话有效 12 小时，退出只撤销本站会话。
5. 首次登录创建站点，在「站点设置」登记博客 Origin（例如 `https://blog.example.org`，无尾部斜杠），复制站点 ID。把实际文章的稳定 `pageId` 和可选 `url` 传给 SDK；博客改域名时不要更改 `pageId`。浏览器只有命中允许来源才可请求，服务端无 Origin 请求允许访问。不要将站点 UUID、来源或标签视为秘密或认证。

```ts
import { createClient } from '@allenyou/recado-sdk';
const client = createClient({ endpoint: 'https://comments.example.org', siteId: 'YOUR_SITE_UUID' });
const page = await client.comments.list({ pageId: 'articles/hello', format: 'hast' });
```

## 运维与安全

- 详见 [运行及迁移手册](docs/operations.md)、[Waline 转换说明](tools/waline-migration/README.md)、[管理接口](openapi/admin.json)。访客无需登录；邮箱匹配展示的标签可被冒用。对于需要严格审核的站点，使用「全部待审」。
- 只有站主能管理成员、转让、使用迁移与外发凭证。**删除整个站点不可恢复**。仅单条评论有回收期，默认 30 天。审核员能查看已保存的访客 IP、UA、设备、归属地、运营商及邮箱，能编辑作者资料。Gravatar URL 会暴露邮箱摘要，可能被猜测。
- 「站点设置 → 评论隐私」分别控制设备和归属地的保存与公开。默认保存、不公开。站主可以预检并补齐或清理历史网络信息。Nix 包默认附带 [ip2region 双栈离线库](docs/operations.md#评论隐私与本地地址库)，不需要账号或密钥；也可分别用 MMDB 覆盖地理信息和运营商。
- 完整 PostgreSQL 备份和实例密钥须分别保存。数据交换不是备份：排除账号、成员、SMTP、Webhook 密钥、任务和应用会话。不要将交换文件或带令牌的退订链接写入公开日志。

## 本地验收与维护

需要 Docker、OpenSSL、Git、Bash、Chromium 运行依赖和可用中文字体。只在隔离环境运行，勿将任何测试进程指向实际服务。以下命令会构建并生成契约、启动随机回环端口的临时 PostgreSQL 19、OIDC、SMTP 及 HTTPS 模拟服务，退出后停止测试容器。

```sh
PLAYWRIGHT_BROWSERS_PATH="$PWD/.local/browsers" pnpm exec playwright install chromium --only-shell
bash scripts/verify.sh
```

修改结构时同步手写 Migration 和 Rust 结构；`bash scripts/prepare-sql.sh` 重新生成带宏查询的描述文件，删除过期元数据后提交。宏校验覆盖关键静态查询，其他 SQLx 参数化查询和动态查询依靠真实 PostgreSQL 测试。修改路由或 DTO 后运行 `pnpm contracts`，提交两份 OpenAPI 和两个内部类型文件。`pnpm test:admin` 针对已经编译的发行版，可通过 `PLAYWRIGHT_BROWSERS_PATH` 或 `RECADO_CHROME` 指定浏览器位置。测试截图仅写入 `.local/screens/`。
