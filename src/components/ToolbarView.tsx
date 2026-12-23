import { useEffect, useRef } from 'react';

export interface ToolbarState {
  routeName: string;
  status: string;
  isLocked: boolean;
  pickers: boolean;
  choice: string;
  routes: { value: string; name: string }[];
  overview: boolean;
  showExtra: boolean;
  version?: string;
  hotkeys?: [string, string];
  showBoss?: boolean;
  bossCountdown?: string;
  compatibility?: boolean;
}

type ToolbarProps = ToolbarState & {
  onClose(): void;
  onRoute(value: string): void;
  onMode(overview: boolean): void;
  onExtra(visible: boolean): void;
  onKeys?(slot: number): void;
  onBoss?(enabled: boolean): void;
  onCompatibility?(enabled: boolean): void;
  onExit(): void;
  confirmRequest?: number;
};

export function ToolbarView({ routeName, status, isLocked, pickers, choice, routes,
  overview, showExtra, onExtra, version, hotkeys = ['F8', 'F9'], onKeys, showBoss, onBoss, bossCountdown, compatibility, onCompatibility, onClose, onRoute, onMode, onExit, confirmRequest = 0 }: ToolbarProps) {
  const exitDialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (confirmRequest && !exitDialog.current?.open) exitDialog.current?.showModal();
  }, [confirmRequest]);

  return (
    <aside className={`fixed left-2 top-2 z-50 rounded-md text-xs text-slate-100 ${isLocked ? 'bg-slate-950/50 px-2 py-1' : 'bg-slate-950/85 px-3 py-1.5'}`}>
      <div className="flex items-center gap-3 whitespace-nowrap">
        {routeName && <strong className="text-amber-300">{routeName}</strong>}
        <span role="status">{status}</span>
        {isLocked ? <span className="text-slate-300" title={`${hotkeys[1]} 설정`}>{hotkeys[1]}</span> :
          <button onClick={onClose} className="text-amber-300">설정 닫기 ({hotkeys[1]})</button>}
      </div>
      {!isLocked && (
        <div className="mt-2 border-t border-slate-700 pt-2">
          <div className="flex flex-wrap items-center gap-3">
            {pickers && <>
              <label>순환로 <select className="rounded bg-slate-800 px-1 py-1" value={choice}
                onChange={(e) => onRoute(e.target.value)}>
                <option value="">현재 지역 자동 선택</option>
                {routes.map((r) => <option key={r.value} value={r.value}>{r.name}</option>)}
              </select></label>
              <label>지도 <select value={overview ? "sanctuary_all" : "auto"} onChange={(e) => onMode(e.target.value === 'sanctuary_all')}
                className="rounded bg-slate-800 px-1 py-1">
                <option value="auto">현재 순환로</option>
                <option value="sanctuary_all">성역 전체</option>
              </select></label>
            </>}
          </div>
          {onKeys && <div className="mt-2 flex items-center gap-3 whitespace-nowrap">
            {['표시·숨김', '설정'].map((name, slot) =>
              <button key={name} type="button" aria-haspopup="menu" onClick={() => onKeys(slot)}
                className="flex items-center gap-2 rounded bg-slate-800 px-2 py-1 hover:bg-slate-700">
                {name} <kbd className="font-sans text-amber-300">{hotkeys[slot]}</kbd> ▾
              </button>)}
            <button type="button" onClick={() => onKeys(2)} className="ml-auto rounded px-2 py-1 text-slate-300 hover:bg-slate-800">단축키 초기화</button>
          </div>}
          <div className="mt-1 flex items-center">
            <label className="flex cursor-pointer items-center gap-2">
              <input type="checkbox" className="accent-teal-400" checked={showExtra} onChange={e => onExtra(e.target.checked)} />
              경로 외 지옥벌레 표시
            </label>
            {onBoss && <label className="ml-4 flex cursor-pointer items-center gap-2" title="출현 5분 전부터 1분 전까지 매분 게임 화면 중앙에 표시합니다.">
              <input type="checkbox" className="accent-teal-400" checked={showBoss ?? true} onChange={e => onBoss(e.target.checked)} />
              <span className="whitespace-nowrap">월드보스 알림{bossCountdown && (
                <span className="tabular-nums text-amber-300"> ({bossCountdown} 남음)</span>
              )}</span>
            </label>}
          </div>
          <div className="mt-1 flex items-center">
            {onCompatibility && <label className="flex cursor-pointer items-center gap-2" title="내장 메뉴와 CPU 경량 모드 사용. 화면 녹화에 오버레이가 표시될 수 있습니다.">
              <input type="checkbox" className="accent-amber-400" checked={!!compatibility} onChange={e => onCompatibility(e.target.checked)} />
              호환성 모드 (재시작 후 적용)
            </label>}
            <button type="button" aria-haspopup="dialog" onClick={() => exitDialog.current?.showModal()} className="ml-auto rounded px-2 py-1 text-red-300 hover:bg-slate-800">
              프로그램 종료
            </button>
          </div>
          <dialog ref={exitDialog} aria-labelledby="exit-question" className="fixed inset-0 m-auto h-fit w-fit rounded-lg border border-slate-700 bg-slate-950 p-4 text-slate-100 shadow-xl backdrop:bg-black/35">
            <h2 id="exit-question" className="text-sm font-semibold">오버레이를 종료할까요?</h2>
            <div className="mt-4 flex justify-end gap-2">
              <button type="button" onClick={() => exitDialog.current?.close()} className="rounded bg-slate-800 px-3 py-1.5 hover:bg-slate-700">취소</button>
              <button type="button" onClick={() => { exitDialog.current?.close(); onExit(); }} className="rounded bg-red-800 px-3 py-1.5 text-white hover:bg-red-700">종료</button>
            </div>
          </dialog>
          <footer className="mt-2 text-center text-slate-400 select-text">배틀태그 : chl39#3379   ·   문의: sangkyu86@gmail.com{version && <span className="ml-2">· <span className="ml-1">v{version}</span></span>}</footer>
        </div>
      )}
    </aside>
  );
}
