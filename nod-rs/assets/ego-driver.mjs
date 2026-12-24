const fs = await import('node:fs');
const job = JSON.parse(Buffer.from(INPUT, 'base64').toString('utf8'));
const SECRET =
  'loc=css:input[type=password], input[autocomplete=one-time-code], input[autocomplete^=cc-], input[autocomplete$=password]';
const WAIT = 20000;
const say = (value) => console.log(`\nNODSTEP ${job.nonce} ${JSON.stringify(value)}`);
const refuse = (code, error = '') => ({ ok: false, code, error });
const stopped = () => Boolean(job.stop) && fs.existsSync(job.stop);
const check = () => {
  if (stopped()) throw new Error('NOD_STOP');
};

const subtree = async (page, root) =>
  String(await page.snapshot({ scope: 'subtree', root }))
    .split('\n')
    .slice(1)
    .join('\n')
    .trim();

const secretAt = async (page, at) => {
  try {
    return await subtree(page, `${SECRET} >> nth=${at}`);
  } catch (error) {
    if (String(error?.message).includes('matched 0')) return null;
    throw error;
  }
};

const isSecret = async (page, element) => {
  for (let at = 0; at < 20; at += 1) {
    const found = await secretAt(page, at);
    if (found === null) return false;
    if (found === element) return true;
  }
  return true;
};

const view = async (page, extra = {}) => {
  const info = await page.info();
  if (info.dialog)
    return {
      ok: true,
      url: await page.url(),
      page: page.label,
      dialog: String(info.dialog.message ?? ''),
      ...extra,
    };
  return {
    ok: true,
    url: info.url,
    title: info.title,
    page: page.label,
    text: String(await page.snapshot()),
    secret: (await secretAt(page, 0)) !== null,
    ...extra,
  };
};

const place = (info) => ({ url: info.url, w: info.w, h: info.h, sx: info.sx, sy: info.sy });

const moved = (info, expected) =>
  Object.entries(place(info)).some(([key, value]) => expected[key] !== value);

const open = async () => {
  const known = (await listTaskSpaces()).find((space) => space.name === job.space);
  if (!known) return job.action === 'open' ? createTaskSpace(job.space) : null;
  if (known.ownership === 'agent') return useTaskSpace(job.space);
  if (known.ownership === 'agentDelegatedToUser' && job.resume) return takeOverTaskSpace(job.space);
  return false;
};

const ownTabs = async (task) => (await task.tabs()).filter((tab) => tab.openedBy !== 'unknown');

const current = async (task) => {
  const own = await ownTabs(task);
  const tab =
    own.find((item) => item.label === job.page) ?? own.find((item) => item.active) ?? own[0];
  if (tab) return task.page(tab.label);
  return job.action === 'open' ? task.newPage() : null;
};

const verify = async (page, info) => {
  const expected = job.expect;
  if (info.dialog)
    return job.action.endsWith('_dialog')
      ? null
      : refuse('dialog', String(info.dialog.message ?? ''));
  if (info.url !== expected.url) return refuse('changed');
  if (job.action === 'click_at') return moved(info, expected) ? refuse('changed') : null;
  for (const [key, wanted] of [
    ['selector', 'element'],
    ['targetSelector', 'target'],
  ]) {
    if (!job[key]) continue;
    const element = await subtree(page, job[key]);
    if (element !== expected[wanted]) return refuse('changed');
    if (await isSecret(page, element)) return refuse('secret');
  }
  return null;
};

const acts = {
  click: (page) => page.click(job.selector, { label: 'Nod clicks here' }),
  fill: (page) => page.fill(job.selector, job.text),
  type: async (page) => {
    await page.focus(job.selector);
    check();
    return page.keyboard.type(job.text);
  },
  press: (page) =>
    job.selector ? page.press(job.selector, job.key) : page.keyboard.press(job.key),
  select: (page) => page.selectOption(job.selector, job.text),
  hover: (page) => page.hover(job.selector),
  drag: (page) => page.dragAndDrop(job.selector, job.targetSelector),
  click_at: (page) => page.mouse.click(job.x, job.y, { label: 'Nod clicks here' }),
  accept_dialog: (page) => page.acceptDialog(job.text),
  dismiss_dialog: (page) => page.dismissDialog(),
};

const reads = {
  open: async (page) => {
    await page.goto(job.url, { timeout: WAIT });
    return view(page);
  },
  snapshot: async (page) => {
    if (!job.selector) return view(page);
    const element = await subtree(page, job.selector);
    return { ok: true, url: await page.url(), page: page.label, text: element };
  },
  reload: async (page) => {
    await page.reload({ timeout: WAIT });
    return view(page);
  },
  scroll: async (page) => {
    if (job.selector) await page.hover(job.selector);
    else {
      const info = await page.info();
      await page.mouse.move(info.w / 2, info.h / 2);
    }
    await page.mouse.wheel(0, job.direction === 'up' ? -job.amount : job.amount);
    return view(page);
  },
  wait: async (page) => {
    const options = { timeout: Math.min(job.waitMs || WAIT, WAIT) };
    if (job.text) await page.waitForSelector(`text=${job.text}`, options);
    else if (job.url) await page.waitForURL((address) => address.href.includes(job.url), options);
    else await page.waitForLoadState(job.load, options);
    return view(page);
  },
  describe: async (page) => {
    const info = await page.info();
    if (info.dialog)
      return {
        ok: true,
        url: await page.url(),
        page: page.label,
        dialog: String(info.dialog.message ?? ''),
      };
    const found = { ok: true, page: page.label, ...place(info) };
    for (const [key, name] of [
      ['selector', 'element'],
      ['targetSelector', 'target'],
    ]) {
      if (!job[key]) continue;
      found[name] = await subtree(page, job[key]);
      if (await isSecret(page, found[name])) return refuse('secret');
    }
    return found;
  },
  screenshot: async (page) => {
    const before = await view(page);
    if (before.dialog !== undefined || before.secret) return refuse('secret');
    await page.screenshot({ path: job.shot });
    const info = await page.info();
    return { ...before, ...place(info) };
  },
};

let acting = false;

const run = async () => {
  const task = await open();
  if (task === null) return refuse('no_space');
  if (task === false) return refuse('user_control');
  if (job.action === 'tab_list') {
    const tabs = (await ownTabs(task)).map((tab) => ({
      tabId: tab.label,
      url: tab.url,
      title: tab.title,
    }));
    return { ok: true, tabs };
  }
  let page = await current(task);
  if (job.action === 'tab_switch') {
    if (!(await ownTabs(task)).some((tab) => tab.label === job.tabId)) return refuse('no_page');
    return view(task.page(job.tabId));
  }
  if (!page) return refuse('no_page');
  check();
  if (job.action === 'handoff') {
    await task.handOff();
    return { ok: true, handed: true };
  }
  if (job.action === 'finish') {
    await task.finish({ keep: job.keep ? [page.label] : [] });
    return { ok: true, finished: true };
  }
  if (Object.hasOwn(reads, job.action)) return reads[job.action](page);
  if (!Object.hasOwn(acts, job.action) || !job.expect) return refuse('unknown');
  const changed = await verify(page, await page.info());
  if (changed) return changed;
  check();
  acting = true;
  const receipt = await acts[job.action](page);
  const popup = receipt?.popups?.[0]?.label;
  if (popup) page = task.page(popup);
  await page.waitForLoadState('load', { timeout: WAIT }).catch(() => {});
  return view(page);
};

try {
  say(await run());
} catch (error) {
  const message = String(error?.message ?? error);
  const code = message === 'NOD_STOP' ? 'stopped' : 'failed';
  say({ ...refuse(code, message.slice(0, 600)), uncertain: acting });
}
