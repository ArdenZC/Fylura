import { useEffect, useState } from "react";
import { fileManagementApi as api, type TransferTask } from "../../../api/fileManagementApi";
import { useI18nContext } from "../../../contexts/AppContexts";
import { buttonSecondary } from "../../../utils/tw";
import { TransferControls } from "./TransferControls";

export function ScheduledTransfers({foreground,pending}:{foreground?:string;pending:number}) {
  const {language,t} = useI18nContext();
  const zh = language === "zh";
  const [tasks,setTasks] = useState<TransferTask[]>([]);
  const [error,setError] = useState(false);
  const [refresh,setRefresh] = useState(0);
  useEffect(() => {
    let disposed = false;
    let timer: number | undefined;
    async function update() {
      try {
        const next = await api.transferTasks();
        if (disposed) return;
        setTasks(next);
        setError(false);
        if (next.length || pending || foreground) timer = window.setTimeout(update, 500);
      } catch {
        if (!disposed && (pending || foreground)) setError(true);
      }
    }
    void update();
    return () => {disposed=true; window.clearTimeout(timer);};
  }, [pending,foreground,refresh]);
  function control(task:TransferTask, change:{cancel?:boolean;priority?:boolean}) {
    void api.controlTransfer({previewId:task.previewId,...change}).then(() => setRefresh(n=>n+1),()=>setError(true));
  }
  if (error) return <button className={buttonSecondary} onClick={()=>setRefresh(n=>n+1)}>
    {zh ? "无法更新传输任务，重试" : "Cannot refresh transfers. Retry"}</button>;
  if (!tasks.length) return null;
  const done=tasks.reduce((n,task)=>n+task.completed,0);
  const total=tasks.reduce((n,task)=>n+task.total,0);
  return <section aria-label={zh?"后台传输":"Background transfers"}>
    <p>{zh?"当前任务":"Current tasks"} · {tasks.length}/4 · {done}/{total} {t("fmTaskItems")}</p>
    {tasks.map((task,i)=><article key={task.previewId} className="fm-task-entry">
      <strong>{i+1}. {task.completed}/{task.total} · {task.previewId.slice(-8)}</strong>
      <p className="fm-path" title={task.source}>{t("fmSource")} · {task.source}</p>
      <p className="fm-path" title={task.destination}>{t("fmDestination")} · {task.destination}</p>
      <TransferControls previewId={task.previewId}/>
      <div className="fm-toolbar">
        {task.waiting && <button className={buttonSecondary} aria-pressed={task.priority}
          onClick={()=>control(task,{priority:!task.priority})}>{zh?"优先调度":"Prioritize"}</button>}
        {task.previewId!==foreground && <button className={buttonSecondary}
          onClick={()=>control(task,{cancel:true})}>{t("fmCancelRunning")}</button>}
      </div>
    </article>)}
  </section>;
}
