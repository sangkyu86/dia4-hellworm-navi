import React, { useMemo } from 'react';
import { useOverlayStore } from '../store/useOverlayStore';
import { NormRect, PathVertex, RoutePreset } from '../types/route';

interface ArrowChevron {
  x: number;
  y: number;
  angleDeg: number;
}

function computeChevrons(
  vertices: PathVertex[],
  isLoop: boolean,
  canvasW: number,
  canvasH: number,
  spacingPx = 115
): ArrowChevron[] {
  if (vertices.length < 2) return [];
  const chevrons: ArrowChevron[] = [];
  const segCount = isLoop ? vertices.length : vertices.length - 1;
  let carry = spacingPx * 0.45;

  for (let i = 0; i < segCount; i++) {
    const a = vertices[i];
    const b = vertices[(i + 1) % vertices.length];
    const ax = a.x * canvasW;
    const ay = a.y * canvasH;
    const bx = b.x * canvasW;
    const by = b.y * canvasH;
    const dx = bx - ax;
    const dy = by - ay;
    const segLen = Math.hypot(dx, dy);
    if (segLen < 4) continue;
    const angleDeg = (Math.atan2(dy, dx) * 180) / Math.PI;

    let dist = carry;
    while (dist < segLen - 14) {
      const t = dist / segLen;
      chevrons.push({
        x: ax + dx * t,
        y: ay + dy * t,
        angleDeg,
      });
      dist += spacingPx;
    }
    carry = Math.max(18, dist - segLen);
  }
  return chevrons;
}

export const WorldMapOverlay: React.FC<{
  liveWorldRect?: NormRect | null;
}> = ({ liveWorldRect }) => {
  const { dataset, routes, selectedRouteId, displayMode, diabloWindow } = useOverlayStore();

  const isSanctuaryAll = displayMode === 'sanctuary_all';
  const activeRoute: RoutePreset | undefined = useMemo(
    () => routes.find((r) => r.id === selectedRouteId) || routes[0],
    [routes, selectedRouteId]
  );

  const svgW = 1200;
  const svgH = isSanctuaryAll
    ? Math.round(svgW / (dataset.sanctuaryAspectRatio || 1.2234))
    : Math.round(svgW / (activeRoute?.aspectRatio || 1.708));

  const chevrons = useMemo(() => {
    if (isSanctuaryAll || !activeRoute) return [];
    return computeChevrons(activeRoute.pathVertices, activeRoute.isLoop, svgW, svgH, 108);
  }, [isSanctuaryAll, activeRoute, svgW, svgH]);

  // Pan and zoom update the outer rectangle. Route geometry stays in SVG coordinates.
  const artwork = useMemo(() => (
    <>
    <svg
      preserveAspectRatio="none"
      viewBox={`0 0 ${svgW} ${svgH}`}
      className="absolute inset-0 w-full h-full overflow-visible"
    >
      <defs>
        <filter id="markerShadow" x="-30%" y="-30%" width="160%" height="160%">
          <feDropShadow dx="0" dy="1.5" stdDeviation="2" floodColor="#000000" floodOpacity="0.88" />
        </filter>
      </defs>

      {isSanctuaryAll ? (
        <>
          {/* Regional loops projected onto the Sanctuary map */}
          {routes.map((rt) => {
            const b = rt.boundsInSanctuary;
            if (!b || rt.pathVertices.length < 2) return null;
            const ptsStr = rt.pathVertices
              .map((v) => `${(b.x + v.x * b.width) * svgW},${(b.y + v.y * b.height) * svgH}`)
              .join(' ');
            const isSelected = rt.id === selectedRouteId;
            return (
              <g key={rt.id}>
                <polygon
                  points={ptsStr}
                  fill={isSelected ? 'rgba(250,204,21,0.12)' : 'rgba(250,204,21,0.03)'}
                  stroke="#0F172A"
                  strokeWidth={5.5}
                  strokeLinejoin="round"
                />
                <polygon
                  points={ptsStr}
                  fill="none"
                  stroke={isSelected ? '#FDE047' : '#FFD032'}
                  strokeWidth={3}
                  strokeLinejoin="round"
                />
              </g>
            );
          })}
        </>
      ) : (
        activeRoute && (
          <>
            {/* Double-stroked Golden Loop Polyline */}
            {activeRoute.pathVertices.length >= 2 && (
              <>
                {activeRoute.isLoop ? (
                  <>
                    <polygon
                      points={activeRoute.pathVertices
                        .map((v) => `${v.x * svgW},${v.y * svgH}`)
                        .join(' ')}
                      fill="none"
                      stroke="#0B1319"
                      strokeWidth={8.5}
                      strokeLinejoin="round"
                      strokeLinecap="round"
                    />
                    <polygon
                      points={activeRoute.pathVertices
                        .map((v) => `${v.x * svgW},${v.y * svgH}`)
                        .join(' ')}
                      fill="none"
                      stroke="#FFD032"
                      strokeWidth={4.6}
                      strokeLinejoin="round"
                      strokeLinecap="round"
                    />
                  </>
                ) : (
                  <>
                    <polyline
                      points={activeRoute.pathVertices
                        .map((v) => `${v.x * svgW},${v.y * svgH}`)
                        .join(' ')}
                      fill="none"
                      stroke="#0B1319"
                      strokeWidth={8.5}
                      strokeLinejoin="round"
                      strokeLinecap="round"
                    />
                    <polyline
                      points={activeRoute.pathVertices
                        .map((v) => `${v.x * svgW},${v.y * svgH}`)
                        .join(' ')}
                      fill="none"
                      stroke="#FFD032"
                      strokeWidth={4.6}
                      strokeLinejoin="round"
                      strokeLinecap="round"
                    />
                  </>
                )}
              </>
            )}

            {/* 3. Directional White Chevrons (>) */}
            {chevrons.map((ch, idx) => (
              <g
                key={idx}
                transform={`translate(${ch.x}, ${ch.y}) rotate(${ch.angleDeg})`}
                className="pointer-events-none"
              >
                <polyline
                  points="-5,-5.5 4.5,0 -5,5.5"
                  fill="none"
                  stroke="#0B1319"
                  strokeWidth={4.8}
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
                <polyline
                  points="-5,-5.5 4.5,0 -5,5.5"
                  fill="none"
                  stroke="#FFFFFF"
                  strokeWidth={2.3}
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
              </g>
            ))}

            {/* 5. Blue Waypoint Diamond (순간이동진) */}
            {activeRoute.waypointPos && (
              <g
                transform={`translate(${activeRoute.waypointPos.x * svgW}, ${
                  activeRoute.waypointPos.y * svgH
                })`}
                filter="url(#markerShadow)"
              >
                <polygon
                  points="0,-11 11,0 0,11 -11,0"
                  fill="#60A5FA"
                  stroke="#0B1319"
                  strokeWidth={2.5}
                />
                <circle cx={0} cy={0} r={2.6} fill="#0B1319" />
              </g>
            )}


          </>
        )
      )}
    </svg>
      <svg className="absolute inset-0 w-full h-full overflow-visible" aria-hidden="true">
        {isSanctuaryAll ? routes.map(route => {
          const b = route.boundsInSanctuary;
          return b && route.routePoints.map(pt => (
            <circle key={pt.id} cx={`${100 * (b.x + pt.x * b.width)}%`} cy={`${100 * (b.y + pt.y * b.height)}%`}
              r={3.2} fill="#FFDE63" stroke="#0F172A" strokeWidth={1.3} />
          ));
        }) : activeRoute.routePoints.map(pt => (
          <circle key={pt.id} cx={`${100 * pt.x}%`} cy={`${100 * pt.y}%`}
            r={5.2} fill="#FFFFFF" stroke="#0B1319" strokeWidth={2.2} />
        ))}
      </svg>
    </>
  ), [activeRoute, chevrons, isSanctuaryAll, routes, selectedRouteId, svgH, svgW]);

  const bgImageUrl = diabloWindow.found ? null : isSanctuaryAll ? '/maps/sanctuary.avif' : `/maps/${activeRoute.id}.avif`;
  const previewWidth = Math.min(window.innerWidth * 0.83, window.innerHeight * 0.76 * svgW / svgH);
  const previewHeight = previewWidth * svgH / svgW;
  const frame = liveWorldRect ?? {
    x: (1 - previewWidth / window.innerWidth) / 2, y: (1 - previewHeight / window.innerHeight) / 2,
    width: previewWidth / window.innerWidth, height: previewHeight / window.innerHeight,
  };

  if (!activeRoute && !isSanctuaryAll) return null;

  return (
    <div
      style={{
        left: `${frame.x * 100}%`,
        top: `${frame.y * 100}%`,
        width: `${frame.width * 100}%`,
        height: `${frame.height * 100}%`,
        opacity: 0.94,
      }}
      className="fixed pointer-events-none"
    >
      {/* Terrain background for desktop preview */}
      {bgImageUrl && (
        <img
          src={bgImageUrl}
          alt="D4Guides 성역 지형도"
          draggable={false}
          className="absolute inset-0 w-full h-full object-fill rounded-lg pointer-events-none opacity-90"
        />
      )}

      {artwork}


    </div>
  );
};
