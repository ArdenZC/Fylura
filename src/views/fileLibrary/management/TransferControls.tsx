import { useEffect, useRef, useState } from "react";
import { fileManagementApi, type TransferControlStatus } from "../../../api/fileManagementApi";
import { useI18nContext } from "../../../contexts/AppContexts";
import { buttonSecondary } from "../../../utils/tw";

export function TransferControls({ previewId }: { previewId: string }) {
  const zh = useI18nContext().language === "zh";
  const [status, setStatus] = useState<TransferControlStatus>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const revision = useRef(0);

  async function update(change: { pause?: boolean; limitMib?: number }) {
    const id = ++revision.current;
    setBusy(true);
    try {
      const next = await fileManagementApi.controlTransfer({ previewId, ...change });
      if (id === revision.current) {
        setStatus(next);
        setError(false);
      }
    } catch {
      if (id === revision.current) setError(true);
    } finally {
      if (id === revision.current) setBusy(false);
    }
  }

  useEffect(() => {
    if (busy || error || (status && !status.waiting && status.paused === status.pauseRequested)) return;
    const timer = setTimeout(() => void update({}), status ? 500 : 250);
    return () => clearTimeout(timer);
  }, [status, busy, error]);

  if (error) return <button className={buttonSecondary} onClick={() => void update({})}>
    {zh ? "无法读取调度状态，重试" : "Task status unavailable. Retry"}</button>;
  if (!status) return null;
  return <div className="fm-toolbar">
    <span role="status">{status.waiting ? (zh ? "等待调度" : "Queued")
      : status.paused ? (zh ? "已在项目边界暂停" : "Paused between items")
      : status.pauseRequested ? (zh ? "当前项目完成后暂停" : "Pausing after this item")
      : (zh ? "正在执行" : "Executing")}</span>
    <button className={buttonSecondary} disabled={busy} onClick={() => void update({pause: !status.pauseRequested})}>
      {status.pauseRequested ? (zh ? "继续" : "Resume") : (zh ? "在项目边界暂停" : "Pause between items")}</button>
    <label>{zh ? "流式复制限速" : "Streaming copy limit"}
      <select disabled={busy} value={status.limitMib} onChange={event => void update({limitMib:Number(event.target.value)})}>
        <option value={0}>{zh ? "不限速" : "Unlimited"}</option>
        {[1,5,10,25,50,100].map(n => <option key={n} value={n}>{n} MiB/s</option>)}
      </select>
    </label>
  </div>;
}
