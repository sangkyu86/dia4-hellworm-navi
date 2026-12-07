import type { FC } from 'react';
import { useOverlayStore } from '../store/useOverlayStore';

type Point = { x: number; y: number };

const mmSize = 240;
const center = mmSize / 2;
const clipInset = 4;
const clipRadius = 14;

function closestPoint(a: Point, b: Point, x: number, y: number): Point {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const lengthSq = dx * dx + dy * dy;
  const t = lengthSq ? Math.max(0, Math.min(1, ((x - a.x) * dx + (y - a.y) * dy) / lengthSq)) : 0;
  return { x: a.x + t * dx, y: a.y + t * dy };
}

// Clip the segment to the HUD box. Only the four rounded corners need a
// further distance check. A segment may cross the HUD with both ends outside.
function visibleSegment(a: Point, b: Point): boolean {
  let enter = 0;
  let leave = 1;
  for (const axis of ['x', 'y'] as const) {
    const delta = b[axis] - a[axis];
    if (delta === 0) {
      if (a[axis] < clipInset || a[axis] > mmSize - clipInset) return false;
      continue;
    }
    const lo = (clipInset - a[axis]) / delta;
    const hi = (mmSize - clipInset - a[axis]) / delta;
    enter = Math.max(enter, Math.min(lo, hi));
    leave = Math.min(leave, Math.max(lo, hi));
  }
  if (enter > leave) return false;
  const at = (t: number) => ({ x: a.x + t * (b.x - a.x), y: a.y + t * (b.y - a.y) });
  const start = at(enter);
  const end = at(leave);
  const low = clipInset + clipRadius;
  const high = mmSize - low;
  // If both clipped ends lie in one corner, intersect its quarter circle.
  for (const x of [low, high]) {
    for (const y of [low, high]) {
      const inCorner = (p: Point) => (x === low ? p.x < x : p.x > x) && (y === low ? p.y < y : p.y > y);
      if (inCorner(start) && inCorner(end)) {
        const p = closestPoint(start, end, x, y);
        return Math.hypot(p.x - x, p.y - y) <= clipRadius;
      }
    }
  }
  return true;
}

function returnArrow(points: Point[]) {
  let nearest: Point | undefined;
  let distance = Infinity;
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1], b = points[i];
    if (visibleSegment(a, b)) return null;
    const p = closestPoint(a, b, center, center);
    const d = Math.hypot(p.x - center, p.y - center);
    if (d < distance) { nearest = p; distance = d; }
  }
  if (!nearest) return null;
  const dx = nearest.x - center, dy = nearest.y - center;
  const scale = (center - 20) / Math.max(Math.abs(dx), Math.abs(dy));
  return { x: center + dx * scale, y: center + dy * scale, angle: Math.atan2(dy, dx) * 180 / Math.PI };
}

export const MinimapOverlay: FC = () => {
  const { routes, pinnedRouteId, liveMinimapMatch: match, diabloWindow } = useOverlayStore();
  if (!diabloWindow.found || !match || match.routeId !== pinnedRouteId) return null;
  const activeRoute = routes.find((route) => route.id === pinnedRouteId);
  if (!activeRoute) return null;

  const mmRect = match.minimapRect;
  const toMM = (x: number, y: number) => ({
    x: mmSize * (0.5 + (x - match.playerX) / match.viewSpanX),
    y: mmSize * (0.5 + (y - match.playerY) / match.viewSpanY),
  });
  const vertices = activeRoute.isLoop
    ? [...activeRoute.pathVertices, ...activeRoute.pathVertices.slice(0, 1)]
    : activeRoute.pathVertices;
  const projected = vertices.map((v) => toMM(v.x, v.y));
  const polyPts = projected.map((p) => `${p.x},${p.y}`).join(' ');
  const arrow = returnArrow(projected);

  return (
    <div className="fixed pointer-events-none overflow-hidden rounded-md"
      style={{ left: `${mmRect.x * 100}%`, top: `${mmRect.y * 100}%`,
        width: `${mmRect.width * 100}%`, height: `${mmRect.height * 100}%` }}>
      <svg aria-label="현재 위치 주변 경로" preserveAspectRatio="none" viewBox={`0 0 ${mmSize} ${mmSize}`} className="w-full h-full">
        <defs><clipPath id="minimapClip">
          <rect x="4" y="4" width={mmSize - 8} height={mmSize - 8} rx="14" />
        </clipPath></defs>
        <g clipPath="url(#minimapClip)">
          {activeRoute.pathVertices.length >= 2 && (
            <>
              <polyline
                points={polyPts}
                fill="none"
                stroke="#0B1319"
                strokeWidth={5.5}
                strokeLinejoin="round"
              />
              <polyline
                points={polyPts}
                fill="none"
                stroke="#FFD032"
                strokeWidth={2.8}
                strokeLinejoin="round"
              />
            </>
          )}

          {activeRoute.routePoints.map((rp) => {
            const p = toMM(rp.x, rp.y);
            if (p.x < -20 || p.x > mmSize + 20 || p.y < -20 || p.y > mmSize + 20)
              return null;
            return (
              <circle
                key={rp.id}
                cx={p.x}
                cy={p.y}
                r={4.5}
                fill="#FFFFFF"
                stroke="#0B1319"
                strokeWidth={1.5}
              />
            );
          })}
          {arrow && (
            <path aria-label="경로 복귀 방향" d="M 8 0 L -6 -6 L -3 0 L -6 6 Z"
              transform={`translate(${arrow.x}, ${arrow.y}) rotate(${arrow.angle})`}
              fill="#FFD032" stroke="#0B1319" strokeWidth={1.8} strokeLinejoin="round" />
          )}
          <circle cx={mmSize / 2} cy={mmSize / 2} r={6} aria-label="현재 위치" fill="none" stroke="#4ADE80" strokeWidth={1.5} />
        </g>
      </svg>
    </div>
  );
};
