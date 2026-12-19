import React, { useMemo } from 'react';
import { useOverlayStore } from '../store/useOverlayStore';
import { NormRect, RoutePreset } from '../types/route';

export const WorldMapOverlay: React.FC<{
  liveWorldRect?: NormRect | null;
}> = ({ liveWorldRect }) => {
  const { dataset, routes, selectedRouteId, displayMode, showExtra, diabloWindow } = useOverlayStore();

  const isSanctuaryAll = displayMode === 'sanctuary_all';
  const activeRoute: RoutePreset | undefined = useMemo(
    () => routes.find((r) => r.id === selectedRouteId) || routes[0],
    [routes, selectedRouteId]
  );

  const svgW = 1200;
  const svgH = isSanctuaryAll
    ? Math.round(svgW / (dataset.sanctuaryAspectRatio || 1.2234))
    : Math.round(svgW / (activeRoute?.aspectRatio || 1.708));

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

          </>
        )
      )}
    </svg>
      <svg className="absolute inset-0 w-full h-full overflow-visible" aria-hidden="true">
        {showExtra && dataset.hellwormSites.map(({ x, y, routeIds }, i) => {
          if (isSanctuaryAll ? routeIds.length > 0 : routeIds.includes(activeRoute.id)) return null;
          const b = !isSanctuaryAll && activeRoute.boundsInSanctuary;
          const u = b ? (x - b.x) / b.width : x;
          const v = b ? (y - b.y) / b.height : y;
          if (!diabloWindow.found && (u < 0 || u > 1 || v < 0 || v > 1)) return null;
          return <circle key={`site-${i}`} cx={`${100 * u}%`} cy={`${100 * v}%`}
            r={isSanctuaryAll ? 2.4 : 3.3} fill="#5EEAD4" stroke="#0B1319" strokeWidth={1.4} />;
        })}
        {!isSanctuaryAll && activeRoute.waypointPos && (
          <svg x={`${100 * activeRoute.waypointPos.x}%`} y={`${100 * activeRoute.waypointPos.y}%`}
            width={20} height={20} overflow="visible">
            <g filter="url(#markerShadow)">
              <polygon points="0,-8 8,0 0,8 -8,0" fill="#60A5FA" stroke="#0B1319" strokeWidth={2} />
              <circle r={2} fill="#0B1319" />
            </g>
          </svg>
        )}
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
  ), [activeRoute, showExtra, dataset.hellwormSites, diabloWindow.found, isSanctuaryAll, routes, selectedRouteId, svgH, svgW]);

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
