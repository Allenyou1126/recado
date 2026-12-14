import { useState } from "react";
import { Link } from "react-router";
import type { Workspace } from "./api";
import { Change, Confirm, Empty, Key, Save, Stamp } from "./shared";

type Props = { data: Workspace };
export function Profile({ data }: Props) {
  return (
    <div className="narrow">
      <h1>个人设置</h1>
      <p>当前账号：{data.user.name} · OIDC</p>
      <section>
        <h2>绑定邮箱</h2>
        <p>使用这些邮箱发表的评论会显示你在对应站点的标签。标签不代表发言人身份已验证。</p>
        {data.emails?.map((e) => (
          <div key={e.id} className="line">
            <span>{e.email}</span>
            <Confirm title="解除绑定" submit="解除绑定" intent="unbind" id={e.id}>
              <p>解除 {e.email} 的关联？使用该地址的评论将不再显示你的标签。</p>
            </Confirm>
          </div>
        ))}
        <Change className="horizontal">
          <label>
            邮箱地址
            <input required name="email" type="email" placeholder="name@example.com" />
          </label>
          <Save intent="bind">绑定邮箱</Save>
        </Change>
      </section>
    </div>
  );
}
export function Members({ data }: Props) {
  const owner = data.site?.role === "owner";
  return (
    <div className="narrow">
      <h1>成员与邀请</h1>
      <section>
        <h2>站点成员</h2>
        {data.members?.map((m) => (
          <div className="member" key={m.id}>
            <div className="line">
              <b>
                {m.name}
                {m.id === data.user.id ? "（我）" : ""}
              </b>
              <small>{m.role === "owner" ? "站点所有者" : "审核员"}</small>
            </div>
            {owner ? (
              <>
                <Change className="horizontal">
                  <Key id={m.id} />
                  <label>
                    自定义标签
                    <input
                      name="label"
                      defaultValue={m.label ?? ""}
                      maxLength={32}
                      placeholder="留空使用角色默认值"
                    />
                  </label>
                  <Save kind="secondary" intent="label">
                    保存标签
                  </Save>
                </Change>
                {m.role === "moderator" && (
                  <div className="actions">
                    <Confirm title="转让站点" submit="确认转让" intent="transfer" id={m.id}>
                      <p>
                        将「{data.site?.name}」交给 {m.name} 后，你将变为审核员。
                      </p>
                    </Confirm>
                    <Confirm title="移除成员" submit="移除成员" intent="remove" id={m.id}>
                      <p>移除 {m.name} 后，对方将失去本站管理权限。</p>
                    </Confirm>
                  </div>
                )}
              </>
            ) : (
              <span>{m.label}</span>
            )}
          </div>
        ))}
      </section>
      {owner && (
        <section>
          <h2>邀请审核员</h2>
          <p>
            链接仅在创建时显示一次，24 小时内有效。首位通过 OIDC
            登录并确认的用户会加入本站，请勿公开分享。
          </p>
          <Change>
            <Save intent="invite">生成邀请链接</Save>
          </Change>
          {data.invites?.map((i) => (
            <div key={i.id} className="line">
              <span>
                邀请 {i.id.slice(-6)} · <Stamp iso={i.expiresAt} /> 到期
              </span>
              <Change>
                <Key id={i.id} />
                <Save intent="revoke" kind="danger">
                  撤销邀请
                </Save>
              </Change>
            </div>
          ))}
        </section>
      )}
    </div>
  );
}
const kinds = { ip: "IP 或网段", email: "邮箱", keyword: "关键词", regex: "正则表达式" };
export function Rules({ data }: Props) {
  const [kind, setKind] = useState("ip");
  const owner = data.site!.role === "owner";
  const block = ["ip", "email"].includes(kind);
  return (
    <>
      <h1>过滤规则</h1>
      <section>
        <h2>新规则</h2>
        <Change className="horizontal">
          <label>
            类型
            <select name="kind" value={kind} onChange={(e) => setKind(e.target.value)}>
              {Object.entries(kinds).map(([k, v]) =>
                owner || ["ip", "email"].includes(k) ? (
                  <option key={k} value={k}>
                    {v}
                  </option>
                ) : null,
              )}
            </select>
          </label>
          <label>
            匹配内容
            <input
              required
              name="pattern"
              maxLength={512}
              placeholder={kind === "ip" ? "192.0.2.0/24" : kinds[kind as keyof typeof kinds]}
            />
          </label>
          <label>
            命中后
            <select name="action" key={kind}>
              <option value="reject">拒绝提交</option>
              {!block && <option value="review">转入待审核</option>}
            </select>
          </label>
          <Save intent="rule">添加规则</Save>
        </Change>
      </section>
      <section>
        <h2>已启用</h2>
        {data.rules?.length ? (
          data.rules.map((r) => (
            <div className="line" key={r.id}>
              <span>{kinds[r.kind]}</span>
              <code>{r.pattern}</code>
              <span>{r.action === "review" ? "转入待审核" : "拒绝提交"}</span>
              {(owner || ["ip", "email"].includes(r.kind)) && (
                <Change>
                  <Key id={r.id} />
                  <Save intent="unrule" kind="danger">
                    移除
                  </Save>
                </Change>
              )}
            </div>
          ))
        ) : (
          <Empty>还没有过滤规则</Empty>
        )}
      </section>
    </>
  );
}
export function Settings({ data }: Props) {
  const site = data.site!;
  const s = site.settings;
  const owner = site.role === "owner";
  const prefs = data.members?.find((m) => m.id === data.user.id)?.notifications;
  return (
    <div className="narrow">
      <h1>站点设置</h1>
      <section>
        <h2>接入信息</h2>
        <dl>
          <div>
            <dt>站点 ID</dt>
            <dd>
              <code>{site.id}</code>
            </dd>
          </div>
          <div>
            <dt>服务地址</dt>
            <dd>
              <code>{location.origin}</code>
            </dd>
          </div>
        </dl>
      </section>
      {owner && (
        <section>
          <h2>站点与审核</h2>
          <Change>
            <label>
              站点名称
              <input name="name" required defaultValue={site.name} maxLength={100} />
            </label>
            <label>
              允许的来源
              <textarea
                rows={3}
                placeholder="https://blog.example.org"
                name="origins"
                defaultValue={s.allowedOrigins?.join("\n")}
              />
            </label>
            <small>每行一个来源，包含协议，不要填写路径。子域名可以用 *. 开头。</small>
            <div className="pair">
              <label>
                审核策略
                <select name="moderation" defaultValue={s.moderation}>
                  <option value="first">首次评论待审</option>
                  <option value="all">全部待审</option>
                  <option value="direct">直接发布</option>
                </select>
              </label>
              <label>
                回收站保留天数
                <input
                  type="number"
                  name="retentionDays"
                  min="1"
                  max="65535"
                  required
                  defaultValue={s.retentionDays}
                />
              </label>
            </div>
            <label className="check">
              <input type="checkbox" name="requireEmail" defaultChecked={s.requireEmail} />
              访客必须填写邮箱
            </label>
            <details>
              <summary>头像与角色标签</summary>
              <label>
                Gravatar 镜像地址
                <input name="avatarBase" type="url" required defaultValue={s.avatarBase} />
              </label>
              <div className="pair">
                <label>
                  所有者标签
                  <input name="ownerLabel" maxLength={32} defaultValue={s.ownerLabel} />
                </label>
                <label>
                  审核员标签
                  <input name="moderatorLabel" maxLength={32} defaultValue={s.moderatorLabel} />
                </label>
              </div>
            </details>
            <Save intent="configure">保存设置</Save>
          </Change>
        </section>
      )}
      <section>
        <h2>我的管理通知</h2>
        {data.emails?.length ? (
          <Change>
            <label>
              收件邮箱
              <select name="emailId" defaultValue={prefs?.emailId ?? data.emails[0].id}>
                {data.emails.map((e) => (
                  <option value={e.id} key={e.id}>
                    {e.email}
                  </option>
                ))}
              </select>
            </label>
            <label className="check">
              <input type="checkbox" name="enabled" defaultChecked={prefs?.enabled} />
              接收新评论、回复和审核提醒
            </label>
            <Save kind="secondary" intent="preferences">
              保存通知偏好
            </Save>
          </Change>
        ) : (
          <p>
            请先在<Link to="/profile">个人设置</Link>中绑定收件邮箱。
          </p>
        )}
      </section>
      {owner && (
        <section>
          <h2>永久删除站点</h2>
          <p>整站删除不经过回收站，所有评论、成员关系和配置都将被清除。</p>
          <Confirm intent="delete-site" title="删除站点" submit="永久删除站点">
            <p>此操作不可恢复。请输入站点名称「{site.name}」以确认。</p>
            <label>
              确认站点名称
              <input required autoComplete="off" name="confirmation" />
            </label>
          </Confirm>
        </section>
      )}
    </div>
  );
}
