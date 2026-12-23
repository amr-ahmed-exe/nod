import { useEffect, useRef, useState } from 'react';
import { Trash2 } from './icons';
import {
  AlertDialog,
  AlertDialogTrigger,
  Button,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Notice,
} from './ui';
import type { Schedule } from '../../shared/contracts';
import { api, ApiError, errorMessage, requestAccountVersion } from '../lib/api';
import { pageDataCache } from '../lib/page-data-cache';
import {
  reconcileSchedule,
  schedulesPath,
  uncertainScheduleMutation,
} from '../lib/schedule-reconciliation';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function DeletePlan({ id, title }: { id: string; title: string }) {
  useInterfaceLanguage();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [uncertain, setUncertain] = useState(false);
  const [retryable, setRetryable] = useState(false);
  const [error, setError] = useState('');
  const request = useRef<AbortController | null>(null);
  useEffect(() => () => request.current?.abort(), []);
  function removed(schedules?: Schedule[]) {
    setOpen(false);
    setError('');
    setUncertain(false);
    setRetryable(false);
    pageDataCache.update<Schedule[]>(
      schedulesPath,
      (items) => schedules ?? (items ? items.filter((item) => item.id !== id) : null),
    );
    void pageDataCache.refresh(schedulesPath, true);
    queueMicrotask(() =>
      document.querySelector<HTMLButtonElement>('.secondary-heading button')?.focus(),
    );
  }
  async function verify(controller: AbortController, accountVersion: number, checked = false) {
    const result = await reconcileSchedule(
      id,
      (schedule) => schedule === undefined,
      accountVersion,
      controller.signal,
    );
    if (result.status === 'aborted') return;
    if (result.status === 'confirmed') {
      removed(result.schedules);
      return;
    }
    if (result.schedules) pageDataCache.update<Schedule[]>(schedulesPath, () => result.schedules!);
    const canRetry = checked && result.schedules?.some((schedule) => schedule.id === id) === true;
    setUncertain(true);
    setRetryable(canRetry);
    setError(
      canRetry
        ? uiText('usage.the_deletion_may_still_finish')
        : uiText('usage.the_deletion_may_still_finish_2'),
    );
  }
  async function remove(retrying = false) {
    if (request.current || (uncertain && !retrying)) return;
    const controller = new AbortController();
    request.current = controller;
    setBusy(true);
    setUncertain(false);
    setRetryable(false);
    setError('');
    const accountVersion = requestAccountVersion();
    try {
      await api(`${schedulesPath}/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        signal: AbortSignal.any([controller.signal, AbortSignal.timeout(45_000)]),
      });
      if (controller.signal.aborted || accountVersion !== requestAccountVersion()) return;
      removed();
    } catch (cause) {
      if (controller.signal.aborted || accountVersion !== requestAccountVersion()) return;
      if (uncertainScheduleMutation(cause) || (cause instanceof ApiError && cause.status === 404))
        await verify(controller, accountVersion);
      else {
        setError(errorMessage(cause));
        void pageDataCache.refresh(schedulesPath, true);
      }
    } finally {
      if (request.current === controller) request.current = null;
      if (!controller.signal.aborted) {
        setBusy(false);
      }
    }
  }
  async function check() {
    if (request.current || !uncertain) return;
    const controller = new AbortController();
    request.current = controller;
    setBusy(true);
    try {
      await verify(controller, requestAccountVersion(), true);
    } finally {
      if (request.current === controller) request.current = null;
      if (!controller.signal.aborted) setBusy(false);
    }
  }
  function retry() {
    if (retryable) void remove(true);
  }
  function close() {
    setOpen(false);
    setRetryable(false);
  }
  return (
    <AlertDialog
      open={open}
      onOpenChange={(value) => {
        if (busy) return;
        if (value) setOpen(true);
        else close();
      }}
    >
      <AlertDialogTrigger
        render={
          <Button
            variant="ghost"
            size="icon"
            aria-label={uiText('usage.delete_schedule', { title })}
            title={uiText('common.delete')}
            onClick={() => !uncertain && setError('')}
          />
        }
      >
        <Trash2 size={16} aria-hidden="true" />
      </AlertDialogTrigger>
      <DialogContent
        className="delete-plan-dialog"
        initialFocus={() => document.querySelector<HTMLButtonElement>('[data-keep-plan]')}
      >
        <DialogTitle>{uiText('common.delete_schedule')}</DialogTitle>
        <DialogDescription>
          {title}
          <span>{uiText('usage.future_runs_will_stop_past')}</span>
        </DialogDescription>
        {error && <Notice kind={uncertain ? 'info' : 'error'}>{error}</Notice>}
        <div className="delete-plan-actions">
          <Button variant="ghost" data-keep-plan disabled={busy} onClick={close}>
            {uncertain ? uiText('common.close') : uiText('common.keep_schedule')}
          </Button>
          {uncertain && (
            <>
              <Button variant="outline" disabled={busy} onClick={() => void check()}>
                {uiText('common.check_status')}
              </Button>
              {retryable && (
                <Button variant="destructive" disabled={busy} onClick={retry}>
                  {uiText('usage.try_deleting_again')}
                </Button>
              )}
            </>
          )}
          <Button variant="destructive" disabled={busy || uncertain} onClick={() => void remove()}>
            {busy ? uiText('common.deleting') : uiText('common.delete_schedule_2')}
          </Button>
        </div>
      </DialogContent>
    </AlertDialog>
  );
}
