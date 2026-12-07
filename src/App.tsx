import React, { useCallback, useEffect, useState } from 'react';
import { useShallow } from 'zustand/react/shallow';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { register, unregisterAll } from '@tauri-apps/plugin-global-shortcut';
import { ControlToolbar } from './components/ControlToolbar';
import { MinimapOverlay } from './components/MinimapOverlay';
import { WorldMapOverlay } from './components/WorldMapOverlay';
import { useOverlayStore } from './store/useOverlayStore';
import { worldFrame } from './routeCoordinates';
import { AutoConfig, AutoVisionEvent } from './types/route';

const isTauriRuntime = () =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const App: React.FC = () => {
  const [visible, isLocked, displayMode, selectedRouteId, manualRouteId, gameFound,
    foreground, detectedScreenState, liveWorldMatch] = useOverlayStore(useShallow(s => [
    s.visible, s.isLocked, s.displayMode, s.selectedRouteId, s.manualRouteId,
    s.diabloWindow.found, s.diabloWindow.isForeground, s.detectedScreenState, s.liveWorldMatch,
  ] as const));
  const { routes, toggleVisible, toggleLocked, applyAutoVisionEvent, setStatusMessage } = useOverlayStore.getState();
  const [listening, setListening] = useState(false);

  const showToast = useCallback(
    (msg: string) => {
      setStatusMessage(msg);
      window.setTimeout(() => {
        if (useOverlayStore.getState().statusMessage === msg) {
          setStatusMessage(null);
        }
      }, 3000);
    },
    [setStatusMessage]
  );

  const exitProgram = async () => {
    if (!isTauriRuntime()) {
      showToast('프로그램 종료는 데스크톱 앱에서 사용할 수 있습니다.');
      return;
    }
    try {
      await getCurrentWindow().close();
    } catch (err) {
      showToast(`프로그램 종료 실패: ${String(err)}`);
    }
  };

  // Sync click-through & WDA_EXCLUDEFROMCAPTURE whenever isLocked changes
  useEffect(() => {
    if (!isTauriRuntime()) return;
    invoke('configure_overlay_window', {
      clickThrough: isLocked,
      excludeFromCapture: true,
    }).catch((err) => {
      console.warn('configure_overlay_window error:', err);
      showToast(`오버레이 창 설정 실패: ${String(err)}`);
    });
  }, [isLocked, showToast]);

  // Push AutoConfig to Rust worker whenever user changes mode/route/settings
  useEffect(() => {
    if (!listening) return;
    const cfg: AutoConfig = {
      enabled: true,
      visible,
      attachToDiablo: true,
      autoSwitchRoute: true,
      preferredRouteId: selectedRouteId,
      manualRouteId,
      minimapRect: null,
    };
    invoke('set_auto_config', { config: cfg }).catch((err) =>
      console.warn('set_auto_config error:', err)
    );
  }, [listening, selectedRouteId, manualRouteId, visible]);

  // Listen to live `auto-vision` events streamed by Rust worker
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let unlistenFn: (() => void) | null = null;
    let active = true;
    listen<AutoVisionEvent>('auto-vision', (event) => {
      if (active && useOverlayStore.getState().visible) applyAutoVisionEvent(event.payload);
    })
      .then((fn) => {
        if (!active) { fn(); return; }
        unlistenFn = fn;
        setListening(true);
      })
      .catch((err) => console.warn('listen auto-vision failed:', err));

    return () => {
      active = false;
      if (unlistenFn) unlistenFn();
    };
  }, [applyAutoVisionEvent]);

  // Global shortcuts F8 / F9
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return;
      if (e.key === 'F8') {
        e.preventDefault();
        toggleVisible();
      } else if (e.key === 'F9') {
        e.preventDefault();
        toggleLocked();
      }
    };

    if (!isTauriRuntime()) {
      window.addEventListener('keydown', onKeyDown);
      return () => window.removeEventListener('keydown', onKeyDown);
    }

    let active = true;
    (async () => {
      try {
        await unregisterAll();
        if (!active) return;
        await register('F8', (ev) => {
          if (ev.state === 'Pressed') useOverlayStore.getState().toggleVisible();
        });
        await register('F9', (ev) => {
          if (ev.state === 'Pressed') useOverlayStore.getState().toggleLocked();
        });
      } catch (err) {
        console.warn('Global shortcut fallback to window keydown:', err);
        window.addEventListener('keydown', onKeyDown);
      }
    })();

    return () => {
      active = false;
      window.removeEventListener('keydown', onKeyDown);
      if (isTauriRuntime()) {
        unregisterAll().catch(() => {});
      }
    };
  }, [toggleVisible, toggleLocked]);

  if (!visible) return null;

  // A standalone browser preview can display the atlas without a game window.
  if (isLocked && isTauriRuntime() && (!gameFound || !foreground)) {
    return null;
  }

  const targetMap = displayMode === 'sanctuary_all' ? 'sanctuary-overview' : selectedRouteId;
  const effectiveWorldRect = worldFrame(routes, liveWorldMatch, targetMap);
  const shouldShowWorldMap = !gameFound ||
    (detectedScreenState === 'world_map' && effectiveWorldRect);
  const shouldShowMinimap = gameFound && detectedScreenState === 'in_game';

  return (
    <div className="relative w-screen h-screen bg-transparent overflow-hidden">
      <ControlToolbar onExit={exitProgram} />

      {shouldShowWorldMap && <WorldMapOverlay liveWorldRect={effectiveWorldRect} />}

      {shouldShowMinimap && <MinimapOverlay />}
    </div>
  );
};

export default App;
