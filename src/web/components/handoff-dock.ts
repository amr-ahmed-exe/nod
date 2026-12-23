import { createContext } from 'react';

export const HandoffDock = createContext<{ turnId: string; element: HTMLElement } | null>(null);
