import { useLayoutEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { ToolbarView, type ToolbarState } from './components/ToolbarView';
import './index.css';

type State = ToolbarState & { confirmRequest: number; epoch: number };
declare global {
  interface Window {
    ipc: { postMessage(message: string): void };
    updateToolbar?: (state: State) => void;
    updateBossCountdown?: (time: string) => void;
  }
}

function send(action: string, value?: string) {
  window.ipc.postMessage(JSON.stringify({ action, value }));
}

function DesktopPanel() {
  const [state, update] = useState<State | null>(null);
  useLayoutEffect(() => {
    window.updateToolbar = update;
    window.updateBossCountdown = bossCountdown =>
      update(prev => prev && { ...prev, bossCountdown });
    send('ready');
    const keyboard = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !document.querySelector('dialog[open]') &&
          !(event.target instanceof HTMLSelectElement)) send('close');
      // Global shortcuts are handled by the native message loop.
    };
    window.addEventListener('keydown', keyboard);
    return () => window.removeEventListener('keydown', keyboard);
  }, []);
  return state && <ToolbarView key={state.epoch} {...state}
    onKeys={slot => send('keys', String(slot))}
    onClose={() => send('close')} onRoute={value => send('route', value)}
    onCompatibility={enabled => send('compatibility', enabled ? '1' : '0')}
    onBoss={enabled => send('boss', enabled ? '1' : '0')}
    onExtra={show => send('extra', show ? '1' : '0')}
    onMode={all => send('mode', all ? '1' : '0')} onExit={() => send('exit')} />;
}

createRoot(document.getElementById('root')!).render(<DesktopPanel />);
