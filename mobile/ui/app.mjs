import { texts } from './texts.mjs';

const { invoke } = window.__TAURI__.core;
const scanner = window.__TAURI__.barcodeScanner;
const element = (id) => document.getElementById(id);
const language = navigator.language.startsWith('ar') ? 'ar' : 'en';
const text = texts[language];
const pages = {
  choose: { section: 'choose', title: text.chooseTitle, detail: text.chooseDetail },
  pairing: { section: 'pairing', title: text.computer, detail: text.pairingDetail },
  server: { section: 'server', title: text.server, detail: text.serverDetail },
  saved: { section: 'paired', title: text.pairedTitle, detail: text.savedDetail },
  offline: { section: 'paired', title: text.offlineTitle, detail: text.savedDetail },
};
let saved = null;
let update = null;

function show(page) {
  for (const id of ['choose', 'pairing', 'server', 'paired'])
    element(id).hidden = id !== pages[page].section;
  const server = saved?.kind === 'server';
  element('where').hidden = !server;
  element('where').textContent = server ? saved.address : '';
  element('change').hidden = !server;
  element('open').textContent = page === 'offline' ? text.retry : text.open;
  element('title').textContent =
    page === 'saved' && server ? text.connectedTitle : pages[page].title;
  say(pages[page].detail);
}

function say(message, problem = false, reason = '') {
  element('detail').textContent = message;
  element('detail').classList.toggle('problem', problem);
  element('reason').textContent = reason;
  element('reason').hidden = !reason;
}

function explain(error) {
  const known = text.problems[error?.code];
  if (known) return say(known, true, error.detail);
  say(error?.detail || error?.message || String(error), true);
}

async function run(message, action) {
  const buttons = [...document.querySelectorAll('main button')];
  for (const button of buttons) button.disabled = true;
  say(message);
  try {
    await action();
  } catch (error) {
    explain(error);
  } finally {
    for (const button of buttons) button.disabled = false;
  }
}

async function pair(code) {
  window.location.replace(await invoke('pair', { code }));
}

async function openNod() {
  if (saved?.kind !== 'server') {
    window.location.replace(await invoke('open'));
    return;
  }
  let address;
  try {
    address = await invoke('open');
  } catch (error) {
    show('offline');
    throw error;
  }
  visit(address);
}

function visit(address) {
  window.history.replaceState(null, '', '?settings');
  window.location.assign(address);
}

async function findUpdate() {
  const late = new Promise((resolve) => setTimeout(resolve, 2000, null));
  const found = invoke('newer').catch((error) => console.warn(error.detail ?? error));
  return (await Promise.race([found, late])) ?? null;
}

let cancelled = false;

function scanning(active) {
  if (active) cancelled = false;
  document.documentElement.classList.toggle('scanning', active);
  element('scanning').hidden = !active;
}

async function cancelScan() {
  cancelled = true;
  try {
    await scanner.cancel();
  } catch (error) {
    explain(error);
  }
  scanning(false);
}

async function scan() {
  let permission = await scanner.checkPermissions();
  if (permission !== 'granted') permission = await scanner.requestPermissions();
  if (permission !== 'granted') throw new Error(text.camera);
  scanning(true);
  let code;
  try {
    ({ content: code } = await scanner.scan({ formats: ['QR_CODE'], windowed: true }));
  } catch (error) {
    if (!cancelled) throw error;
  } finally {
    scanning(false);
  }
  if (cancelled) {
    say(text.pairingDetail);
    return;
  }
  say(text.connecting);
  element('code').value = code;
  await pair(code);
}

document.documentElement.lang = language;
document.documentElement.dir = text.dir;
for (const node of document.querySelectorAll('[data-text]'))
  node.textContent = text[node.dataset.text];

element('computer').addEventListener('click', () => show('pairing'));
element('own-server').addEventListener('click', () => show('server'));
for (const button of document.querySelectorAll('.back'))
  button.addEventListener('click', () => show(saved ? 'saved' : 'choose'));
element('pairing').addEventListener('submit', (event) => {
  event.preventDefault();
  void run(text.connecting, () => pair(element('code').value));
});
element('server').addEventListener('submit', (event) => {
  event.preventDefault();
  void run(text.connectingServer, async () => {
    const address = await invoke('connect', { address: element('address').value });
    saved = { kind: 'server', address: new URL(address).origin };
    show('saved');
    say(text.opening);
    visit(address);
  });
});
element('scan').hidden = !scanner;
element('scan').addEventListener('click', () => void run(text.pointCamera, scan));
element('cancel').addEventListener('click', () => void cancelScan());
element('open').addEventListener('click', () => {
  if (update) localStorage.setItem('skipped', update.version);
  void run(text.opening, openNod);
});
element('get').addEventListener('click', () => window.location.assign(update.page));
element('change').addEventListener('click', () => {
  element('address').value = saved.address;
  show('server');
});
element('forget').addEventListener(
  'click',
  () =>
    void run(text.disconnecting, async () => {
      await invoke('forget');
      saved = null;
      element('code').value = '';
      element('address').value = '';
      show('choose');
    }),
);

void run(text.opening, async () => {
  const checking = findUpdate();
  saved = await invoke('saved');
  show(saved ? 'saved' : 'choose');
  update = await checking;
  if (update) {
    element('news').textContent = text.update.replace('{version}', update.version);
    element('update').hidden = false;
  }
  const unseen = update && localStorage.getItem('skipped') !== update.version;
  if (saved && !unseen && !new URLSearchParams(window.location.search).has('settings')) {
    say(text.opening);
    await openNod();
  }
});
