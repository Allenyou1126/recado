import { useEffect, useId, useRef, type ReactNode } from "react";
import { useFetcher } from "react-router";
import { X, Inbox } from "lucide-react";
import type { Receipt } from "./api";

export function Brand() {
  return (
    <div className="brand">
      <svg viewBox="0 0 40 40" aria-hidden="true">
        <path
          fill="currentColor"
          d="M5 3H27Q36 3 36 12V23Q36 31 28 31H16L6 38V31Q3 29 3 23V8Q3 4 5 3Z"
        />
        <path
          d="M12 13H27M12 21H21"
          fill="none"
          stroke="white"
          strokeWidth="3.4"
          strokeLinecap="round"
        />
      </svg>
      Recado
    </div>
  );
}
export function Empty({ children }: { children: ReactNode }) {
  return (
    <div className="empty">
      <Inbox size={32} strokeWidth={1.35} />
      <p>{children}</p>
    </div>
  );
}
export function Key({ id }: { id: string }) {
  return <input name="id" value={id} type="hidden" />;
}
export function Save({
  intent,
  children,
  kind = "primary",
}: {
  intent: string;
  children: ReactNode;
  kind?: string;
}) {
  return (
    <button name="intent" value={intent} className={kind}>
      {children}
    </button>
  );
}
export function Change({
  children,
  className = "",
  onSuccess,
}: {
  children: ReactNode;
  className?: string;
  onSuccess?: () => void;
}) {
  const fetcher = useFetcher<Receipt>();
  const busy = fetcher.state !== "idle";
  const previous = useRef<Receipt | undefined>(undefined);
  useEffect(() => {
    if (!busy && fetcher.data && previous.current !== fetcher.data) {
      previous.current = fetcher.data;
      if (!fetcher.data.error) onSuccess?.();
    }
  }, [busy, fetcher.data, onSuccess]);
  return (
    <fetcher.Form method="post" className={className} aria-busy={busy}>
      <fieldset disabled={busy}>{children}</fieldset>
      {!busy && fetcher.data?.error && (
        <p className="error" role="alert">
          {fetcher.data.error}
        </p>
      )}
      {!busy && fetcher.data?.message && (
        <small className="receipt" role="status">
          {fetcher.data.message}
        </small>
      )}
      {!busy && fetcher.data?.invite && (
        <label>
          邀请链接
          <input readOnly onFocus={(e) => e.target.select()} value={fetcher.data.invite} />
        </label>
      )}
      {!busy && fetcher.data?.secret && (
        <div role="status">
          <p>密钥仅显示一次，请立即保存。</p>
          <label>
            签名密钥
            <input
              readOnly
              autoComplete="off"
              value={fetcher.data.secret}
              onFocus={(e) => e.target.select()}
            />
          </label>
        </div>
      )}
    </fetcher.Form>
  );
}
export function Dialog({
  title,
  close,
  children,
}: {
  title: string;
  close: () => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return (
    <dialog
      ref={ref}
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
      aria-labelledby={id}
    >
      <header>
        <h2 id={id}>{title}</h2>
        <button className="icon" aria-label="关闭" onClick={close}>
          <X />
        </button>
      </header>
      {children}
    </dialog>
  );
}
export function Confirm({
  intent,
  id,
  title,
  children,
  submit,
}: {
  intent: string;
  id?: string;
  title: string;
  children: ReactNode;
  submit: string;
}) {
  const trigger = useRef<HTMLDialogElement>(null);
  const heading = useId();
  return (
    <>
      <button type="button" className="danger" onClick={() => trigger.current?.showModal()}>
        {title}
      </button>
      <dialog ref={trigger} aria-labelledby={heading}>
        <h2 id={heading}>{title}</h2>
        <Change onSuccess={() => trigger.current?.close()}>
          {id && <Key id={id} />}
          {children}
          <div className="actions end">
            <button type="button" onClick={() => trigger.current?.close()}>
              取消
            </button>
            <Save kind="destructive" intent={intent}>
              {submit}
            </Save>
          </div>
        </Change>
      </dialog>
    </>
  );
}
export function Stamp({ iso }: { iso: string }) {
  const d = new Date(iso);
  return (
    <time dateTime={iso} title={d.toLocaleString("zh-CN")}>
      {d.toLocaleString("zh-CN", {
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        hour12: false,
      })}
    </time>
  );
}
