import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { ArrowUpToLine, X } from "lucide-react";
import type { TransferTicket } from "../../../api/fileManagementApi";
import { useI18nContext } from "../../../contexts/AppContexts";
import { buttonGhost, buttonSecondary } from "../../../utils/tw";
import { useFileManagementStore } from "./fileManagementStore";
import { releaseTransferTickets } from "./transferTicketOwnership";

const LIMIT = 100;

interface Props {
  selectionCount: number;
  destination?: string;
  busy: boolean;
  capture: () => Promise<TransferTicket[]>;
  run: (work: () => Promise<void>) => Promise<void>;
  dispatch: (queue: TransferTicket[], action: "copy" | "move", all: boolean) => void;
}

export function TransferQueue({ selectionCount, destination, busy, capture, run, dispatch }: Props) {
  const { t, language } = useI18nContext();
  const priority = useFileManagementStore(s => !!s.transferPriority);
  const queue = useFileManagementStore((state) => state.queuedTickets);
  const review = useFileManagementStore(s => s.transferReview);
  const full = queue.length + selectionCount > LIMIT;

  function addSelection() {
    void run(async () => {
      const captured = await capture();
      const current = useFileManagementStore.getState().queuedTickets;
      const combined = [...current, ...captured];
      if (captured.length !== selectionCount || combined.length > LIMIT
        || new Set(combined.map((item) => item.id)).size !== combined.length
        || new Set(combined.map((item) => item.path)).size !== combined.length) {
        await releaseTransferTickets(captured);
        throw Error(t("fmQueueRejected"));
      }
      useFileManagementStore.setState({ queuedTickets: combined });
    });
  }

  function remove(ticket?: TransferTicket) {
    void run(async () => {
      if (useFileManagementStore.getState().queuedTickets !== queue) return;
      useFileManagementStore.setState({ queuedTickets: ticket ? queue.filter((item) => item !== ticket) : [] });
      await releaseTransferTickets(ticket ? [ticket] : queue);
    });
  }

  return <section className="fm-task-entry fm-transfer-queue" aria-label={t("fmQueue")}>
    {review.length > 0 && <div role="status">
      <strong>{language === "zh" ? "等待重新确认" : "Awaiting reconfirmation"}</strong>
      <p>{language === "zh" ? "请核对历史，重新选择未完成的文件和目标，再加入队列。" : "Check History, reselect unfinished files and destination, then queue again."}</p>
      {review.map((entry, index) => <div className="fm-task-heading" key={index}>
        <span className="fm-path"><bdi>{entry.name}</bdi> ({entry.count}) → <bdi>{displayPathWithoutNamespace(entry.destination)}</bdi></span>
        <button className={buttonSecondary} onClick={() => useFileManagementStore.setState(s => ({
          transferReview: s.transferReview.filter(item => item !== entry),
        }))}>{language === "zh" ? "知道了" : "Dismiss notice"}</button>
      </div>)}
    </div>}
    <div className="fm-task-heading">
      <strong role="status">{t("fmQueue")} · {queue.length}/{LIMIT}</strong>
      <button className={buttonSecondary} disabled={busy || !selectionCount || full} onClick={addSelection}>{t("fmQueueAdd")}</button>
    </div>
    <p className="fm-muted">{t(full ? "fmQueueFull" : "fmQueueHelp")}</p>
    <label className="fm-muted"><input type="checkbox" checked={priority} disabled={busy}
      onChange={e => useFileManagementStore.setState({transferPriority:e.target.checked})} />
      {language === "zh" ? "本次会话优先调度文件传输" : "Prioritize transfers for this session"}</label>
    {queue.length > 0 && <>
      <ol className="fm-task-items">{queue.map((ticket, index) => <li key={ticket.id}>
        <div className="fm-task-heading">
          <strong>{index + 1}. {ticket.name}</strong>
          <button className={buttonGhost} title={t("fmQueueFirst")} aria-label={t("fmQueueFirst") + " " + ticket.name}
            disabled={busy || !index} onClick={() => {
              if (useFileManagementStore.getState().queuedTickets === queue)
                useFileManagementStore.setState({ queuedTickets: [ticket, ...queue.filter((item) => item !== ticket)] });
            }}><ArrowUpToLine size={14}/></button>
          <button className={buttonGhost} title={t("fmRemove")} aria-label={t("fmRemove") + " " + ticket.name}
            disabled={busy} onClick={() => remove(ticket)}><X size={14}/></button>
        </div>
        <span className="fm-muted">{displayPathWithoutNamespace(ticket.path)}</span>
      </li>)}</ol>
      <p>{t("fmDestination")}: {destination ? displayPathWithoutNamespace(destination) : t("fmDestinationRequired")}</p>
      <div className="fm-toolbar">
        <button className={buttonSecondary} disabled={busy || !destination} onClick={() => dispatch(queue, "copy", false)}>{t("fmQueueCopy")}</button>
        <button className={buttonSecondary} disabled={busy || !destination} onClick={() => dispatch(queue, "move", false)}>{t("fmQueueMove")}</button>
        {queue.length > 1 && <>
          <button className={buttonSecondary} disabled={busy || !destination} onClick={() => dispatch(queue, "copy", true)}>{t("fmQueueCopyAll")}</button>
          <button className={buttonSecondary} disabled={busy || !destination} onClick={() => dispatch(queue, "move", true)}>{t("fmQueueMoveAll")}</button>
        </>}
        <button className={buttonGhost} disabled={busy} onClick={() => remove()}>{t("fmQueueClear")}</button>
      </div>
    </>}
  </section>;
}
