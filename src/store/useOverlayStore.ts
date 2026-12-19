import { create } from 'zustand';
import rawDataset from '../data/sanctuaryHellworms.json';
import type { AutoVisionEvent, AutoWorldMatch, DisplayMode, MinimapMatch, RoutePreset, SanctuaryDataset, WindowRectInfo } from '../types/route';

const dataset: SanctuaryDataset = rawDataset;

interface OverlayStore {
  dataset: SanctuaryDataset;
  routes: RoutePreset[];
  selectedRouteId: string;
  visible: boolean;
  isLocked: boolean;
  displayMode: DisplayMode;
  showExtra: boolean;
  setShowExtra(show: boolean): void;
  pinnedRouteId: string | null;
  manualRouteId: string | null;
  chooseMapRoute(id: string | null): void;
  diabloWindow: WindowRectInfo;
  detectedScreenState: AutoVisionEvent['screenState'];
  liveWorldMatch: AutoWorldMatch | null;
  liveMinimapMatch: MinimapMatch | null;
  visionStatus: string;
  statusMessage: string | null;
  toggleVisible(): void;
  toggleLocked(): void;
  setDisplayMode(mode: DisplayMode): void;
  setStatusMessage(message: string | null): void;
  applyAutoVisionEvent(event: AutoVisionEvent): void;
}

type DisplayOptions = Pick<OverlayStore, 'displayMode' | 'showExtra'>;
const displayKey = 'dia4_overlay_display';

function loadDisplayOptions(): DisplayOptions {
  const defaults: DisplayOptions = { displayMode: 'auto', showExtra: true };
  try {
    const saved = JSON.parse(localStorage.getItem(displayKey) ?? localStorage.getItem('dia4_hellworm_overlay_state_v2') ?? '{}');
    return {
      showExtra: saved.showExtra !== false,
      displayMode: saved.displayMode === 'sanctuary_all' ? 'sanctuary_all' : 'auto',
    };
  } catch { return defaults; }
}

export const useOverlayStore = create<OverlayStore>((set) => ({
  dataset, routes: dataset.routes, selectedRouteId: dataset.routes[0].id,
  visible: true, isLocked: true,
  ...loadDisplayOptions(),
  pinnedRouteId: null, manualRouteId: null,
  diabloWindow: { found: false, isForeground: false, x: 0, y: 0, width: 1920, height: 1080, windowTitle: '' },
  detectedScreenState: 'other', liveWorldMatch: null, liveMinimapMatch: null,
  visionStatus: 'Tab 지도 대기', statusMessage: null,
  toggleVisible: () => set((s) => ({ visible: !s.visible, liveMinimapMatch: null, liveWorldMatch: null })),
  toggleLocked: () => set((s) => ({ isLocked: !s.isLocked })),
  setShowExtra: showExtra => set({ showExtra }),
  setDisplayMode: (displayMode) => set({ displayMode }),
  setStatusMessage: (statusMessage) => set({ statusMessage }),
  chooseMapRoute: (id) => set((s) => {
    if (s.diabloWindow.found && s.detectedScreenState !== 'world_map') return s;
    if (id === null) return { manualRouteId: null, pinnedRouteId: null };
    if (!s.routes.some((r) => r.id === id)) return s;
    return { manualRouteId: id, selectedRouteId: id, pinnedRouteId: id,
      liveMinimapMatch: null, displayMode: 'auto' };
  }),
  applyAutoVisionEvent: (ev) =>
    set((s) => {
      const live = ev.window.found;
      const pinned = s.manualRouteId ?? ev.pinnedRouteId;
      const preview = s.routes.find((route) => route.id === ev.worldMap?.routeId);
      const nextSelected = pinned ?? preview?.id ?? s.selectedRouteId;

      return {
        diabloWindow: ev.window,
        detectedScreenState: ev.screenState,
        liveWorldMatch: ev.worldMap,
        liveMinimapMatch: live && pinned && ev.screenState === 'in_game' && ev.minimap?.routeId === pinned
          ? ev.minimap : null,
        pinnedRouteId: pinned,
        visionStatus: live && ev.screenState === 'world_map' && ev.worldMap && !pinned
          ? '현재 위치의 순환로 확인 중' : ev.status,
        selectedRouteId: nextSelected,
      };
    }),
}));

useOverlayStore.subscribe((state, prev) => {
  const { displayMode, showExtra } = state;
  if (displayMode === prev.displayMode && showExtra === prev.showExtra) return;
  try {
    localStorage.setItem(displayKey, JSON.stringify({ displayMode, showExtra }));
  } catch { /* Display settings remain available for this session. */ }
});
