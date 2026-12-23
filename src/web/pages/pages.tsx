import {
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type HTMLAttributes,
  type ReactNode,
} from 'react';
import {
  pageTitleLength,
  type PageFile,
  type PageSource,
  type PageVersion,
  type PageView,
} from '../../shared/pages';
import { ActionMenu, ActionMenuItem } from '../components/action-menu';
import { useArtifactDrawer } from '../components/artifact-context';
import { ArtifactWorkspace } from '../components/artifact-workspace';
import { PageHeader } from '../components/page-title';
import { FileGlyph } from '../components/attachment-glyph';
import type { ImagePreview } from '../components/attachment-images';
import { Ellipsis, LayoutDashboard } from '../components/icons';
import {
  AlertDialog,
  Button,
  Dialog,
  DialogContent,
  DialogTitle,
  Field,
  Input,
  Loading,
  Notice,
} from '../components/ui';
import { usePageData } from '../hooks/use-page-data';
import { api, ApiError, errorMessage, post } from '../lib/api';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import { navigate, replaceNavigation } from '../lib/navigation';

const pageParameter = () => new URLSearchParams(window.location.search).get('page');

function subscribeLocation(listener: () => void) {
  window.addEventListener('popstate', listener);
  return () => window.removeEventListener('popstate', listener);
}

const versionKey = (page: PageView, revision: number) =>
  revision === page.revision ? page.id : `${page.id}:${revision}`;

function pagePreview(id: string, name: string, file: PageFile | null): ImagePreview[] {
  return file ? [{ ...file, id, name: `${name}.html`, mimeType: 'text/html', page: true }] : [];
}

function updatedBy(source: PageSource) {
  if (source.kind === 'owner') return 'by you';
  if (source.kind === 'schedule')
    return source.title ? `by the schedule “${source.title}”` : 'by a schedule';
  return 'in chat';
}

function History({
  page,
  onView,
  onRestored,
}: {
  page: PageView;
  onView(version: PageVersion): void;
  onRestored(): Promise<void>;
}) {
  const drawer = useArtifactDrawer();
  const format = useDateFormat();
  const { data, error, refresh } = usePageData<PageVersion[]>(`/api/pages/${page.id}/versions`);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState('');
  const restore = async (revision: number) => {
    setBusy(true);
    setFailed('');
    try {
      await post(`/api/pages/${page.id}/versions/${revision}/restore`, { revision: page.revision });
      if (drawer.selectedId) drawer.open(page.id);
    } catch (cause) {
      setFailed(errorMessage(cause));
    }
    await Promise.all([onRestored(), refresh()]);
    setBusy(false);
  };
  if (error && !data)
    return (
      <>
        <Notice>The versions could not be loaded. {error}</Notice>
        <Button variant="outline" onClick={() => void refresh()}>
          Try again
        </Button>
      </>
    );
  if (!data)
    return (
      <div role="status">
        <Loading label="Loading versions" />
      </div>
    );
  return (
    <>
      {failed && <Notice>{failed}</Notice>}
      <ol className="pages-history" aria-label={`Versions of ${page.title}`}>
        {data.map((version) => {
          const current = version.revision === page.revision;
          const shown = drawer.selectedId === versionKey(page, version.revision);
          return (
            <li key={version.revision} aria-current={shown || undefined}>
              <span>
                Version {version.revision}
                {current && ' (current)'} ·{' '}
                <time dateTime={version.createdAt}>
                  {formatDateTime(version.createdAt, format)}
                </time>{' '}
                · {updatedBy(version.source)}
              </span>
              <div>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={shown || !version.file}
                  aria-label={`View version ${version.revision}`}
                  onClick={() => onView(version)}
                >
                  View
                </Button>
                {!current && (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy || !version.file}
                    aria-label={`Make version ${version.revision} the current version`}
                    onClick={() => void restore(version.revision)}
                  >
                    Make it the current version
                  </Button>
                )}
              </div>
            </li>
          );
        })}
      </ol>
    </>
  );
}

function RenamePage({
  page,
  refresh,
  onClose,
}: {
  page: PageView;
  refresh(): Promise<void>;
  onClose(): void;
}) {
  const [title, setTitle] = useState(page.title);
  const [from, setFrom] = useState<string | undefined>(page.title);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  return (
    <>
      <DialogTitle>Rename page</DialogTitle>
      <form
        className="pages-rename"
        onSubmit={async (event) => {
          event.preventDefault();
          setBusy(true);
          setError('');
          try {
            await api(`/api/pages/${page.id}`, {
              method: 'PATCH',
              body: JSON.stringify({ title, current: from }),
            });
            await refresh();
            onClose();
          } catch (cause) {
            if (cause instanceof ApiError && cause.status === 409) setFrom(undefined);
            setError(errorMessage(cause));
            setBusy(false);
          }
        }}
      >
        <Field label="Name">
          <Input
            value={title}
            maxLength={pageTitleLength}
            required
            onChange={(event) => setTitle(event.target.value)}
          />
        </Field>
        {error && <Notice>{error}</Notice>}
        <div className="dialog-actions">
          <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={busy || !title.trim()}>
            {busy ? 'Saving…' : 'Save'}
          </Button>
        </div>
      </form>
    </>
  );
}

function DeletePage({
  page,
  refresh,
  onClose,
}: {
  page: PageView;
  refresh(): Promise<void>;
  onClose(): void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const remove = async () => {
    setBusy(true);
    setError('');
    try {
      await api(`/api/pages/${page.id}`, { method: 'DELETE' });
      if (pageParameter() === page.id) replaceNavigation('/pages');
      onClose();
      await refresh();
    } catch (cause) {
      setError(errorMessage(cause));
      setBusy(false);
    }
  };
  return (
    <>
      <DialogTitle>Delete {page.title}?</DialogTitle>
      <p className="field-hint">
        The page and its history are removed from Pages. Its files stay in Files until you delete
        them there. This cannot be undone.
      </p>
      {error && <Notice>{error}</Notice>}
      <div className="dialog-actions">
        <Button variant="ghost" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
        <Button variant="destructive" disabled={busy} onClick={() => void remove()}>
          Delete
        </Button>
      </div>
    </>
  );
}

function PageRow({
  page,
  refresh,
  onView,
}: {
  page: PageView;
  refresh(): Promise<void>;
  onView(version: PageVersion): void;
}) {
  const drawer = useArtifactDrawer();
  const format = useDateFormat();
  const [history, setHistory] = useState(false);
  const [dialog, setDialog] = useState<'rename' | 'delete' | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const close = () => setDialog(null);
  const archive = async () => {
    setBusy(true);
    setError('');
    try {
      await post(`/api/pages/${page.id}/${page.archivedAt ? 'unarchive' : 'archive'}`);
      await refresh();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  };
  const actions = [
    page.source.kind === 'schedule' && { label: 'Open schedules', run: () => navigate('/tasks') },
    (page.source.kind === 'chat' || page.source.kind === 'task') && {
      label: 'Open chat',
      run: () => navigate('/'),
    },
    { label: history ? 'Hide history' : 'History', run: () => setHistory(!history) },
    { label: 'Rename', run: () => setDialog('rename') },
    { label: page.archivedAt ? 'Unarchive' : 'Archive', run: () => void archive() },
    { label: 'Delete', run: () => setDialog('delete'), destructive: true },
  ].filter((action) => action !== false);
  return (
    <li>
      <div className="artifacts-card">
        <button
          type="button"
          className="artifacts-card-open"
          disabled={!page.file}
          aria-current={drawer.selectedId?.startsWith(page.id) || undefined}
          onClick={(event) =>
            drawer.open(page.id, { element: event.currentTarget, keyboard: event.detail === 0 })
          }
        >
          <span className="artifacts-card-glyph" data-type="docs" aria-hidden="true">
            <FileGlyph name="page.html" mimeType="text/html" size={20} />
          </span>
          <span className="artifacts-card-details">
            <span className="artifacts-card-title">{page.title}</span>
            <span className="artifacts-card-meta">
              {page.file ? (
                <span className="pages-updated">
                  Updated{' '}
                  <time dateTime={page.updatedAt}>{formatDateTime(page.updatedAt, format)}</time>{' '}
                  {updatedBy(page.source)}
                </span>
              ) : (
                'The file of this page is no longer available.'
              )}
            </span>
          </span>
        </button>
        <ActionMenu
          label={`Actions for ${page.title}`}
          className="artifacts-card-action"
          disabled={busy}
          trigger={
            <Button variant="ghost" size="icon" title="Page actions">
              <Ellipsis size={18} aria-hidden="true" />
            </Button>
          }
        >
          {(closeMenu) =>
            actions.map((action) => (
              <ActionMenuItem
                key={action.label}
                destructive={'destructive' in action}
                onClick={() => {
                  closeMenu();
                  action.run();
                }}
              >
                {action.label}
              </ActionMenuItem>
            ))
          }
        </ActionMenu>
      </div>
      {error && <Notice>{error}</Notice>}
      {history && (
        <History
          page={page}
          onView={(version) => {
            onView(version);
            drawer.open(versionKey(page, version.revision));
          }}
          onRestored={refresh}
        />
      )}
      <Dialog open={dialog === 'rename'} onOpenChange={(open) => !open && close()}>
        <DialogContent aria-describedby={undefined}>
          <RenamePage page={page} refresh={refresh} onClose={close} />
        </DialogContent>
      </Dialog>
      <AlertDialog open={dialog === 'delete'} onOpenChange={(open) => !open && close()}>
        <DialogContent>
          <DeletePage page={page} refresh={refresh} onClose={close} />
        </DialogContent>
      </AlertDialog>
    </li>
  );
}

function OpenedPage({ requested, available }: { requested: string | null; available: boolean }) {
  const { selectedId, open } = useArtifactDrawer();
  const selected = selectedId?.split(':')[0] ?? null;
  const last = useRef<string | null>(null);
  useEffect(() => {
    if (requested && available && requested !== selected) open(requested);
  }, [requested, available]);
  useEffect(() => {
    if (last.current === selected) return;
    last.current = selected;
    if (selected !== requested) replaceNavigation(selected ? `/pages?page=${selected}` : '/pages');
  }, [selected]);
  return null;
}

export function Pages({ tabs, panel }: { tabs: ReactNode; panel: HTMLAttributes<HTMLDivElement> }) {
  const { data, error, refresh } = usePageData<PageView[]>('/api/pages');
  const requested = useSyncExternalStore(subscribeLocation, pageParameter);
  const [expanded, setExpanded] = useState(false);
  const [viewing, setViewing] = useState<{ pageId: string; version: PageVersion } | null>(null);
  const pages = data ?? [];
  const active = pages.filter((page) => !page.archivedAt);
  const archived = pages.filter((page) => page.archivedAt);
  const showArchived = expanded || archived.some((page) => page.id === requested);
  const shown = showArchived ? [...active, ...archived] : active;
  const files = shown.flatMap((page) => {
    const current = pagePreview(page.id, page.title, page.file);
    if (viewing?.pageId !== page.id || viewing.version.revision === page.revision) return current;
    const { revision, file } = viewing.version;
    return [
      ...current,
      ...pagePreview(versionKey(page, revision), `${page.title} (version ${revision})`, file),
    ];
  });
  const rows = (listed: PageView[]) => (
    <ul className="artifacts-grid is-list">
      {listed.map((page) => (
        <PageRow
          key={page.id}
          page={page}
          refresh={refresh}
          onView={(version) => setViewing({ pageId: page.id, version })}
        />
      ))}
    </ul>
  );
  return (
    <ArtifactWorkspace files={files} className="artifacts-workspace">
      <OpenedPage requested={requested} available={files.some((file) => file.id === requested)} />
      <div className="artifacts-scroll">
        <PageHeader path="/artifacts" large />
        <div
          className="content-page secondary-page artifacts-page"
          data-analytics-private
          {...panel}
        >
          {tabs}
          {error && (
            <>
              <Notice>Your pages could not be loaded. {error}</Notice>
              <Button variant="outline" onClick={() => void refresh()}>
                Try again
              </Button>
            </>
          )}
          {data && requested && !pages.some((page) => page.id === requested) && (
            <Notice kind="info">That page is no longer in Pages.</Notice>
          )}
          {!data ? (
            !error && (
              <div role="status">
                <Loading label="Loading pages" />
              </div>
            )
          ) : !pages.length ? (
            <section className="artifacts-empty" aria-labelledby="pages-empty-title">
              <span className="artifacts-empty-icon" aria-hidden="true">
                <LayoutDashboard size={32} />
              </span>
              <h2 id="pages-empty-title">No pages yet</h2>
              <p>
                Ask Nod in chat for a page, such as “make a page that tracks my reading list and
                update it every morning”. To keep an HTML file, open it and select Keep in Pages.
              </p>
            </section>
          ) : (
            <>
              {!active.length && (
                <p className="artifacts-no-results">All your pages are archived.</p>
              )}
              {active.length > 0 && rows(active)}
              {archived.length > 0 && (
                <Button
                  className="pages-archived"
                  variant="ghost"
                  size="sm"
                  aria-expanded={showArchived}
                  onClick={() => {
                    if (archived.some((page) => page.id === requested)) replaceNavigation('/pages');
                    setExpanded(!showArchived);
                  }}
                >
                  Archived ({archived.length})
                </Button>
              )}
              {archived.length > 0 && showArchived && rows(archived)}
            </>
          )}
        </div>
      </div>
    </ArtifactWorkspace>
  );
}
