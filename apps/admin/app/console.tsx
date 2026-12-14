import {
  Link,
  NavLink,
  useLoaderData,
  useNavigate,
  useNavigation,
  useRouteError,
} from "react-router";
import {
  ArrowRight,
  BookUser,
  Globe2,
  LogOut,
  MessageSquareText,
  Plus,
  Settings2,
  ShieldCheck,
  UserRound,
  Webhook,
  ArrowRightLeft,
} from "lucide-react";
import { ApiError, clientLoader, clientAction, home, type Workspace } from "./api";
import { Brand, Change, Save } from "./shared";
import Comments from "./comments";
import { Integrations, Exchange } from "./operations";
import { Members, Rules, Settings, Profile } from "./management";
export { clientLoader, clientAction };

export function ErrorBoundary() {
  const error = useRouteError();
  return (
    <main className="entry">
      <Brand />
      <h1>暂时无法打开管理台</h1>
      <p>{error instanceof ApiError ? error.message : "请检查网络连接，再试一次"}</p>
      <a className="button primary" href="/">
        返回管理台
      </a>
    </main>
  );
}
function Login() {
  return (
    <main className="login">
      <div className="entry">
        <Brand />
        <h1>登录评论管理台</h1>
        <p>使用站点配置的身份服务登录，管理你参与的站点与评论。</p>
        <a
          className="button primary"
          href={`/api/v1/auth/login?returnTo=${encodeURIComponent(location.pathname + location.search)}`}
        >
          通过 OIDC 登录 <ArrowRight />
        </a>
      </div>
    </main>
  );
}

export default function Console() {
  const data = useLoaderData<typeof clientLoader>();
  const navigate = useNavigate();
  const navigation = useNavigation();
  if (!data) return <Login />;
  const { user, sites, site, section } = data;
  const current = site ?? sites.find((s) => s.id === localStorage.getItem("site")) ?? sites[0];
  const path = current ? `/sites/${current.id}` : "";
  return (
    <div className="workspace">
      <aside>
        <Brand />
        {current && (
          <div className="switch">
            <Globe2 />
            <select
              aria-label="切换站点"
              value={current.id}
              onChange={(e) => navigate(home(e.currentTarget.value))}
            >
              {sites.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </select>
          </div>
        )}
        <nav aria-label="站点导航">
          {current && (
            <>
              <NavLink to={path + "/comments"}>
                <MessageSquareText />
                评论管理
              </NavLink>
              <NavLink to={path + "/members"}>
                <BookUser />
                成员与邀请
              </NavLink>
              <NavLink to={path + "/rules"}>
                <ShieldCheck />
                过滤规则
              </NavLink>
              <NavLink to={path + "/settings"}>
                <Settings2 />
                站点设置
              </NavLink>
              {current.role === "owner" && (
                <>
                  <NavLink to={path + "/integrations"}>
                    <Webhook />
                    外部集成
                  </NavLink>
                  <NavLink to={path + "/exchange"}>
                    <ArrowRightLeft />
                    数据迁移
                  </NavLink>
                </>
              )}
            </>
          )}
          {user.canCreate && (
            <Link to="/new">
              <Plus />
              新建站点
            </Link>
          )}
        </nav>
        <div className="account">
          <NavLink to="/profile" aria-label="个人设置">
            <UserRound />
            <span>
              {user.name}
              <small>个人设置</small>
            </span>
          </NavLink>
          <Change>
            <button
              name="intent"
              value="logout"
              aria-label="退出登录"
              title="退出登录"
              className="icon"
            >
              <LogOut />
            </button>
          </Change>
        </div>
      </aside>
      <main
        className="main"
        key={(site?.id ?? "") + section}
        aria-busy={navigation.state !== "idle"}
      >
        {site && (
          <div className="context">
            <span>{site.name}</span>
            <span>{site.role === "owner" ? "站点所有者" : "审核员"}</span>
          </div>
        )}
        <Screen data={data} />
      </main>
    </div>
  );
}
function Screen({ data }: { data: Workspace }) {
  switch (data.section) {
    case "comments":
      return <Comments data={data} />;
    case "members":
      return <Members data={data} />;
    case "settings":
      return <Settings data={data} />;
    case "integrations":
      return <Integrations data={data} />;
    case "exchange":
      return <Exchange data={data} />;
    case "rules":
      return <Rules data={data} />;
    case "profile":
      return <Profile data={data} />;
    case "invite":
      return (
        <div className="narrow">
          <h1>加入站点</h1>
          <p>仅接受来自可信站主的邀请。确认后，你将以审核员身份加入该站点。</p>
          <Change>
            <div className="actions">
              <Save intent="accept">接受邀请</Save>
              <Save intent="decline" kind="">
                取消
              </Save>
            </div>
          </Change>
        </div>
      );
    case "new":
      return data.user.canCreate ? (
        <div className="narrow">
          <h1>{data.sites.length ? "新建站点" : "创建第一个站点"}</h1>
          <p>创建后可在站点设置里添加博客来源，并获取接入用的站点 ID。</p>
          <Change>
            <label>
              站点名称
              <input name="name" maxLength={100} required placeholder="例如：我的博客" />
            </label>
            <Save intent="create">创建站点</Save>
          </Change>
        </div>
      ) : (
        <>
          <h1>尚未加入站点</h1>
          <p>请使用站点所有者发给你的邀请链接加入。</p>
        </>
      );
  }
}
