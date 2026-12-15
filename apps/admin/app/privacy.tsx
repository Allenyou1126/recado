import { useState } from "react";
import { ApiError, request, type Schema } from "./api";
import { Change, Dialog, Save } from "./shared";

type Props = { site: Schema["Site"]; csrf: string };
type Action = Schema["PrivacyAction"];

export function Privacy({ site, csrf }: Props) {
  const [action, setAction] = useState<Action>();
  const [result, setResult] = useState("");
  const s = site.settings;
  function open(next: Action) {
    setResult("");
    setAction(next);
  }
  return (
    <section className="privacy">
      <h2>评论隐私</h2>
      <Change>
        <input type="hidden" name="name" value={site.name} />
        <div className="pair">
          <div>
            <label className="check">
              <input type="checkbox" name="saveDevice" defaultChecked={s.saveDevice} />
              保存设备信息
            </label>
            <small>原始 UA、操作系统和浏览器版本</small>
          </div>
          <div>
            <label className="check">
              <input type="checkbox" name="publicDevice" defaultChecked={s.publicDevice} />
              公开设备信息
            </label>
            <small>只显示系统和浏览器名称、主版本</small>
          </div>
          <div>
            <label className="check">
              <input type="checkbox" name="saveLocation" defaultChecked={s.saveLocation} />
              保存归属地
            </label>
            <small>原始 IP、归属地和运营商</small>
          </div>
          <div>
            <label className="check">
              <input type="checkbox" name="publicLocation" defaultChecked={s.publicLocation} />
              公开归属地
            </label>
            <small>只显示国家或地区和省州</small>
          </div>
        </div>
        <p>保存设置影响新评论和导入。公开设置也适用于历史评论，关闭保存不会隐藏或清除已有信息。</p>
        <Save intent="privacy-settings">保存隐私设置</Save>
      </Change>
      <div className="actions">
        <button className="secondary" onClick={() => open("backfill")}>
          补齐历史信息
        </button>
        <button className="danger" onClick={() => open("clear")}>
          清理历史信息
        </button>
      </div>
      {result && (
        <p role="status" className="receipt">
          {result}
        </p>
      )}
      {action && (
        <Maintenance
          site={site}
          csrf={csrf}
          action={action}
          close={(message) => {
            setAction(undefined);
            setResult(message ?? "");
          }}
        />
      )}
    </section>
  );
}

function Maintenance({
  site,
  csrf,
  action,
  close,
}: Props & { action: Action; close: (message?: string) => void }) {
  const clear = action === "clear";
  const verb = clear ? "清理" : "补齐";
  const [device, setDevice] = useState(false);
  const [location, setLocation] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [report, setReport] = useState<Schema["PrivacyReport"]>();
  const s = site.settings;
  const collecting = (device && s.saveDevice) || (location && s.saveLocation);
  function reset() {
    setReport(undefined);
    setConfirmation("");
    setError("");
  }
  async function run() {
    const body: Schema["PrivacyRequest"] = {
      action,
      device,
      location,
      token: report?.token,
      confirmation: clear && report ? confirmation : undefined,
    };
    setBusy(true);
    try {
      const next = await request<Schema["PrivacyReport"]>(
        `admin/sites/${site.id}/privacy`,
        "POST",
        body,
        csrf,
      );
      if (next.committed) close(`已${verb} ${next.affected} 条评论`);
      else {
        setReport(next);
        setError("");
      }
    } catch (e) {
      reset();
      setError(e instanceof ApiError ? e.message : "无法确认操作结果，请重新预检。");
    } finally {
      setBusy(false);
    }
  }
  return (
    <Dialog
      title={`${verb}历史信息`}
      close={() => {
        if (!busy) close();
      }}
    >
      <p>范围为「{site.name}」的全部评论，包括待审核、垃圾评论和回收站。</p>
      <fieldset disabled={busy}>
        <label className="check">
          <input
            type="checkbox"
            checked={device}
            disabled={!clear && !s.saveDevice}
            onChange={(e) => {
              setDevice(e.target.checked);
              reset();
            }}
          />
          设备信息{clear ? "（含原始 UA）" : !s.saveDevice ? "（已关闭保存）" : ""}
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={location}
            disabled={!clear && !s.saveLocation}
            onChange={(e) => {
              setLocation(e.target.checked);
              reset();
            }}
          />
          归属地和运营商{clear ? "（含原始 IP）" : !s.saveLocation ? "（已关闭保存）" : ""}
        </label>
        {!clear && (
          <p>
            按已保存的设置和当前数据库补齐缺失信息，不覆盖已有值。历史归属地可能与评论当时不同。
          </p>
        )}
        {report && (
          <div className="privacy-preview" role="status">
            <b>将影响 {report.affected} 条评论</b>
            {device && <p>设备信息：{report.devices} 条</p>}
            {location && <p>归属地和运营商：{report.locations} 条</p>}
            {!clear && device && (
              <p>
                无 UA {report.missingAgent} 条，未识别 {report.unknownDevice} 条
              </p>
            )}
            {!clear && location && (
              <>
                <p>无 IP {report.missingIp} 条</p>
                <p>
                  {report.geoAvailable ? `归属地未命中 ${report.unknownGeo} 条` : "未配置归属地库"}
                  ；
                  {report.ispAvailable ? `运营商未命中 ${report.unknownIsp} 条` : "未配置运营商库"}
                </p>
              </>
            )}
          </div>
        )}
        {clear && !!report?.affected && (
          <>
            <p>
              清理不可撤销，保留评论内容和邮箱。
              {collecting && "部分选项仍在保存，新评论将继续采集相应信息。"}
            </p>
            <label>
              确认站点名称
              <input
                autoComplete="off"
                placeholder={site.name}
                value={confirmation}
                onChange={(e) => setConfirmation(e.target.value)}
              />
            </label>
          </>
        )}
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        <div className="actions end">
          <button onClick={() => close()}>取消</button>
          {!report ? (
            <button className="primary" disabled={!device && !location} onClick={run}>
              {busy ? "正在预检…" : "预检"}
            </button>
          ) : (
            !!report.affected && (
              <button
                className={clear ? "destructive" : "primary"}
                disabled={!report.token || (clear && confirmation !== site.name)}
                onClick={run}
              >
                {busy ? "处理中…" : `确认${verb}`}
              </button>
            )
          )}
        </div>
      </fieldset>
    </Dialog>
  );
}
