import type { AutoWorldMatch, NormRect, RoutePreset } from './types/route';

const sanctuary: NormRect = { x: 0, y: 0, width: 1, height: 1 };

function bounds(routes: RoutePreset[], id: string) {
  if (id === 'sanctuary-overview') return sanctuary;
  const box = routes.find((route) => route.id === id)?.boundsInSanctuary;
  return box && box.width > 0 && box.height > 0 ? box : null;
}

// Express a rectangle in a new coordinate system using the same two landmarks.
function transform(rect: NormRect, from: NormRect, to: NormRect): NormRect {
  const scaleX = to.width / from.width;
  const scaleY = to.height / from.height;
  return {
    x: to.x + (rect.x - from.x) * scaleX,
    y: to.y + (rect.y - from.y) * scaleY,
    width: rect.width * scaleX,
    height: rect.height * scaleY,
  };
}

export function worldFrame(routes: RoutePreset[], match: AutoWorldMatch | null, target: string) {
  if (!match) return null;
  if (match.routeId === target) return match.rect;
  const source = bounds(routes, match.routeId);
  const destination = bounds(routes, target);
  return source && destination ? transform(destination, source, match.rect) : null;
}
