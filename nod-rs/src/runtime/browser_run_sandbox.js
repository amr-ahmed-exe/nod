'use strict';
if (process.ppid === 0) {
  try {
    process.kill(-1, 'SIGKILL');
  } catch {}
}
const { createContext, Script } = require('node:vm');
const readline = require('node:readline');
const net = require('node:net');
const tls = require('node:tls');
const http = require('node:http');
const https = require('node:https');
const dgram = require('node:dgram');
const dns = require('node:dns');

const networkBlocked = () => {
  throw new Error('Network access is disabled inside browser_run.');
};
net.Socket.prototype.connect = networkBlocked;
net.connect = networkBlocked;
net.createConnection = networkBlocked;
tls.connect = networkBlocked;
http.request = networkBlocked;
http.get = networkBlocked;
https.request = networkBlocked;
https.get = networkBlocked;
dgram.createSocket = networkBlocked;
dns.lookup = networkBlocked;
dns.resolve = networkBlocked;
if (dns.promises) {
  dns.promises.lookup = networkBlocked;
  dns.promises.resolve = networkBlocked;
}
Object.defineProperty(globalThis, 'fetch', {
  value: undefined,
  writable: false,
  configurable: false,
});
Object.defineProperty(globalThis, 'WebSocket', {
  value: undefined,
  writable: false,
  configurable: false,
});

const send = (msg, done) => {
  process.stdout.write(JSON.stringify(msg) + '\n', done);
};

let nextId = 1;
const pending = new Map();
const logs = [];
const maxLogs = 100;
const maxOutput = 40000;

process.stdin.on('end', () => process.exit(1));
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  if (!line) return;
  let msg;
  try {
    msg = JSON.parse(line);
  } catch {
    return;
  }
  if (msg.type === 'start') {
    void runScript(String(msg.code || ''));
    return;
  }
  const entry = pending.get(msg.id);
  if (!entry) return;
  pending.delete(msg.id);
  if (msg.ok) entry.resolve(msg.value);
  else entry.reject(new Error(msg.error));
});

const inflight = new Set();
let turn = Promise.resolve();
const ignore = () => {};

function invoke(method, args) {
  const promise = turn.then(
    () =>
      new Promise((resolve, reject) => {
        const id = nextId++;
        pending.set(id, { resolve, reject });
        send({ type: 'call', id, method, args });
      }),
  );
  turn = promise.then(ignore, ignore);
  inflight.add(promise);
  const forget = () => {
    inflight.delete(promise);
  };
  promise.then(forget, forget);
  return promise;
}

async function settleCalls() {
  while (inflight.size > 0) {
    await Promise.allSettled(Array.from(inflight));
    await new Promise((resolve) => setImmediate(resolve));
  }
}

const unhandledRejections = new Map();
process.on('unhandledRejection', (reason, promise) => {
  unhandledRejections.set(promise, reason);
});
process.on('rejectionHandled', (promise) => {
  unhandledRejections.delete(promise);
});

function safeSerialize(value) {
  if (value === undefined) return '';
  if (typeof value === 'string') return value;
  try {
    const json = JSON.stringify(value, null, 2);
    if (typeof json === 'string') return json;
  } catch {}
  try {
    return String(value);
  } catch {
    return '[unserializable]';
  }
}

const context = createContext(Object.create(null), {
  codeGeneration: { strings: false, wasm: false },
});

const bridge = new Script(`
(function(invokeJson, logJson) {
  function safeString(value) {
    if (value === undefined) return '';
    if (typeof value === 'string') return value;
    try {
      const json = JSON.stringify(value, null, 2);
      if (typeof json === 'string') return json;
    } catch {}
    try {
      return String(value);
    } catch {
      return '[unserializable]';
    }
  }
  function call(method, rawArgs) {
    return new Promise(function(resolve, reject) {
      let serializedArgs;
      try {
        serializedArgs = JSON.stringify(makeArgs(method, rawArgs));
      } catch (err) {
        reject(new Error(safeString(err && err.message ? err.message : err)));
        return;
      }
      invokeJson(String(method), serializedArgs, function(err, raw) {
        if (err) {
          reject(new Error(String(err)));
          return;
        }
        try {
          resolve(raw === undefined ? undefined : JSON.parse(String(raw)));
        } catch (parseErr) {
          reject(new Error(safeString(parseErr && parseErr.message ? parseErr.message : parseErr)));
        }
      });
    });
  }
  function makeArgs(method, raw) {
    var out = [];
    for (var i = 0; i < raw.length; i++) out.push(raw[i]);
    if (method === 'evaluate' && typeof out[0] === 'function') {
      var fn = Function.prototype.toString.call(out[0]);
      if (out.length > 1) {
        var extra = [];
        for (var j = 1; j < out.length; j++) {
          if (out[j] === undefined) {
            extra.push('undefined');
          } else {
            var encoded = JSON.stringify(out[j]);
            if (encoded === undefined) {
              throw new TypeError('page.evaluate arguments must be JSON-serializable.');
            }
            extra.push(encoded);
          }
        }
        out = ['(' + fn + ')(' + extra.join(',') + ')'];
      } else {
        out = ['(' + fn + ')()'];
      }
    }
    return out;
  }
  function formatLog() {
    var parts = [];
    for (var i = 0; i < arguments.length; i++) parts.push(safeString(arguments[i]));
    return parts.join(' ').slice(0, 4000);
  }
  const methods = [
    'open', 'snapshot', 'click', 'fill', 'type', 'press', 'select',
    'check', 'uncheck', 'hover', 'drag', 'scroll', 'back', 'forward',
    'reload', 'wait', 'evaluate', 'tabList', 'tabSwitch',
    'acceptDialog', 'dismissDialog', 'screenshot'
  ];
  const page = Object.create(null);
  for (let i = 0; i < methods.length; i++) {
    const name = methods[i];
    page[name] = function() {
      return call(name, arguments);
    };
  }
  Object.freeze(page);
  const consoleObj = Object.freeze({
    log: function() { logJson(formatLog.apply(null, arguments)); },
    warn: function() { logJson(formatLog.apply(null, arguments)); },
    error: function() { logJson(formatLog.apply(null, arguments)); },
  });
  Object.defineProperty(globalThis, 'page', {
    value: page,
    writable: false,
    configurable: false,
    enumerable: true,
  });
  Object.defineProperty(globalThis, 'console', {
    value: consoleObj,
    writable: false,
    configurable: false,
    enumerable: true,
  });
})
`).runInContext(context);

bridge(
  (method, rawArgs, done) => {
    try {
      let args = [];
      try {
        args = JSON.parse(typeof rawArgs === 'string' ? rawArgs : '[]');
        if (!Array.isArray(args)) args = [];
      } catch {
        args = [];
      }
      invoke(typeof method === 'string' ? method : '', args).then(
        (val) => {
          try {
            done(null, val === undefined ? undefined : JSON.stringify(val));
          } catch {}
        },
        (err) => {
          try {
            done(err && typeof err.message === 'string' ? err.message : 'Browser action failed.');
          } catch {}
        },
      );
    } catch {
      try {
        done('Browser action failed.');
      } catch {}
    }
  },
  (line) => {
    try {
      if (logs.length >= maxLogs) return;
      if (typeof line === 'string') logs.push(line.slice(0, 4000));
    } catch {}
  },
);

async function runScript(code) {
  let payload;
  try {
    const script = new Script('(async () => {\n' + code + '\n})()', {
      filename: 'browser_run.js',
    });
    const value = await script.runInContext(context);
    await new Promise((resolve) => setImmediate(resolve));
    await settleCalls();
    if (unhandledRejections.size > 0) {
      throw unhandledRejections.values().next().value;
    }
    const hasResult = value !== undefined;
    const result = hasResult ? safeSerialize(value).slice(0, maxOutput + 1) : '';
    payload = { type: 'done', result, hasResult, logs };
  } catch (error) {
    const message =
      error && typeof error.message === 'string' ? error.message : safeSerialize(error);
    payload = { type: 'error', message: message.slice(0, maxOutput), logs };
  }
  rl.close();
  send(payload, () => {
    process.exit(0);
  });
}
