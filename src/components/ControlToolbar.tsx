import { ToolbarView } from './ToolbarView';
import { useOverlayStore } from '../store/useOverlayStore';
import { useShallow } from 'zustand/react/shallow';

export function ControlToolbar({ onExit }: { onExit: () => void }) {

  const [pinnedRouteId, isLocked, visionStatus, statusMessage, displayMode, showExtra,
    manualRouteId, gameFound, detectedScreenState] = useOverlayStore(useShallow(s => [
    s.pinnedRouteId, s.isLocked, s.visionStatus, s.statusMessage, s.displayMode, s.showExtra,
    s.manualRouteId, s.diabloWindow.found, s.detectedScreenState,
  ] as const));
  const { routes, toggleLocked, setDisplayMode, setShowExtra, chooseMapRoute } = useOverlayStore.getState();
  const route = routes.find((item) => item.id === pinnedRouteId);

  return <ToolbarView routeName={route?.name ?? ''} status={statusMessage || visionStatus}
    isLocked={isLocked} pickers={!gameFound || detectedScreenState === 'world_map'}
    choice={manualRouteId ?? ''} routes={routes.map(r => ({ value: r.id, name: r.name }))}
    overview={displayMode === 'sanctuary_all'} onClose={toggleLocked} onExit={onExit}
    showExtra={showExtra} onExtra={setShowExtra}
    onRoute={value => chooseMapRoute(value || null)}
    onMode={overview => setDisplayMode(overview ? 'sanctuary_all' : 'auto')} />;
}
