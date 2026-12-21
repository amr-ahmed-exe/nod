export const printSandbox = 'allow-scripts allow-modals';

const relay = `addEventListener('message',function(e){if(e.source===document.querySelector('iframe').contentWindow&&e.data==='nod:printed')parent.postMessage(e.data,'*')})`;

export function printSource(content: string, nonce: string) {
  const policy = `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; base-uri 'none'; form-action 'none'`;
  const head = `<!doctype html><meta http-equiv="Content-Security-Policy" content="${policy}"><meta name="referrer" content="no-referrer"><meta http-equiv="x-dns-prefetch-control" content="off">`;
  const page = `${head}<script nonce="${nonce}">addEventListener('afterprint',function(){parent.postMessage('nod:printed','*')});addEventListener('load',function(){setTimeout(function(){print()},100)})</script>${content}`;
  const source = page.replaceAll('&', '&amp;').replaceAll('"', '&quot;');
  return `${head}<style>html,body{margin:0;width:100%;height:100%}iframe{display:block;width:100%;height:100%;border:0}</style><script nonce="${nonce}">${relay}</script><iframe title="Print" sandbox="${printSandbox}" referrerpolicy="no-referrer" srcdoc="${source}"></iframe>`;
}

export function printDocument(content: string) {
  const frame = document.createElement('iframe');
  frame.title = 'Print';
  frame.setAttribute('sandbox', printSandbox);
  frame.setAttribute('referrerpolicy', 'no-referrer');
  frame.setAttribute('aria-hidden', 'true');
  frame.tabIndex = -1;
  frame.style.cssText =
    'position:fixed;left:0;top:0;width:794px;height:1123px;border:0;opacity:0;pointer-events:none;color-scheme:light';
  const finish = () => {
    window.removeEventListener('message', printed);
    window.clearTimeout(timer);
    frame.remove();
  };
  const printed = (event: MessageEvent) => {
    if (event.source === frame.contentWindow && event.data === 'nod:printed') finish();
  };
  const timer = window.setTimeout(finish, 10 * 60 * 1000);
  window.addEventListener('message', printed);
  frame.srcdoc = printSource(content, crypto.randomUUID().replaceAll('-', ''));
  document.body.append(frame);
}
