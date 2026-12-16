const { invoke } = window.__TAURI__.core;
const scanner = window.__TAURI__.barcodeScanner;
const element = (id) => document.getElementById(id);
const pages = {
  pairing: {
    title: 'Connect to your computer',
    detail: 'On your computer, make a Nod pairing code. Then scan it, or paste it here.',
  },
  paired: {
    title: 'This device is paired',
    detail: 'Open Nod, or disconnect this device.',
  },
};

function show(page) {
  element('pairing').hidden = page !== 'pairing';
  element('paired').hidden = page !== 'paired';
  element('title').textContent = pages[page].title;
  say(pages[page].detail);
}

function say(text, problem = false) {
  element('detail').textContent = text;
  element('detail').classList.toggle('problem', problem);
}

async function run(message, action) {
  const buttons = [...document.querySelectorAll('main button')];
  for (const button of buttons) button.disabled = true;
  say(message);
  try {
    await action();
  } catch (error) {
    say(error instanceof Error ? error.message : String(error), true);
  } finally {
    for (const button of buttons) button.disabled = false;
  }
}

async function pair(code) {
  window.location.replace(await invoke('pair', { code }));
}

async function openNod() {
  window.location.replace(await invoke('open'));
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
    say(String(error), true);
  }
  scanning(false);
}

async function scan() {
  let permission = await scanner.checkPermissions();
  if (permission !== 'granted') permission = await scanner.requestPermissions();
  if (permission !== 'granted')
    throw new Error('Nod can’t use the camera. Allow it in Android settings, or paste the code.');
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
    say(pages.pairing.detail);
    return;
  }
  say('Connecting to your computer…');
  element('code').value = code;
  await pair(code);
}

element('pairing').addEventListener('submit', (event) => {
  event.preventDefault();
  void run('Connecting to your computer…', () => pair(element('code').value));
});
element('scan').hidden = !scanner;
element('scan').addEventListener('click', () => void run('Point the camera at the code.', scan));
element('cancel').addEventListener('click', () => void cancelScan());
element('open').addEventListener('click', () => void run('Opening Nod…', openNod));
element('forget').addEventListener(
  'click',
  () =>
    void run('Disconnecting…', async () => {
      await invoke('forget');
      element('code').value = '';
      show('pairing');
    }),
);

void run('Opening Nod…', async () => {
  const saved = await invoke('saved');
  show(saved ? 'paired' : 'pairing');
  if (saved && !new URLSearchParams(window.location.search).has('settings')) {
    say('Opening Nod…');
    await openNod();
  }
});
