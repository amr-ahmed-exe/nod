const dot = document.getElementById('dot');
const statusEl = document.getElementById('status');
const detailEl = document.getElementById('detail');
const stopButton = document.getElementById('stop');
const toggleButton = document.getElementById('toggle');

let current = { connected: false, disconnectedByUser: false, activeTab: null, lastError: '' };

const describe = (state) => {
  if (state.activeTab) return `Working in ${state.activeTab.host || state.activeTab.url}`;
  if (state.connected) {
    return 'Nod only uses tabs it opened or tabs you shared with it. Private addresses are always blocked.';
  }
  if (state.disconnectedByUser) return 'Nod cannot use this browser until you reconnect.';
  if (/not found/i.test(state.lastError)) {
    return 'This browser is not set up for Nod. Turn on Chrome in Nod settings.';
  }
  return state.lastError || 'Open Nod and turn on Chrome in its settings.';
};

const render = (state) => {
  current = state;
  dot.className = state.connected ? 'dot on' : 'dot';
  if (state.connected) {
    statusEl.textContent = 'Connected to Nod';
  } else {
    statusEl.textContent = state.disconnectedByUser ? 'Disconnected' : 'Waiting for Nod';
  }
  detailEl.textContent = describe(state);
  stopButton.hidden = !state.activeTab;
  toggleButton.textContent = state.connected ? 'Disconnect' : 'Reconnect';
};

const refresh = () => {
  chrome.runtime.sendMessage({ type: 'popup_status' }, (state) => {
    if (state) render(state);
  });
};

stopButton.addEventListener('click', () => {
  chrome.runtime.sendMessage({ type: 'popup_stop' }, () => {
    render({ ...current, activeTab: null });
  });
});

toggleButton.addEventListener('click', () => {
  const type = current.connected ? 'popup_disconnect' : 'popup_reconnect';
  chrome.runtime.sendMessage({ type }, refresh);
});

refresh();
