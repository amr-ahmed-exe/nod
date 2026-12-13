import { describe, expect, it } from 'vitest';
import { chooseTab, followTab, newTabMemory } from './tabs.ts';

const tab = (tabId: string, active = false) => ({ tabId, active });

describe('followTab', () => {
  it('follows a new popup and returns to the opener when it closes', () => {
    const memory = newTabMemory();
    expect(followTab([tab('t1', true)], memory)).toBe('t1');
    expect(followTab([tab('t1', true), tab('t2')], memory)).toBe('t2');
    expect(followTab([tab('t1'), tab('t2', true)], memory)).toBe('t2');
    expect(followTab([tab('t1'), tab('t2', true), tab('t3')], memory)).toBe('t3');
    expect(followTab([tab('t1', true)], memory)).toBe('t1');
  });

  it('keeps an explicit tab choice until that tab closes', () => {
    const memory = newTabMemory();
    followTab([tab('t1', true)], memory);
    followTab([tab('t1', true), tab('t2')], memory);
    chooseTab(memory, 't1');
    expect(followTab([tab('t1', true), tab('t2')], memory)).toBe('t1');
    chooseTab(memory, 't2');
    expect(followTab([tab('t1'), tab('t2', true)], memory)).toBe('t2');
    expect(followTab([tab('t1', true)], memory)).toBe('t1');
  });

  it('chooses nothing without tabs and re-roots when the first tab is gone', () => {
    const memory = newTabMemory();
    expect(followTab([], memory)).toBeUndefined();
    followTab([tab('t1', true)], memory);
    expect(followTab([tab('t4', true)], memory)).toBe('t4');
  });
});
