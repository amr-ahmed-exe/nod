export type TabInfo = { tabId: string; active: boolean };

export type TabMemory = { root?: string; known: Set<string>; focus?: string };

export function newTabMemory(): TabMemory {
  return { known: new Set() };
}

export function followTab(tabs: readonly TabInfo[], memory: TabMemory): string | undefined {
  if (!tabs.length) return undefined;
  const ids = new Set(tabs.map((tab) => tab.tabId));
  if (!memory.root || !ids.has(memory.root)) {
    memory.root = (tabs.find((tab) => tab.active) ?? tabs[0]!).tabId;
    memory.known = ids;
    memory.focus = undefined;
    return memory.root;
  }
  const fresh = tabs.filter((tab) => !memory.known.has(tab.tabId));
  memory.known = ids;
  if (fresh.length) memory.focus = fresh[fresh.length - 1]!.tabId;
  else if (memory.focus && !ids.has(memory.focus)) memory.focus = undefined;
  return memory.focus ?? memory.root;
}

export function chooseTab(memory: TabMemory, tabId: string) {
  memory.focus = tabId === memory.root ? undefined : tabId;
}
