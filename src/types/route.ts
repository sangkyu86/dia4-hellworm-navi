export interface NormRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PathVertex {
  x: number;
  y: number;
}

export interface RouteSpawnPoint {
  id: string;
  routeOrder: number;
  x: number;
  y: number;
  region: string;
  note?: string;
}

export interface RoutePreset {
  id: string;
  name: string;
  region: string;
  waypointName: string;
  aspectRatio: number;
  isLoop: boolean;
  clockwise: boolean;
  boundsInSanctuary?: NormRect;
  waypointPos?: { x: number; y: number };
  pathVertices: PathVertex[];
  routePoints: RouteSpawnPoint[];
}

export interface SanctuaryDataset {
  version: number;
  routeSource: string;
  siteSource: string;
  hellwormSites: (PathVertex & { routeIds: string[] })[];
  mapSource: string;
  tileVersion: string;
  boundsInD4Guides: NormRect;
  routeCount: number;
  sanctuaryAspectRatio: number;
  routes: RoutePreset[];
}

export type DisplayMode = 'auto' | 'sanctuary_all';

export interface WindowRectInfo {
  found: boolean;
  isForeground: boolean;
  x: number;
  y: number;
  width: number;
  height: number;
  windowTitle: string;
}

export interface MinimapMatch {
  routeId?: string;
  confidence: number;
  playerX: number;
  playerY: number;
  minimapRect: NormRect;
  viewSpanX: number;
  viewSpanY: number;
}

export interface AutoWorldMatch {
  playerOnMap?: [number, number] | null;
  routeId: string;
  rect: NormRect;
  confidence: number;
}

export interface AutoConfig {
  enabled: boolean;
  visible: boolean;
  attachToDiablo: boolean;
  preferredRouteId: string | null;
  manualRouteId: string | null;
  autoSwitchRoute: boolean;
  minimapRect: NormRect | null;
}

export interface AutoVisionEvent {
  pinnedRouteId: string | null;
  window: WindowRectInfo;
  screenState: 'world_map' | 'in_game' | 'other';
  worldMap: AutoWorldMatch | null;
  minimap: MinimapMatch | null;
  bestWorldScore: number;
  bestMinimapScore: number;
  ocrText: string | null;
  ocrRouteHint: string | null;
  searching: boolean;
  status: string;
}
