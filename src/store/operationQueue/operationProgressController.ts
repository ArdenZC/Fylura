import { tauriApi } from "../../api/tauriApi";
import { makeTranslator } from "../../i18n";
import { registerListenerGroup } from "../../utils/registerListenerGroup";
import { localizedStableError, readableError } from "../../utils/viewHelpers";
import { useAppStore } from "../useAppStore";
import type { OperationQueueControllerContext } from "./controllerTypes";

function currentT() {
  return makeTranslator(useAppStore.getState().language);
}

let progressListeners: AbortController | undefined;

export function releaseOperationListeners({ get, set }: OperationQueueControllerContext) {
  progressListeners?.abort();
  progressListeners = undefined;
  const previous = get().unlistener;
  set({ registrationPromise: null, listenersRegistered: false, unlistener: undefined });
  void previous?.();
}

export function initializeOperationQueue({ get, set }: OperationQueueControllerContext): Promise<void> {
  if (get().listenersRegistered) return Promise.resolve();
  const registrationPromise = get().registrationPromise;
  if (registrationPromise) return registrationPromise;

  const { signal } = progressListeners = new AbortController();
  const promise = (async () => {
    try {
      await get().loadPersistedOperationLogs();
      const unlistener = await registerListenerGroup([
        () => tauriApi.onOperationProgress((payload) => {
          if (signal.aborted || get().activeOperationKind !== payload.kind) return;
          set({ operationProgress: payload });
        })
      ], signal);
      if (signal.aborted) return void unlistener();
      set({ listenersRegistered: true, registrationPromise: null, unlistener });
    } catch (error) {
      if (signal.aborted) return;
      set({ registrationPromise: null });
      useAppStore.getState().showError(readableError(error));
    }
  })();
  set({ registrationPromise: promise });
  return promise;
}

export async function cancelOperations({ get, set }: OperationQueueControllerContext): Promise<void> {
  if (!get().activeOperationKind) return;
  const owner = get().operationOwner;
  set({ isOperationCanceling: true });
  try {
    if (typeof owner === "string") await tauriApi.cancelOperations(owner);
    else await tauriApi.cancelOperations();
  } catch (error) {
    if (owner !== get().operationOwner) return;
    set({ isOperationCanceling: false });
    useAppStore.getState().showError(localizedStableError(error, currentT()));
  }
}
