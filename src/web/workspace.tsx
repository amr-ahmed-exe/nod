import type { Bot } from '../shared/bots';
import { plainText } from '../shared/plain-text';
import { lazy, Suspense, type ReactNode, useEffect, useMemo, useRef, useState } from 'react';
import { ArrowLeft } from './components/common-icons';
import { RoomHeader, RoomList } from './components/chat-room';
import { ChatTop, BotNav, PanelProvider, NewBotDialog, Toasts, newBot } from './components/bots';
import {
  ChatBots,
  chatUnread,
  readChatCursors,
  botIdOf,
  botPath,
  writeChatCursor,
} from './lib/bots';
import { streamsForChat } from './lib/streams';
import type { useAppState } from './hooks/use-app-state';
import type { Artifact } from '../shared/contracts';
import { useChatUnread } from './hooks/use-chat-unread';
import { usePageData } from './hooks/use-page-data';
import { Button, Notice } from './components/ui';
import { ChatSkeleton } from './components/startup';
import { Sidebar } from './components/sidebar';
import { usePhoneLayout } from './hooks/use-phone-layout';
import { PageHeader, pagesWithOwnHeader } from './components/page-title';
import { useSleepNotice } from './lib/sleep-due';
import { chatListPath, navigate, replaceNavigation, sidebarItems } from './lib/navigation';
import { preparedWorkId } from '../shared/app-links';
import { parseClayAvatar } from '../shared/clay-avatar';
import { readUiPreference, writeUiPreference } from './lib/ui-preferences';
import type { AccountPreferences, SessionResponse } from '../shared/account';
import type { AccountControls } from './components/account-menu';
import { resolveBrowserRegion, setDateFormat } from './lib/date-format';
import { useBrowserTimeZone } from './hooks/use-browser-time-zone';
import { subscribeDesktopFocusMessage } from './lib/desktop';
import { api } from './lib/api';
import './components/editor-formatting.css';
import './components/feedback-discovery.css';
import './components/bots.css';
import './components/message-actions.css';
import './components/message-extras.css';
import './components/action-card.css';
import './components/schedule-run.css';
import './components/telegram-chat-link.css';
import './components/composer.css';
import './pages/chat.css';
import './pages/plan-controls.css';
import './components/emoji-picker.css';
import './components/audio-player.css';
import './components/artifact-drawer.css';
import './components/chat-room.css';
import { uiText, useInterfaceLanguage } from './lib/chat-language';
import './components/phone.css';
import { AppBoundary } from './components/app-boundary';

const Chat = lazy(() => import('./pages/chat').then((m) => ({ default: m.Chat })));
const BotChat = lazy(() => import('./pages/bot-chat').then((m) => ({ default: m.BotChat })));
const Apps = lazy(() =>
  Promise.all([
    import('./pages/apps'),
    import('./components/app-discovery-dialog.css'),
    import('./components/app-connection-dialog.css'),
    import('./components/app-account-manager.css'),
    import('./pages/apps.css'),
    import('./components/integration-card.css'),
  ]).then(([m]) => ({ default: m.Apps })),
);
const Channels = lazy(() =>
  Promise.all([
    import('./pages/channels'),
    import('./components/app-account-manager.css'),
    import('./pages/channels.css'),
    import('./components/integration-card.css'),
  ]).then(([m]) => ({ default: m.Channels })),
);
const Jobs = lazy(() => import('./pages/jobs').then((m) => ({ default: m.Jobs })));
const Artifacts = lazy(() => import('./pages/artifacts').then((m) => ({ default: m.Artifacts })));
const Scheduled = lazy(() =>
  Promise.all([
    import('./pages/tasks'),
    import('./pages/tasks.css'),
    import('./components/models.css'),
    import('./components/workspace-command.css'),
  ]).then(([m]) => ({ default: m.Scheduled })),
);
const PreparedWork = lazy(() =>
  import('./pages/prepared').then((m) => ({ default: m.PreparedWork })),
);
const PhoneTabs = lazy(() =>
  import('./components/phone-tabs').then((m) => ({ default: m.PhoneTabs })),
);
const MeetNods = lazy(() => import('./components/meet-nods'));

const noBots: Bot[] = [];

function useSavedDateFormat() {
  const { data } = usePageData<AccountPreferences>('/api/preferences');
  useEffect(() => {
    if (!data) return;
    let cancel = () => {};
    const update = () => {
      cancel();
      setDateFormat(data);
      const lookup = resolveBrowserRegion();
      const resolve = () => {
        if (lookup.next().done) setDateFormat(data);
        else schedule();
      };
      function schedule() {
        if (typeof window.requestIdleCallback === 'function') {
          const handle = window.requestIdleCallback(resolve, { timeout: 1000 });
          cancel = () => window.cancelIdleCallback(handle);
        } else {
          const handle = window.setTimeout(resolve, 0);
          cancel = () => window.clearTimeout(handle);
        }
      }
      schedule();
    };
    update();
    window.addEventListener('focus', update);
    window.addEventListener('languagechange', update);
    return () => {
      cancel();
      window.removeEventListener('focus', update);
      window.removeEventListener('languagechange', update);
    };
  }, [data]);
}

export type WorkspaceProps = {
  path: string;
  session: SessionResponse;
  account: AccountControls;
  onFeedback(): void;
  onDismissFeedbackDiscovery?(): void;
  initialFocusMessageId?: string;
  onFocusMessageHandled(): void;
  settings: ReactNode;
  covered?: boolean;
  onReturnToMemory?(): void;
};

export default function WorkspaceView({
  appState,
  path,
  session,
  account,
  onFeedback,
  onDismissFeedbackDiscovery,
  initialFocusMessageId,
  onFocusMessageHandled,
  settings,
  covered = false,
  onReturnToMemory,
}: WorkspaceProps & { appState: ReturnType<typeof useAppState> }) {
  const interfaceLanguage = useInterfaceLanguage();
  const { state, streams, error, connected, refresh, resetConversation, persistBotStreams } =
    appState;
  const unread = useChatUnread(session.user!.id, state);
  const phone = usePhoneLayout();
  useSleepNotice(Boolean(state?.sleepNotice));
  useSavedDateFormat();
  useBrowserTimeZone();
  const [panelHidden, setPanelHidden] = useState(
    () => readUiPreference('nod.side-panel') === 'hidden',
  );
  const [mainTools, setMainTools] = useState<HTMLDivElement | null>(null);
  const [chatVisited, setChatVisited] = useState(path === '/');
  const [pendingMessageFocus, setPendingMessageFocus] = useState<{
    messageId: string;
    taskId?: string;
    source?: string;
  }>();
  const [firstMessage] = useState(initialFocusMessageId);
  const [botFocus, setBotFocus] = useState<{ botId: string; messageId: string }>();
  useEffect(() => {
    if (botFocus && path !== botPath(botFocus.botId)) setBotFocus(undefined);
  }, [path]);
  useEffect(() => {
    if (initialFocusMessageId) onFocusMessageHandled();
  }, [initialFocusMessageId]);
  const [notificationTarget, setNotificationTarget] = useState<{
    threadId: string;
    messageId: string;
    botId?: string;
  } | null>();
  const [chatRequests, setChatRequests] = useState<
    Array<{ id: string; text: string; botId?: string }>
  >([]);
  const ownerId = session.user!.id;
  const openBotId = botIdOf(path);
  const [chatCursors, setChatCursors] = useState<Record<string, string>>(() =>
    readChatCursors(ownerId),
  );
  const bots = state?.bots ?? noBots;
  const selectChat = (path: string) => {
    void (async () => {
      try {
        await api(path, { method: 'POST' });
        await refresh();
      } catch {
        return;
      }
      navigate('/');
    })();
  };
  const activeRoom = state?.roomId
    ? state.rooms?.find((room) => room.id === state.roomId)
    : undefined;
  const openRoom = (id: string) => selectChat(`/api/rooms/${encodeURIComponent(id)}/select`);
  const navigateFromNav = (to: string) => {
    if (to === '/' && state?.roomId) selectChat('/api/bots/main/select');
    else navigate(to);
  };
  useEffect(() => {
    const open = (event: Event) => {
      const id = (event as CustomEvent<{ taskId?: unknown }>).detail?.taskId;
      const messageId =
        typeof id === 'string'
          ? state?.tasks?.find((task) => task.id === id)?.messageId
          : undefined;
      if (messageId)
        window.dispatchEvent(new CustomEvent('nod:focus-message', { detail: { messageId } }));
      else navigate('/');
    };
    window.addEventListener('nod:open-chat', open);
    return () => window.removeEventListener('nod:open-chat', open);
  }, [state?.tasks]);
  const openBot = bots.find((bot) => bot.id === openBotId);
  const shownBot = useRef<string | undefined>(undefined);
  if (openBot) shownBot.current = openBot.id;
  const botRemoved = Boolean(state && openBotId && !openBot && shownBot.current === openBotId);
  useEffect(() => {
    if (botRemoved && !covered) replaceNavigation('/');
  }, [botRemoved, covered]);
  const navPath = path === '/pages' ? '/artifacts' : path;
  const onList = path === chatListPath;
  const screen = onList ? 'list' : path === '/' || openBotId ? 'chat' : 'page';
  useEffect(() => {
    if (onList && !phone && !covered) replaceNavigation('/');
  }, [onList, phone, covered]);
  const chatTone = openBot ? parseClayAvatar(openBot.avatar)?.color : undefined;
  useEffect(() => {
    const changed = () => void refresh();
    window.addEventListener('nod:bots-changed', changed);
    return () => window.removeEventListener('nod:bots-changed', changed);
  }, [refresh]);
  const mainStreams = useMemo(() => streamsForChat(streams, null), [streams]);
  const mainState = useMemo(
    () =>
      state && {
        ...state,
        turns: state.turns.filter((turn) => !turn.botId),
        tasks: state.tasks
          ?.filter((task) => !task.botId || task.delegation)
          .map((task) =>
            task.delegation ? { ...task, messageId: task.delegation.messageId } : task,
          ),
        verificationRequests: state.verificationRequests?.filter((request) => !request.botId),
        activity: state.activity?.filter(
          (item) =>
            !item.botId || state.tasks?.some((task) => task.delegation && task.id === item.taskId),
        ),
      },
    [state],
  );
  const lastMain = state?.messages.findLast((message) => message.text.trim());
  const nodLine = useMemo(
    () =>
      lastMain
        ? `${lastMain.role === 'user' ? uiText('common.you') : ''}${plainText(lastMain.text)}`
        : '',
    [lastMain?.role, lastMain?.text, interfaceLanguage],
  );
  const nodWorking = Boolean(
    connected && state?.activity?.some((item) => !item.background && !item.botId),
  );
  const [introClosed, setIntroClosed] = useState(false);
  const [attachmentRequests, setAttachmentRequests] = useState<
    Array<{ id: string; artifact: Artifact; botId?: string }>
  >([]);
  const attachInChat = (artifact: Artifact, botId?: string) => {
    setAttachmentRequests((current) => [...current, { id: crypto.randomUUID(), artifact, botId }]);
    navigate(botId ? botPath(botId) : '/');
  };
  const handleAttachmentRequest = (id: string) =>
    setAttachmentRequests((current) => current.filter((request) => request.id !== id));
  const askInChat = (text: string, botId?: string) => {
    setChatRequests((current) => [...current, { id: crypto.randomUUID(), text, botId }]);
    navigate(botId ? botPath(botId) : '/');
  };
  const handleRequest = (id: string) =>
    setChatRequests((current) => current.filter((request) => request.id !== id));
  useEffect(() => subscribeDesktopFocusMessage(setNotificationTarget), []);
  useEffect(() => {
    if (notificationTarget === undefined || (notificationTarget && !state)) return;
    setNotificationTarget(undefined);
    if (notificationTarget && notificationTarget.threadId !== state?.threadId) return;
    const botId = notificationTarget?.botId;
    if (botId) {
      setBotFocus({ botId, messageId: notificationTarget.messageId });
      return navigate(botPath(botId));
    }
    navigate('/');
    if (notificationTarget)
      window.setTimeout(() =>
        window.dispatchEvent(
          new CustomEvent('nod:focus-message', {
            detail: { messageId: notificationTarget.messageId },
          }),
        ),
      );
  }, [notificationTarget, state]);
  useEffect(() => {
    const focusMessage = (event: Event) => {
      const detail = (
        event as CustomEvent<{
          messageId?: unknown;
          taskId?: unknown;
          botId?: unknown;
          source?: unknown;
        }>
      ).detail;
      if (typeof detail?.messageId !== 'string') return;
      if (typeof detail.botId === 'string') {
        setBotFocus({ botId: detail.botId, messageId: detail.messageId });
        return navigate(botPath(detail.botId));
      }
      if (!mainTools)
        setPendingMessageFocus({
          messageId: detail.messageId,
          taskId: typeof detail.taskId === 'string' ? detail.taskId : undefined,
          source: detail.source === 'memory' ? 'memory' : undefined,
        });
      navigate('/');
    };
    window.addEventListener('nod:focus-message', focusMessage);
    return () => window.removeEventListener('nod:focus-message', focusMessage);
  }, [mainTools]);
  useEffect(() => {
    if (path !== '/' || !mainTools) return;
    setChatVisited(true);
    if (pendingMessageFocus) {
      setPendingMessageFocus(undefined);
      window.dispatchEvent(new CustomEvent('nod:focus-message', { detail: pendingMessageFocus }));
    } else if (!chatVisited && !firstMessage) {
      const target = document.activeElement;
      if (target === document.body || target?.id === 'workspace' || target?.closest('.bot-nav')) {
        window.dispatchEvent(new Event('nod:focus-composer'));
      }
    }
  }, [path, mainTools, chatVisited, pendingMessageFocus, firstMessage]);
  const hasMessages = state ? state.messages.length > 0 : null;
  useEffect(() => {
    if (hasMessages !== null)
      writeUiPreference('nod.chat-layout', hasMessages ? 'conversation' : 'welcome');
  }, [hasMessages]);
  const [entering, setEntering] = useState(true);
  useEffect(() => {
    const timer = setTimeout(() => setEntering(false), 600);
    return () => clearTimeout(timer);
  }, []);
  useEffect(() => {
    writeUiPreference('nod.side-panel', panelHidden ? 'hidden' : 'shown');
  }, [panelHidden]);
  const shell = useRef<HTMLDivElement>(null);
  function toggleSidebar() {
    setPanelHidden((value) => !value);
  }
  return (
    <div
      ref={shell}
      data-tone={chatTone}
      data-screen={screen}
      className={`app-shell${entering ? ' shell-entering' : ''}`}
    >
      <PanelProvider
        path={path}
        bot={path === '/' ? undefined : openBot}
        available={path === '/' || Boolean(openBot)}
        ready={Boolean(state)}
        threadId={state?.threadId}
        tasks={state?.tasks ?? []}
        activity={connected ? (state?.activity ?? []) : []}
        onAsk={(text) => askInChat(text, path === '/' ? undefined : openBot?.id)}
      >
        <a href="#workspace" className="skip-link">
          {uiText('shell.skip_to')}
        </a>
        <Sidebar
          nav={
            <BotNav
              bots={bots}
              activity={state?.activity}
              activeId={openBotId}
              mainActive={path === '/' && !activeRoom}
              nodLine={nodLine}
              nodAt={lastMain?.createdAt}
              nodWorking={nodWorking}
              nodUnread={path !== '/' && (unread.count > 0 || unread.pending)}
              path={navPath}
              unread={(bot) => chatUnread(bot, chatCursors)}
              onNavigate={navigateFromNav}
              rooms={
                <RoomList
                  rooms={state?.rooms ?? []}
                  bots={bots}
                  activeId={path === '/' ? state?.roomId : undefined}
                  onOpen={openRoom}
                />
              }
              onSettings={(trigger) => account.onSettings('General', trigger)}
              rail={panelHidden}
            />
          }
          panelHidden={panelHidden}
          onToggle={toggleSidebar}
          onNavigate={navigate}
        />
        <ChatBots.Provider value={bots}>
          <div className="workspace-frame">
            <div className="workspace-body">
              <main id="workspace" className="main-workspace" tabIndex={-1}>
                {!pagesWithOwnHeader.has(navPath) && <PageHeader path={navPath} />}
                <Suspense fallback={<ChatSkeleton />}>
                  {(path === '/' || chatVisited) && (
                    <div className="chat-route chat-surface" hidden={path !== '/'}>
                      {state && <ChatTop room={activeRoom?.name} toolsRef={setMainTools} />}
                      {activeRoom && <RoomHeader room={activeRoom} bots={bots} refresh={refresh} />}
                      {state ? (
                        <Chat
                          room={activeRoom?.name}
                          turnTraces={session.capabilities.turnTraces === true}
                          onReset={
                            session.capabilities.turnTraces === true
                              ? (threadId) => resetConversation(threadId, true)
                              : undefined
                          }
                          ownerId={ownerId}
                          state={mainState!}
                          streams={mainStreams}
                          connected={connected}
                          refresh={refresh}
                          initialFocusMessageId={firstMessage}
                          onReturnToMemory={onReturnToMemory}
                          toolbarActions={path === '/' ? mainTools : null}
                          visible={path === '/'}
                          covered={covered}
                          readCursor={unread.cursor}
                          readUnavailable={unread.unavailable}
                          onReadLatest={unread.markRead}
                          onFeedback={onFeedback}
                          onDismissFeedbackDiscovery={
                            phone ? undefined : onDismissFeedbackDiscovery
                          }
                          requestedMessage={chatRequests.find((request) => !request.botId)}
                          onRequestHandled={handleRequest}
                          requestedAttachment={attachmentRequests.find((request) => !request.botId)}
                          onAttachmentHandled={handleAttachmentRequest}
                        />
                      ) : error ? (
                        <div className="initial-loading">
                          <Notice>{error}</Notice>
                          <Button variant="outline" onClick={() => void refresh()}>
                            {uiText('common.try')}
                          </Button>
                        </div>
                      ) : (
                        <ChatSkeleton />
                      )}
                    </div>
                  )}
                </Suspense>
                <Suspense fallback={<ChatSkeleton />}>
                  {openBot && state && (
                    <BotChat
                      key={openBot.id}
                      bot={openBot}
                      focusMessageId={
                        botFocus?.botId === openBot.id ? botFocus.messageId : undefined
                      }
                      onReturnToMemory={onReturnToMemory}
                      ownerId={ownerId}
                      state={state}
                      streams={streams}
                      onMessagesLoaded={(messages, settledTurnIds) =>
                        persistBotStreams(openBot.id, messages, settledTurnIds)
                      }
                      connected={connected}
                      refresh={refresh}
                      visible
                      covered={covered}
                      onNavigate={navigate}
                      onRead={(chatId, at) => setChatCursors(writeChatCursor(ownerId, chatId, at))}
                      onFeedback={onFeedback}
                      requestedMessage={chatRequests.find(
                        (request) => request.botId === openBot.id,
                      )}
                      onRequestHandled={handleRequest}
                      requestedAttachment={attachmentRequests.find(
                        (request) => request.botId === openBot.id,
                      )}
                      onAttachmentHandled={handleAttachmentRequest}
                    />
                  )}
                </Suspense>
                <AppBoundary key={path} ownerId={ownerId}>
                  <Suspense fallback={null}>
                    {path === '/apps' && (
                      <Apps key={ownerId} configuration={state?.configuration} onAsk={askInChat} />
                    )}
                    {path === '/channels' && <Channels />}
                    {path === '/jobs' && <Jobs />}
                    {(path === '/artifacts' || path === '/pages') && (
                      <Artifacts view={path} bots={bots} onAttach={attachInChat} />
                    )}
                    {path === '/tasks' && (
                      <Scheduled
                        onAsk={askInChat}
                        activity={connected ? state?.activity : undefined}
                      />
                    )}
                    {preparedWorkId(path) && <PreparedWork key={path} id={preparedWorkId(path)!} />}
                  </Suspense>
                </AppBoundary>
                <Suspense fallback={null}>{settings}</Suspense>
                {!preparedWorkId(path) &&
                  !onList &&
                  !(openBotId && (openBot || !state || botRemoved)) &&
                  !sidebarItems.some((item) => item.path === navPath) && (
                    <div className="empty-state">
                      <h1>{uiText('shell.this')}</h1>
                      <Button variant="outline" onClick={() => navigate('/')}>
                        <ArrowLeft size={16} />
                        {uiText('shell.back_to')}
                      </Button>
                    </div>
                  )}
                {state && (error || !connected) && (
                  <div className="connection-notice">
                    <Notice kind={error ? 'error' : 'info'}>
                      {error || uiText('common.reconnecting')}
                    </Notice>
                  </div>
                )}
              </main>
            </div>
          </div>
        </ChatBots.Provider>
        {phone && screen !== 'chat' && (
          <Suspense fallback={null}>
            <PhoneTabs
              path={navPath}
              onSettings={() => account.onSettings('General')}
              onFeedback={onFeedback}
            />
          </Suspense>
        )}
      </PanelProvider>
      <NewBotDialog bots={bots} onCreated={(bot) => navigate(botPath(bot.id))} />
      {state && !account.botsIntroSeen && !introClosed && (
        <Suspense fallback={null}>
          <MeetNods
            onDone={() => {
              setIntroClosed(true);
              void account.onBotsIntroSeen();
            }}
            onCreate={newBot}
          />
        </Suspense>
      )}
      <Toasts />
    </div>
  );
}
