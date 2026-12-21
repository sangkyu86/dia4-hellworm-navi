import { useLayoutEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { ToolbarView, type ToolbarState } from './components/ToolbarView';
import './index.css';

type State = ToolbarState & { confirmRequest: number; epoch: number };
declare global {
  interface Window {
    ipc: { postMessage(message: string): void };
    updateToolbar?: (state: State) => void;
  }
}

function send(action: string, value?: string) {
  window.ipc.postMessage(JSON.stringify({ action, value }));
}

function DesktopPanel() {
  const [state, update] = useState<State | null>(null);
  useLayoutEffect(() => {
    window.updateToolbar = update;
    send('ready');
    const keyboard = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !document.querySelector('dialog[open]') &&
          !(event.target instanceof HTMLSelectElement)) send('close');
      if (event.key === 'F9') send('close');
      if (event.key === 'F8') send('hide');
    };
    window.addEventListener('keydown', keyboard);
    return () => window.removeEventListener('keydown', keyboard);
  }, []);
  return state && <ToolbarView key={state.epoch} {...state}
    onClose={() => send('close')} onRoute={value => send('route', value)}
    onCompatibility={enabled => send('compatibility', enabled ? '1' : '0')}
    onExtra={show => send('extra', show ? '1' : '0')}
    onMode={all => send('mode', all ? '1' : '0')} onExit={() => send('exit')} />;
}

createRoot(document.getElementById('root')!).render(<DesktopPanel />);
