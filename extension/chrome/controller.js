import { runInPage } from './page.js';
import { checkPublicHttpUrl, isPublicAddress } from './url-guard.js';

export const HOST_NAME = 'com.nodrs.chrome';
const DISCONNECT_KEY = 'nod_chrome_disconnected';
const MANAGED_KEY = 'nod_managed_tabs';
const RECONNECT_ALARM = 'nod-reconnect';
const GROUP_TITLE = 'Nod';
const FAST_RETRY_LIMIT_MS = 30000;
const LOAD_TIMEOUT_MS = 15000;
const MOST_SERVED = 500;
const CONTROL_OPS = new Set(['click', 'type', 'press']);
const MOVED = 'The tab moved to another site; ask again.';
const PRIVATE_SERVER = 'The page was served from a private network address, so Nod released it.';
const siteOf = (url) => new URL(url).origin;
const privateServer = (ip) =>
  typeof ip === 'string' && ip !== '' && !isPublicAddress(ip.replace(/^\[|\]$/g, ''));

class StepError extends Error {
  constructor(code, reason) {
    super(`${code}: ${reason}`);
  }
}

export function createController(api) {
  let port = null;
  let connected = false;
  let disconnectedByUser = false;
  let pausedByHost = false;
  let lastError = '';
  let reconnectTimer = null;
  let reconnectDelayMs = 1000;
  let groupId = null;
  let activeTab = null;
  let stopGeneration = 0;
  let managedLoad = null;
  const cancelledSteps = new Set();
  const servedFrom = new Map();

  const version = () => api.runtime.getManifest().version;

  const validEntry = (entry) =>
    entry !== null &&
    typeof entry === 'object' &&
    (entry.origin === 'opened' || entry.origin === 'adopted') &&
    typeof entry.chat === 'string' &&
    typeof entry.site === 'string';

  const managedTabs = () => {
    managedLoad ??= api.storage.session
      .get(MANAGED_KEY)
      .then(async (stored) => {
        const map = new Map();
        for (const [id, entry] of Object.entries(stored?.[MANAGED_KEY] ?? {})) {
          if (!validEntry(entry)) continue;
          try {
            await api.tabs.get(Number(id));
            map.set(Number(id), entry);
          } catch {}
        }
        return map;
      })
      .catch(() => new Map());
    return managedLoad;
  };

  const saveManaged = async (map) => {
    try {
      await api.storage.session.set({ [MANAGED_KEY]: Object.fromEntries(map) });
    } catch {}
  };

  const addManaged = async (tabId, entry) => {
    const map = await managedTabs();
    map.set(tabId, entry);
    await saveManaged(map);
  };

  const bindSite = async (tabId, site) => {
    const map = await managedTabs();
    const entry = map.get(tabId);
    if (!entry) return;
    map.set(tabId, { ...entry, site });
    await saveManaged(map);
  };

  const dropManaged = async (tabId) => {
    const map = await managedTabs();
    if (map.delete(tabId)) await saveManaged(map);
    if (activeTab?.id === tabId) activeTab = null;
  };

  const chatOf = (request) => {
    if (typeof request?.chat !== 'string' || request.chat === '') {
      throw new StepError('BAD_REQUEST', 'The chat is required.');
    }
    return request.chat;
  };

  const requireManaged = async (request) => {
    const tabId = Number(request.tabId);
    if (!Number.isInteger(tabId)) throw new StepError('BAD_REQUEST', 'A tab id is required.');
    const entry = (await managedTabs()).get(tabId);
    if (!entry) {
      throw new StepError(
        'POLICY_DENIED',
        'Nod can only use tabs it opened or tabs you shared with it.',
      );
    }
    if (entry.chat !== chatOf(request)) throw new StepError('POLICY_DENIED', MOVED);
    return { tabId, entry, origin: entry.origin };
  };

  const requireOnSite = async (request) => {
    const { tabId, entry, origin } = await requireManaged(request);
    const checked = publicTab(await api.tabs.get(tabId));
    if (siteOf(checked.url) !== entry.site) throw new StepError('POLICY_DENIED', MOVED);
    if (privateServer(servedFrom.get(tabId))) {
      await releaseOrClose(tabId, origin);
      throw new StepError('POLICY_DENIED', PRIVATE_SERVER);
    }
    return { tabId, entry, origin, checked };
  };

  const assertRunnable = (request, generation) => {
    if (generation !== stopGeneration) throw new StepError('STOPPED', 'Chrome work was stopped.');
    if (typeof request?.step === 'string' && cancelledSteps.has(request.step)) {
      throw new StepError('CANCELLED', 'The step was cancelled.');
    }
    if (typeof request?.deadline === 'number' && Date.now() > request.deadline) {
      throw new StepError('CANCELLED', 'The step expired before it could run.');
    }
  };

  const readDisconnected = async () => {
    try {
      const stored = await api.storage.local.get(DISCONNECT_KEY);
      disconnectedByUser = Boolean(stored?.[DISCONNECT_KEY]);
    } catch {
      disconnectedByUser = false;
    }
    return disconnectedByUser;
  };

  const writeDisconnected = async (value) => {
    disconnectedByUser = Boolean(value);
    try {
      await api.storage.local.set({ [DISCONNECT_KEY]: disconnectedByUser });
    } catch {}
  };

  const send = (message) => {
    if (!port) return;
    try {
      port.postMessage(message);
    } catch {
      connected = false;
    }
  };

  const clearWork = () => {
    activeTab = null;
  };

  const closePort = () => {
    const current = port;
    port = null;
    connected = false;
    if (current) {
      try {
        current.disconnect();
      } catch {}
    }
  };

  const cancelReconnect = () => {
    if (reconnectTimer) clearTimeout(reconnectTimer);
    reconnectTimer = null;
  };

  const scheduleReconnect = () => {
    if (disconnectedByUser || pausedByHost || reconnectTimer) return;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      void connect();
    }, reconnectDelayMs);
    reconnectDelayMs = Math.min(reconnectDelayMs * 2, FAST_RETRY_LIMIT_MS);
  };

  const connect = async () => {
    if (await readDisconnected()) return;
    if (port) return;
    try {
      const next = api.runtime.connectNative(HOST_NAME);
      port = next;
      next.onMessage.addListener((message) => {
        if (port === next) void handleHostMessage(message);
      });
      next.onDisconnect.addListener(() => {
        if (port !== next) return;
        const reason = api.runtime.lastError?.message;
        if (reason && !lastError) lastError = reason;
        port = null;
        connected = false;
        clearWork();
        scheduleReconnect();
      });
      send({
        type: 'hello',
        extensionId: api.runtime.id,
        version: version(),
        profileName: 'Chrome',
      });
    } catch (error) {
      port = null;
      connected = false;
      lastError = error instanceof Error ? error.message : String(error);
      scheduleReconnect();
    }
  };

  const ensureGroup = async (tabId) => {
    try {
      if (groupId === null) {
        const [existing] = await api.tabGroups.query({ title: GROUP_TITLE });
        groupId = existing?.id ?? null;
      }
      if (groupId !== null) {
        try {
          await api.tabs.group({ groupId, tabIds: [tabId] });
          return;
        } catch {
          groupId = null;
        }
      }
      groupId = await api.tabs.group({ tabIds: [tabId] });
      await api.tabGroups.update(groupId, { title: GROUP_TITLE, color: 'blue', collapsed: false });
    } catch {
      groupId = null;
    }
  };

  const waitForLoad = async (tabId) => {
    const existing = await api.tabs.get(tabId);
    if (existing.status === 'complete') return existing;
    return new Promise((resolve) => {
      const finish = async (tab) => {
        clearTimeout(timer);
        api.tabs.onUpdated.removeListener(listener);
        api.tabs.onRemoved.removeListener(closed);
        resolve(tab);
      };
      const listener = (id, info, tab) => {
        if (id === tabId && info.status === 'complete') void finish(tab);
      };
      const closed = (id) => {
        if (id === tabId) void finish(null);
      };
      const timer = setTimeout(
        () => void api.tabs.get(tabId).then(finish, () => finish(null)),
        LOAD_TIMEOUT_MS,
      );
      api.tabs.onUpdated.addListener(listener);
      api.tabs.onRemoved.addListener(closed);
    });
  };

  const publicTab = (tab) => {
    if (!tab || typeof tab.id !== 'number') {
      throw new StepError('STALE_REF', 'The tab is no longer open.');
    }
    const checked = checkPublicHttpUrl(tab.url || '');
    if (!checked.ok) throw new StepError('POLICY_DENIED', checked.reason);
    return checked;
  };

  const remember = (tabId, checked, title) => {
    activeTab = { id: tabId, url: checked.url, host: checked.host, title: title || '' };
  };

  const page = async (tabId, kind, data) => {
    const [injected] = await api.scripting.executeScript({
      target: { tabId },
      func: runInPage,
      args: [kind, data],
    });
    const result = injected?.result;
    if (!result) throw new StepError('STALE_REF', 'The page did not answer.');
    if (typeof result.error === 'string') throw new Error(result.error);
    return result;
  };

  const openTab = async (request) => {
    const chat = chatOf(request);
    const checked = checkPublicHttpUrl(String(request.url || ''));
    if (!checked.ok) throw new StepError('POLICY_DENIED', checked.reason);
    const created = await api.tabs.create({ url: checked.url, active: false });
    if (typeof created.id !== 'number') throw new Error('Chrome could not open a tab.');
    await addManaged(created.id, { origin: 'opened', chat, site: siteOf(checked.url) });
    await ensureGroup(created.id);
    const loaded = await waitForLoad(created.id);
    if (privateServer(servedFrom.get(created.id))) {
      await dropManaged(created.id);
      await api.tabs.remove(created.id).catch(() => {});
      throw new StepError('POLICY_DENIED', PRIVATE_SERVER);
    }
    if (!loaded) throw new StepError('STALE_REF', 'The tab was closed while it loaded.');
    const final = checkPublicHttpUrl(loaded.url || checked.url);
    if (!final.ok) {
      await dropManaged(created.id);
      await api.tabs.remove(created.id).catch(() => {});
      throw new StepError('POLICY_DENIED', `Redirected to a blocked address (${final.reason}).`);
    }
    remember(created.id, final, loaded.title);
    return { tabId: created.id, url: final.url, title: loaded.title || '' };
  };

  const navigateTab = async (request) => {
    const { tabId, origin } = await requireManaged(request);
    const checked = checkPublicHttpUrl(String(request.url || ''));
    if (!checked.ok) throw new StepError('POLICY_DENIED', checked.reason);
    await bindSite(tabId, siteOf(checked.url));
    servedFrom.delete(tabId);
    await api.tabs.update(tabId, { url: checked.url });
    const loaded = await waitForLoad(tabId);
    if (privateServer(servedFrom.get(tabId))) {
      if ((await managedTabs()).has(tabId)) await releaseOrClose(tabId, origin);
      throw new StepError('POLICY_DENIED', PRIVATE_SERVER);
    }
    if (!loaded) throw new StepError('STALE_REF', 'The tab was closed while it loaded.');
    const final = checkPublicHttpUrl(loaded.url || checked.url);
    if (!final.ok) {
      await releaseOrClose(tabId, origin);
      throw new StepError('POLICY_DENIED', `Redirected to a blocked address (${final.reason}).`);
    }
    remember(tabId, final, loaded.title);
    return { tabId, url: final.url, title: loaded.title || '' };
  };

  const releaseOrClose = async (tabId, origin) => {
    await dropManaged(tabId);
    if (origin === 'opened') {
      await api.tabs.remove(tabId).catch(() => {});
    } else {
      await api.tabs.goBack(tabId).catch(() => {});
    }
  };

  const snapshotTab = async (request) => {
    const { tabId, checked } = await requireOnSite(request);
    const result = await page(tabId, 'snapshot', {});
    const final = checkPublicHttpUrl(result.url);
    if (!final.ok) throw new StepError('POLICY_DENIED', final.reason);
    const after = await requireOnSite(request);
    if (siteOf(final.url) !== after.entry.site) throw new StepError('POLICY_DENIED', MOVED);
    remember(tabId, final, result.title);
    return { tabId, ...result, host: checked.host };
  };

  const inspectControl = async (request, tabId, ref) => {
    await requireOnSite(request);
    const found = await page(tabId, 'inspect', { ref });
    for (const target of [found.href, found.formTarget]) {
      if (typeof target === 'string' && /^https?:/i.test(target)) {
        const checked = checkPublicHttpUrl(target);
        if (!checked.ok) throw new StepError('POLICY_DENIED', checked.reason);
      }
    }
    return found;
  };

  const inspectOp = async (request) => {
    const { tabId } = await requireManaged(request);
    const found = await inspectControl(request, tabId, String(request.ref || ''));
    return { tabId, ...found };
  };

  const approvedSite = (request, url) =>
    Array.isArray(request.allowedSites) && request.allowedSites.includes(siteOf(url));

  const controlOp = async (request, generation) => {
    const { tabId } = await requireManaged(request);
    const ref = String(request.ref || '');
    assertRunnable(request, generation);
    const { checked } = await requireOnSite(request);
    await inspectControl(request, tabId, ref);
    assertRunnable(request, generation);
    const result = await page(tabId, request.op, {
      ref,
      text: request.text,
      key: request.key,
      expectedUrl: request.expectedUrl,
      expectedRole: request.expectedRole,
      expectedLabel: request.expectedLabel,
      expectedHref: request.expectedHref,
      expectedForm: request.expectedForm,
      expectedMethod: request.expectedMethod,
    });
    const final = checkPublicHttpUrl(result.url || checked.url);
    if (!final.ok) throw new StepError('POLICY_DENIED', final.reason);
    if (approvedSite(request, final.url)) await bindSite(tabId, siteOf(final.url));
    remember(tabId, final, result.title);
    return { tabId, ...result };
  };

  const describeTab = async (request) => {
    let tab = null;
    if (request.active === true) {
      [tab = null] = await api.tabs.query({ active: true, lastFocusedWindow: true });
    } else {
      const tabId = Number(request.tabId);
      if (!Number.isInteger(tabId)) throw new StepError('BAD_REQUEST', 'A tab id is required.');
      tab = await api.tabs.get(tabId).catch(() => null);
    }
    const checked = publicTab(tab);
    const tabId = tab.id;
    const entry = (await managedTabs()).get(tabId);
    const described = {
      tabId,
      url: checked.url,
      title: String(tab.title || '').slice(0, 200),
      managed: Boolean(entry),
    };
    if (entry && entry.chat === request.chat) {
      described.chat = entry.chat;
      described.boundSite = entry.site;
    }
    return described;
  };

  const adoptTab = async (request) => {
    const chat = chatOf(request);
    const tabId = Number(request.tabId);
    if (!Number.isInteger(tabId)) throw new StepError('BAD_REQUEST', 'A tab id is required.');
    const tab = await api.tabs.get(tabId).catch(() => null);
    const checked = publicTab(tab);
    if (typeof request.expectedUrl !== 'string' || tab.url !== request.expectedUrl) {
      throw new StepError('STALE_REF', 'The tab is not on the page you approved.');
    }
    const existing = (await managedTabs()).get(tabId);
    if (existing && existing.chat !== chat) throw new StepError('POLICY_DENIED', MOVED);
    await addManaged(tabId, {
      origin: existing?.origin ?? 'adopted',
      chat,
      site: siteOf(checked.url),
    });
    servedFrom.delete(tabId);
    await ensureGroup(tabId);
    remember(tabId, checked, tab.title);
    return { tabId, url: checked.url, title: tab.title || '' };
  };

  const focusTab = async (request) => {
    const { tabId } = await requireManaged(request);
    const tab = await api.tabs.update(tabId, { active: true });
    if (typeof tab?.windowId === 'number') {
      await api.windows.update(tab.windowId, { focused: true });
    }
    return { tabId, focused: true };
  };

  const closeTab = async (request) => {
    const { tabId, origin } = await requireManaged(request);
    if (origin !== 'opened') {
      throw new StepError('POLICY_DENIED', 'Nod can only close tabs it opened.');
    }
    await dropManaged(tabId);
    await api.tabs.remove(tabId);
    return { closed: true, tabId };
  };

  const releaseTab = async (request) => {
    const { tabId, origin } = await requireManaged(request);
    if (origin !== 'adopted') {
      throw new StepError('POLICY_DENIED', 'Only a tab you shared can be released.');
    }
    await dropManaged(tabId);
    await api.tabs.ungroup([tabId]).catch(() => {});
    return { released: true, tabId };
  };

  const listTabs = async (request) => {
    const chat = chatOf(request);
    const map = await managedTabs();
    const tabs = [];
    for (const [tabId, entry] of map) {
      if (entry.chat !== chat) continue;
      const tab = await api.tabs.get(tabId).catch(() => null);
      const checked = checkPublicHttpUrl(tab?.url || '');
      if (tab && checked.ok && siteOf(checked.url) === entry.site) {
        tabs.push({
          tabId,
          title: String(tab.title || '').slice(0, 200),
          url: tab.url,
          active: Boolean(tab.active),
          origin: entry.origin,
          chat: entry.chat,
          site: entry.site,
        });
      }
    }
    return { tabs };
  };

  const runOp = async (request) => {
    const op = request.op;
    const generation = stopGeneration;
    if (op === 'stop' || op === 'idle') {
      if (op === 'stop') stopGeneration += 1;
      clearWork();
      return { stopped: true };
    }
    if (op === 'cancel') {
      if (typeof request.step === 'string') {
        cancelledSteps.add(request.step);
        if (cancelledSteps.size > 200) cancelledSteps.delete(cancelledSteps.values().next().value);
      } else {
        stopGeneration += 1;
        clearWork();
      }
      return { cancelled: true };
    }
    assertRunnable(request, generation);
    if (op === 'status') {
      return {
        connected,
        version: version(),
        profileName: 'Chrome',
        activeTab,
        managedTabCount: (await managedTabs()).size,
      };
    }
    if (op === 'tabs') return listTabs(request);
    if (op === 'describe') return describeTab(request);
    if (op === 'adopt') return adoptTab(request);
    if (op === 'open') return openTab(request);
    if (op === 'navigate') return navigateTab(request);
    if (op === 'snapshot') return snapshotTab(request);
    if (op === 'inspect') return inspectOp(request);
    if (CONTROL_OPS.has(op)) return controlOp(request, generation);
    if (op === 'focus') return focusTab(request);
    if (op === 'close') return closeTab(request);
    if (op === 'release') return releaseTab(request);
    throw new Error(`Unknown Chrome operation: ${String(op)}`);
  };

  const handleHostMessage = async (message) => {
    if (!message || typeof message !== 'object') return;
    if (message.type === 'ready') {
      connected = true;
      pausedByHost = false;
      lastError = '';
      reconnectDelayMs = 1000;
      return;
    }
    if (message.type === 'host_error') {
      lastError = String(message.message || '').slice(0, 300);
      return;
    }
    if (message.type === 'disconnected') {
      pausedByHost = true;
      stopGeneration += 1;
      clearWork();
      cancelReconnect();
      closePort();
      return;
    }
    if (typeof message.id !== 'string' || !message.request || typeof message.request !== 'object') {
      return;
    }
    try {
      const result = await runOp(message.request);
      send({ type: 'response', id: message.id, result });
    } catch (error) {
      send({
        type: 'response',
        id: message.id,
        error: error instanceof Error ? error.message : String(error),
      });
    }
  };

  const blockPrivateNavigation = async (tabId, url) => {
    if (typeof url !== 'string' || !/^https?:/i.test(url)) return;
    const entry = (await managedTabs()).get(tabId);
    if (!entry || checkPublicHttpUrl(url).ok) return;
    await releaseOrClose(tabId, entry.origin);
  };

  const checkServer = async (details) => {
    if (details.frameId !== 0 || details.tabId < 0 || typeof details.ip !== 'string') return;
    servedFrom.delete(details.tabId);
    servedFrom.set(details.tabId, details.ip);
    if (servedFrom.size > MOST_SERVED) servedFrom.delete(servedFrom.keys().next().value);
    const entry = (await managedTabs()).get(details.tabId);
    if (entry && privateServer(details.ip)) await releaseOrClose(details.tabId, entry.origin);
  };

  const popupStatus = async () => {
    await readDisconnected();
    return {
      connected,
      disconnectedByUser: disconnectedByUser || pausedByHost,
      version: version(),
      activeTab,
      lastError,
    };
  };

  const handlePopupMessage = async (message) => {
    if (message?.type === 'popup_status') return popupStatus();
    if (message?.type === 'popup_stop') {
      stopGeneration += 1;
      clearWork();
      send({ type: 'event', event: 'stopped' });
      return { ok: true };
    }
    if (message?.type === 'popup_disconnect') {
      await writeDisconnected(true);
      clearWork();
      cancelReconnect();
      closePort();
      return { ok: true };
    }
    if (message?.type === 'popup_reconnect') {
      pausedByHost = false;
      reconnectDelayMs = 1000;
      await writeDisconnected(false);
      await connect();
      return { ok: true };
    }
    return undefined;
  };

  const start = () => {
    api.tabs.onRemoved.addListener((tabId) => void dropManaged(tabId));
    api.tabs.onReplaced?.addListener((added, removed) => {
      void managedTabs().then(async (map) => {
        const entry = map.get(removed);
        if (entry) {
          map.delete(removed);
          map.set(added, entry);
          await saveManaged(map);
        }
      });
    });
    api.webNavigation?.onBeforeNavigate?.addListener((details) => {
      if (details.frameId === 0) void blockPrivateNavigation(details.tabId, details.url);
    });
    api.webRequest?.onResponseStarted?.addListener((details) => void checkServer(details), {
      urls: ['http://*/*', 'https://*/*'],
      types: ['main_frame'],
    });
    void api.alarms.get(RECONNECT_ALARM).then((existing) => {
      if (!existing) api.alarms.create(RECONNECT_ALARM, { periodInMinutes: 1 });
    });
    api.alarms.onAlarm.addListener((alarm) => {
      if (alarm.name === RECONNECT_ALARM) void connect();
    });
    api.runtime.onInstalled.addListener(() => {
      pausedByHost = false;
      void writeDisconnected(false).then(connect);
    });
    api.runtime.onStartup.addListener(() => void connect());
    void connect();
  };

  return { start, connect, handleHostMessage, handlePopupMessage, managedTabs };
}
