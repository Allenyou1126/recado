import { useRef, useState } from "react";
import { useFetcher } from "react-router";
import type { Receipt, Schema, Workspace } from "./api";
import { Change, Confirm, Dialog, Key, Save } from "./shared";

const events = {
  created: "新提交",
  pending: "待审核",
  published: "发布",
  updated: "编辑",
  hidden: "隐藏",
  spam: "标为垃圾",
  deleted: "移入回收站",
  restored: "恢复",
  purged: "彻底清理",
};
function Check({
  name,
  children,
  value,
  checked = false,
}: {
  name: string;
  children: React.ReactNode;
  value?: string;
  checked?: boolean;
}) {
  return (
    <label className="check">
      <input type="checkbox" name={name} value={value} defaultChecked={checked} />
      {children}
    </label>
  );
}
function HookForm({ hook }: { hook?: Schema["Webhook"] }) {
  return (
    <Change>
      {hook ? (
        <>
          <Key id={hook.id} />
          <input type="hidden" name="url" value={hook.url} />
        </>
      ) : (
        <label>
          接收地址
          <input name="url" required type="url" placeholder="https://example.org/recado" />
        </label>
      )}
      <div className="choice-group" role="group" aria-label="订阅事件">
        {Object.entries(events).map(([key, label]) => {
          const event = `comment.${key}`;
          return (
            <Check
              key={event}
              name="events"
              value={event}
              checked={hook ? hook.events.includes(event) : key === "published"}
            >
              {label}
            </Check>
          );
        })}
      </div>
      <Check name="enabled" checked={hook?.enabled ?? true}>
        启用投递
      </Check>
      <Check name="sensitive" checked={hook?.sensitive}>
        向该目标发送访客邮箱、IP 和浏览器信息
      </Check>
      <Save intent={hook ? "update-hook" : "create-hook"}>
        {hook ? "保存订阅" : "添加 Webhook"}
      </Save>
    </Change>
  );
}
export function Integrations({ data }: { data: Workspace }) {
  const settings = data.protection!;
  const turnstile = useRef<HTMLInputElement>(null);
  const akismet = useRef<HTMLInputElement>(null);
  return (
    <div className="narrow">
      <h1>外部集成</h1>
      {!settings.enabled && <p>请由部署者设置 RECADO_MASTER_KEY 后再配置外部服务。</p>}
      <section>
        <h2>反垃圾服务</h2>
        {settings.unreadable ? (
          <p className="error" role="alert">
            无法解密反垃圾配置，访客投稿已暂停。请恢复实例原密钥，或停用并重新配置。
          </p>
        ) : (
          <p>
            Turnstile {settings.turnstile ? "已启用" : "未启用"} · Akismet{" "}
            {settings.akismet ? "已启用" : "未启用"}
          </p>
        )}
        <p>
          启用 Turnstile 前，请先让接入方提交验证令牌，否则访客将无法评论。Akismet
          会接收正文、昵称、IP 和浏览器信息。
        </p>
        {settings.enabled && !settings.unreadable && (
          <Change
            onSuccess={() => {
              if (turnstile.current) turnstile.current.value = "";
              if (akismet.current) akismet.current.value = "";
            }}
          >
            <div className="pair">
              <label>
                Turnstile 密钥
                <input
                  ref={turnstile}
                  name="turnstileSecret"
                  type="password"
                  autoComplete="new-password"
                />
              </label>
              <label>
                Akismet 密钥
                <input
                  ref={akismet}
                  name="akismetKey"
                  type="password"
                  autoComplete="new-password"
                />
              </label>
            </div>
            <label>
              博客首页地址
              <input
                name="blog"
                type="url"
                defaultValue={settings.blog ?? ""}
                placeholder="https://example.org/"
              />
            </label>
            <small>每次保存会替换整组配置，请重新填写所有要保留的密钥。留空的服务将停用。</small>
            <Save intent="protection">保存反垃圾设置</Save>
          </Change>
        )}
        {(settings.turnstile || settings.akismet || settings.unreadable) && (
          <Confirm title="停用反垃圾服务" submit="停用并清除密钥" intent="disable-protection">
            <p>停用两项第三方服务。本站的黑名单和过滤规则仍然生效。</p>
          </Confirm>
        )}
      </section>
      <section>
        <h2>Webhook 订阅</h2>
        {data.hooks?.items.map((h) => (
          <div key={h.id} className="hook">
            <div className="line">
              <code>{h.url}</code>
              <small>
                {h.enabled ? "已启用" : "已暂停"} · {h.events.length} 项事件
                {h.sensitive ? " · 含访客信息" : ""}
              </small>
            </div>
            <details>
              <summary>修改订阅</summary>
              <HookForm hook={h} />
              <Confirm intent="remove-hook" title="移除 Webhook" submit="移除并取消投递" id={h.id}>
                <p>移除 {h.url} 并取消该目标的待发任务。此操作不可恢复。</p>
              </Confirm>
            </details>
          </div>
        ))}
        {data.hooks?.enabled && (
          <>
            <p>仅接受 HTTPS。更换地址请新建订阅，原密钥不会复用。</p>
            <HookForm />
          </>
        )}
      </section>
    </div>
  );
}

const issueLabels: Record<string, string> = {
  "duplicate-id": "重复标识",
  "invalid-record": "内容或字段格式有误",
  "missing-parent": "缺失回复对象",
  "cross-page": "跨页面引用",
  "wrong-thread": "所属讨论串不一致",
  "mapping-conflict": "与已有映射冲突",
  "cycle-or-invalid-ancestor": "循环引用或上级记录无效",
};
function Importer({ name }: { name: string }) {
  const fetcher = useFetcher<Receipt>();
  const form = useRef<HTMLFormElement>(null);
  const [confirm, setConfirm] = useState(false);
  const [edited, setEdited] = useState(true);
  const [tolerant, setTolerant] = useState(false);
  const report = edited ? undefined : fetcher.data?.report;
  const busy = fetcher.state !== "idle";
  function submit(intent: "preview" | "import") {
    const el = form.current!;
    if (!el.reportValidity()) return;
    const data = new FormData(el);
    data.set("intent", intent);
    setEdited(false);
    setConfirm(false);
    void fetcher.submit(data, { method: "post", encType: "multipart/form-data" });
  }
  return (
    <section>
      <h2>从交换文件导入</h2>
      <p>选择 Recado v1 JSON。Waline 数据请先用离线工具转换。超过 16 MiB 的文件请使用命令行。</p>
      <form
        ref={form}
        onSubmit={(e) => {
          e.preventDefault();
          submit("preview");
        }}
        onChange={() => setEdited(true)}
      >
        <fieldset disabled={busy}>
          <label>
            交换文件
            <input type="file" name="document" accept=".json,application/json" required />
          </label>
          <Check name="includeSettings">用文件中的站点配置替换现有配置</Check>
          <Check name="includeRules">合并过滤规则与黑名单</Check>
          <label className="check">
            <input
              type="checkbox"
              name="tolerant"
              checked={tolerant}
              onChange={(e) => setTolerant(e.target.checked)}
            />
            跳过异常记录及其依赖项
          </label>
          <button className="secondary">预览导入</button>
        </fieldset>
      </form>
      {busy && <p role="status">正在处理文件…</p>}
      {!busy && !edited && fetcher.data?.error && (
        <p role="alert" className="error">
          {fetcher.data.error}
        </p>
      )}
      {!busy && report && (
        <div className="report" role="status">
          <b>
            {report.committed ? "已新增" : "预计新增"} {report.added} 条
          </b>
          <p>
            共 {report.total} 条 · 重复 {report.skipped} 条 · 异常 {report.errors.length} 条
          </p>
          <p>
            新增主评论 {report.roots} 条，回复 {report.replies} 条。将合并 {report.unsubscriptions}{" "}
            条退订记录。
          </p>
          {Object.keys(report.pages).length > 0 && (
            <details>
              <summary>按页面核对新增记录</summary>
              {Object.entries(report.pages).map(([page, count]) => (
                <div key={page} className="line">
                  <code>{page}</code>
                  <span>{count} 条</span>
                </div>
              ))}
            </details>
          )}
          {report.errors.length > 0 && (
            <details open>
              <summary>异常记录</summary>
              <ol>
                {report.errors.map((e) => (
                  <li key={e.index}>
                    第 {e.index + 1} 条（{e.id ?? "无 ID"}）：{issueLabels[e.reason] ?? e.reason}
                  </li>
                ))}
              </ol>
            </details>
          )}
          {!report.committed &&
            (report.errors.length && !tolerant ? (
              <p>严格模式下不会写入任何数据，请修正文件后重新预览。</p>
            ) : (
              <button className="primary" type="button" onClick={() => setConfirm(true)}>
                导入到本站
              </button>
            ))}
        </div>
      )}
      {confirm && report && (
        <Dialog title="确认目标站点" close={() => setConfirm(false)}>
          <p>
            将数据导入「{name}」，预计新增 {report.added}{" "}
            条评论。已有评论不会覆盖，历史评论不会发送回复邮件。
          </p>
          <div className="actions end">
            <button type="button" onClick={() => setConfirm(false)}>
              取消
            </button>
            <button className="primary" type="button" onClick={() => submit("import")}>
              确认导入
            </button>
          </div>
        </Dialog>
      )}
    </section>
  );
}
export function Exchange({ data }: { data: Workspace }) {
  return (
    <div className="narrow">
      <h1>数据迁移</h1>
      <section>
        <h2>导出本站数据</h2>
        <p>
          文件包含评论原文、作者邮箱与退订地址，请妥善保管。不会导出登录账号、凭证、任务或成员关系。
        </p>
        <Change>
          <div className="choice-group">
            <Check name="includeNetwork">访客 IP 和浏览器信息</Check>
            <Check name="includeDeleted">回收站记录</Check>
            <Check name="includeSpam">垃圾评论</Check>
            <Check name="includeSettings">站点配置</Check>
            <Check name="includeRules">过滤规则与黑名单</Check>
          </div>
          <Save intent="export">导出 JSON</Save>
        </Change>
      </section>
      <Importer name={data.site!.name} />
    </div>
  );
}
