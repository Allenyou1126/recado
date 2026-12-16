import type { AdminSchema } from "@recado/api-client";
import {
  redirect,
  type ClientActionFunctionArgs,
  type ClientLoaderFunctionArgs,
} from "react-router";

export type Schema = AdminSchema;
export type Comment = Schema["AdminComment"];
type Items<T> = { items: T[] };
type Section =
  | "comments"
  | "members"
  | "rules"
  | "settings"
  | "profile"
  | "new"
  | "invite"
  | "integrations"
  | "exchange";
export interface Workspace {
  user: Schema["Session"];
  sites: Schema["SiteSummary"][];
  site?: Schema["Site"];
  section: Section;
  comments?: Items<Comment> & { nextCursor: string | null; pageCounts: Schema["Count"] | null };
  members?: Schema["Member"][];
  invites?: Schema["Invite"][];
  rules?: Schema["Rule"][];
  emails?: Schema["Address"][];
  smtp?: Schema["SmtpOverview"];
  failures?: Schema["Failure"][];
  hooks?: Schema["WebhookList"];
  protection?: Schema["ProtectionOverview"];
}
const errors: Record<string, string> = {
  STALE_PRIVACY_PREVIEW: "评论或站点设置已变化，请重新预检。",
  SITE_BUSY: "站点正在处理其他操作，请稍后重试。",
  FORBIDDEN: "没有此操作的权限，请确认当前站点",
  NOT_FOUND: "记录不存在，请刷新后重试",
  ALREADY_EXISTS: "该记录已存在，请检查输入",
  INVALID_INPUT: "请检查输入的内容和格式",
  INTERNAL_ERROR: "服务暂时不可用，请稍后再试",
  KEY_UNAVAILABLE: "实例尚未设置加密密钥，无法保存凭证",
  INVALID_EXCHANGE: "请检查交换文件版本、站点配置与退订记录",
  PAYLOAD_TOO_LARGE: "文件过大，请改用本地命令行导入",
};
export class ApiError extends Error {
  constructor(
    public status: number,
    code: string,
  ) {
    super(errors[code] ?? "请求失败，请稍后再试");
  }
}
export async function request<T>(
  path: string,
  method = "GET",
  body?: unknown,
  token?: string,
): Promise<T> {
  const res = await fetch("/api/v1/" + path, {
    method,
    headers: {
      ...(token ? { "X-CSRF-Token": token } : {}),
      ...(body ? { "Content-Type": "application/json" } : {}),
    },
    credentials: "same-origin",
    body: body ? JSON.stringify(body) : undefined,
  });
  if (!res.ok) {
    const data = await res.json().catch(() => ({}));
    throw new ApiError(res.status, data.code);
  }
  return res.status === 204 ? (undefined as T) : res.json();
}
export const home = (id: string) => `/sites/${id}/comments`;
function identifier(id: string) {
  if (!/^[0-9a-f-]{36}$/i.test(id)) throw new Error("标识无效");
  return id;
}
export async function clientLoader({
  request: req,
}: ClientLoaderFunctionArgs): Promise<Workspace | null> {
  const url = new URL(req.url);
  if (url.pathname === "/invite" && location.hash.length > 1) {
    sessionStorage.setItem("invite", location.hash.slice(1));
    history.replaceState(null, "", "/invite");
  }
  let user: Schema["Session"];
  try {
    user = await request("auth/session");
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return null;
    throw e;
  }
  const { items: sites } = await request<Items<Schema["SiteSummary"]>>("admin/sites");
  const base = { user, sites };
  if (url.pathname === "/" && sessionStorage.getItem("invite")) throw redirect("/invite");
  if (url.pathname === "/invite") return { ...base, section: "invite" };
  if (url.pathname === "/new") return { ...base, section: "new" };
  if (url.pathname === "/profile")
    return {
      ...base,
      section: "profile",
      emails: (await request<Items<Schema["Address"]>>("admin/me/emails")).items,
    };
  const [, , id, section] = url.pathname.split("/");
  if (!sites.find((s) => s.id === id)) {
    const current = sites.find((s) => s.id === localStorage.getItem("site")) ?? sites[0];
    if (current) throw redirect(home(current.id));
    return { ...base, section: "new" };
  }
  const path = `admin/sites/${identifier(id)}`;
  const site = await request<Schema["Site"]>(path);
  localStorage.setItem("site", id);
  const state = { ...base, site };
  switch (section) {
    case "integrations": {
      if (site.role !== "owner") throw redirect(home(id));
      const [hooks, protection] = await Promise.all([
        request<Schema["WebhookList"]>(path + "/webhooks"),
        request<Schema["ProtectionOverview"]>(path + "/anti-spam"),
      ]);
      return { ...state, section, hooks, protection };
    }
    case "exchange":
      if (site.role !== "owner") throw redirect(home(id));
      return { ...state, section };
    case "comments": {
      const query = new URLSearchParams();
      for (const key of ["q", "status", "pageId", "cursor", "deleted"]) {
        const value = url.searchParams.get(key);
        if (value) query.set(key, value);
      }
      return { ...state, section, comments: await request(`${path}/comments?${query}`) };
    }
    case "members": {
      const [members, invites] = await Promise.all([
        request<Items<Schema["Member"]>>(path + "/members"),
        site.role === "owner"
          ? request<Items<Schema["Invite"]>>(path + "/invites")
          : Promise.resolve({ items: [] }),
      ]);
      return { ...state, section, members: members.items, invites: invites.items };
    }
    case "rules":
      return {
        ...state,
        section,
        rules: (await request<Items<Schema["Rule"]>>(path + "/rules")).items,
      };
    case "settings":
      return {
        ...state,
        section,
        smtp:
          site.role === "owner" ? await request<Schema["SmtpOverview"]>(path + "/smtp") : undefined,
        failures:
          site.role === "owner"
            ? (await request<Items<Schema["Failure"]>>(path + "/failures")).items
            : undefined,
        emails: (await request<Items<Schema["Address"]>>("admin/me/emails")).items,
        members: (await request<Items<Schema["Member"]>>(path + "/members")).items,
      };
    default:
      throw redirect(home(id));
  }
}
export type Receipt = {
  message?: string;
  error?: string;
  invite?: string;
  secret?: string;
  report?: Schema["Report"];
};
export async function clientAction({
  request: req,
}: ClientActionFunctionArgs): Promise<Receipt | Response> {
  const data = await req.formData();
  const get = (key: string) => String(data.get(key) ?? "").trim();
  const intent = get("intent");
  const id = () => identifier(get("id"));
  try {
    const { csrfToken } = await request<Schema["Session"]>("auth/session");
    const send = <T = void>(path: string, method: string, body?: unknown) =>
      request<T>(path, method, body, csrfToken);
    switch (intent) {
      case "create": {
        const site = await send<Schema["Site"]>("admin/sites", "POST", { name: get("name") });
        return redirect(home(site.id));
      }
      case "logout":
        await send("auth/logout", "POST");
        localStorage.removeItem("site");
        return redirect("/");
      case "bind":
        await send("admin/me/emails", "POST", { email: get("email") });
        return { message: "邮箱已绑定" };
      case "unbind":
        await send("admin/me/emails/" + id(), "DELETE");
        return { message: "已解除绑定" };
      case "decline":
        sessionStorage.removeItem("invite");
        return redirect("/");
      case "accept": {
        const { siteId } = await send<{ siteId: string }>("admin/invites/accept", "POST", {
          token: sessionStorage.getItem("invite"),
        });
        sessionStorage.removeItem("invite");
        return redirect(home(siteId));
      }
    }
    const site = identifier(new URL(req.url).pathname.split("/")[2]);
    const path = `admin/sites/${site}`;
    switch (intent) {
      case "protection": {
        const config: Schema["Protection"] = {
          turnstileSecret: get("turnstileSecret") || null,
          akismetKey: get("akismetKey") || null,
          blog: get("blog") || null,
        };
        if (!config.turnstileSecret && !config.akismetKey) return { error: "请至少填写一项密钥" };
        if (config.akismetKey && !config.blog)
          return { error: "使用 Akismet 时请填写博客首页地址" };
        await send(path + "/anti-spam", "PUT", config);
        return { message: "反垃圾设置已保存" };
      }
      case "disable-protection":
        await send(path + "/anti-spam", "DELETE");
        return { message: "已停用外部反垃圾服务" };
      case "create-hook":
      case "update-hook": {
        const config: Schema["Destination"] = {
          url: get("url"),
          enabled: data.has("enabled"),
          sensitive: data.has("sensitive"),
          events: data.getAll("events").map(String),
        };
        if (!config.events.length) return { error: "请至少选择一种事件" };
        if (intent === "create-hook") {
          const { secret } = await send<{ secret: string }>(path + "/webhooks", "POST", config);
          return { secret };
        }
        await send(`${path}/webhooks/${id()}`, "PUT", config);
        return { message: "订阅已更新" };
      }
      case "remove-hook":
        await send(`${path}/webhooks/${id()}`, "DELETE");
        return { message: "已移除 Webhook" };
      case "export": {
        const options: Schema["Options"] = {
          includeDeleted: data.has("includeDeleted"),
          includeNetwork: data.has("includeNetwork"),
          includeSpam: data.has("includeSpam"),
          includeRules: data.has("includeRules"),
          includeSettings: data.has("includeSettings"),
        };
        const doc = await send<Schema["Document"]>(path + "/export", "POST", options);
        const href = URL.createObjectURL(
          new Blob([JSON.stringify(doc)], { type: "application/json" }),
        );
        const a = document.createElement("a");
        a.href = href;
        a.download = `recado-${site}.json`;
        a.click();
        window.setTimeout(() => URL.revokeObjectURL(href), 30000);
        return { message: `已生成 ${doc.comments.length} 条记录的交换文件` };
      }
      case "preview":
      case "import": {
        const file = data.get("document");
        if (!(file instanceof File) || !file.size) return { error: "请选择 Recado 交换文件" };
        if (file.size > 16 * 1024 * 1024) return { error: errors.PAYLOAD_TOO_LARGE };
        let doc: Schema["Document"];
        try {
          doc = JSON.parse(await file.text());
        } catch {
          return { error: "无法读取 JSON，请检查文件编码与格式" };
        }
        if (doc?.format !== "recado" || doc.version !== 1)
          return { error: "需要 Recado v1 交换文件，Waline 导出请先用离线工具转换" };
        const body: Schema["ImportRequest"] = {
          document: doc,
          confirmSiteId: intent === "import" ? site : null,
          options: {
            includeRules: data.has("includeRules"),
            includeSettings: data.has("includeSettings"),
            tolerant: data.has("tolerant"),
          },
        };
        const report = await send<Schema["Report"]>(path + "/import", "POST", body);
        return { report };
      }
      case "edit":
        await send(`${path}/comments/${id()}`, "PATCH", {
          content: String(data.get("content")),
          author: {
            name: get("name"),
            email: get("email") || null,
            website: get("website") || null,
          },
        });
        return { message: "修改已保存" };
      case "trash":
        await send(`${path}/comments/${id()}`, "DELETE");
        return { message: "已移入回收站" };
      case "restore":
      case "purge":
        await send(`${path}/comments/${id()}`, "PATCH", { action: intent });
        return { message: intent === "restore" ? "评论已恢复" : "评论已清理" };
      case "published":
      case "pending":
      case "hidden":
      case "spam":
        await send(`${path}/comments/${id()}`, "PATCH", { status: intent });
        return { message: "审核状态已更新" };
      case "rule":
        await send(path + "/rules", "POST", {
          kind: get("kind"),
          pattern: get("pattern"),
          action: get("action"),
        });
        return { message: "规则已添加" };
      case "unrule":
        await send(`${path}/rules/${id()}`, "DELETE");
        return { message: "规则已移除" };
      case "invite": {
        const value = await send<{ token: string }>(path + "/invites", "POST");
        return { invite: `${location.origin}/invite#${value.token}` };
      }
      case "revoke":
        await send(`${path}/invites/${id()}`, "DELETE");
        return { message: "邀请已撤销" };
      case "label":
        await send(`${path}/members/${id()}`, "PATCH", { label: get("label") || null });
        return { message: "标签已更新" };
      case "remove":
        await send(`${path}/members/${id()}`, "DELETE");
        return { message: "已移除成员" };
      case "transfer":
        await send(path + "/transfer", "POST", { userId: id() });
        return { message: "已转让站点" };
      case "preferences":
        await send(path + "/notifications", "PUT", {
          enabled: data.has("enabled"),
          emailId: get("emailId") || null,
        });
        return { message: "通知偏好已更新" };
      case "smtp": {
        const body: Schema["Smtp"] = {
          host: get("host"),
          port: Number(get("port")),
          from: get("from"),
          username: get("username") || null,
          password: String(data.get("password") ?? "") || null,
          starttls: data.has("starttls"),
        };
        await send(path + "/smtp", "PUT", body);
        return { message: "发件服务已保存" };
      }
      case "disable-smtp":
        await send(path + "/smtp", "DELETE");
        return { message: "已关闭发件服务" };
      case "retry":
        await send(`${path}/failures/${id()}/retry`, "POST");
        return { message: "已重新排队" };
      case "privacy-settings": {
        await send(path, "PUT", {
          name: get("name"),
          settings: {
            saveLocation: data.has("saveLocation"),
            saveDevice: data.has("saveDevice"),
            publicDevice: data.has("publicDevice"),
            publicLocation: data.has("publicLocation"),
          },
        });
        return {message:"隐私设置已保存"};
      }
      case "configure": {
        const origins = get("origins").split(/\s+/).filter(Boolean);
        await send(path, "PUT", {
          name: get("name"),
          settings: {
            allowedOrigins: origins,
            requireEmail: data.has("requireEmail"),
            moderation: get("moderation"),
            avatarBase: get("avatarBase"),
            ownerLabel: get("ownerLabel"),
            moderatorLabel: get("moderatorLabel"),
            retentionDays: Number(get("retentionDays")),
          },
        });
        return { message: "设置已保存" };
      }
      case "delete-site":
        await send(path, "DELETE", { confirmation: get("confirmation") });
        localStorage.removeItem("site");
        return redirect("/");
      default:
        return { error: "操作无效" };
    }
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return redirect("/");
    return { error: e instanceof ApiError ? e.message : "无法完成操作，请检查网络后重试" };
  }
}
