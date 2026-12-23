# AGENTS.md — Diablo IV 지옥벌레 파밍 경로 오버레이 (`dia4-hellworm-navi`)

이 문서는 다른 AI 에이전트나 개발자가 현재 프로젝트를 즉시 파악하고 이어서 작업할 수 있도록 작성된 핸드오프 가이드입니다. 오버레이 제작자는 **sangkyu86**입니다. [사용자 안내](README.md)

---

## 1. 프로젝트 목적 및 절대 안전 원칙 (Zero-Intrusion Guardrails)

디아블로4 실행 창 위에 **지옥벌레 파밍 순환로 17개와 경로 위 방문점 364곳**을 표시하는 외부 투명 오버레이 애플리케이션입니다.

F9의 **경로 외 지옥벌레 표시**는 Tab 지도와 일반 지도 창의 청록색 점만 제어한다. 기존 설정 파일에서 `hide_extra`가 없으면 표시한다. WebView2 메뉴와 자체 그리기 메뉴가 모두 `panel::EXTRA`를 사용하며 미니맵과 순환로 선택에는 영향이 없다.

### 미니맵 자동 선택 및 화면 여백

설정창의 단축키는 `native/hotkeys.rs`가 처리한다. `display.json`의 `hotkeys` 배열은 표시·숨김과 설정 순서이며 1~11은 F1~F11, 12~22는 Ctrl 조합, 23~33은 Shift 조합이다. 기본값은 [8, 9]다. 일반 메뉴와 내장 메뉴 모두 하단에 `CARGO_PKG_VERSION`을 표시한다.

`minimap_session.rs`의 빈 경로 목록은 전체 자동 탐색 요청이다. `build.rs`가 `grid_samples.rs`로 D4Guides WebP 17개 지역의 가로 300·600픽셀 명암 지도를 생성해 EXE에 내장한다. `hud_atlas.rs`는 첫 검색 시 축소 단계를 만들고 일반 모드에서 CPU 수에 따라 최대 4개 스레드로 후보를 비교한다. 경량 모드에서는 순차 처리한다. 검색 결과가 도착하면 워커를 깨워 새 화면으로 확인한다. 축소 지형으로 후보를 추리고 좁은 범위는 가로 600픽셀 지도의 후보 주변에서 세부 지형을 대조한다. `minimap_discovery.rs`의 기존 주변 지형 검색은 지도 경계를 포함한 미확정 화면에 사용한다. 새 HUD 프레임에서 검증한 뒤 단일 경로 추적으로 전환한다. 일치하지 않으면 일반 450ms, 경량 1500ms 이상 대기하고 동일한 화면은 6초간 반복 검색을 막는다. 후보가 있었지만 현재 화면 검증에 실패하거나 만료된 경우만 기존 탐색 간격에 한 번 더 확인한다. 이미 확인한 위치를 잃은 일반 모드에서는 600ms 후 전체 탐색으로 전환한다. 진행 중인 보정이 있으면 최대 800ms까지 기다린다. Tab에서 플레이어와 자동 경로를 확정하지 못한 지역 후보도 같은 방식으로 전환한다. 플레이어가 확인된 초기 탐색과 경량 모드는 1.8초 기준을 유지하며 수동 선택과 던전 숨김이 우선한다. 전체 자동 탐색 회귀 검사는 `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib global_ -- --ignored --nocapture --test-threads=1`로 실행한다. 기본 255장, 위치·배율·밝기·가림을 바꾼 51장, 다색 아이콘을 추가한 51장을 모두 통과해야 한다. 두 변형 세트는 Tab 지형을 이용한 결과도 검사한다. 내장 지도를 변형한 합성 테스트이므로 실제 플레이 화면의 정확도와 구별한다.

`vision.rs`는 상하 검은 띠를 확인한다. `worker.rs`는 전체 캡처에서 띠를 제외하고 부분 캡처와 출력 위치에 위쪽 여백을 더한다. 창 이동 검증에는 원본 클라이언트 좌표를 유지한다.

Tab 참조 미니맵의 기본 탐색이 위치를 확정하지 못하면 `tab_terrain.rs`의 `resolve`가 인접 배율에서 밝기와 세부 지형을 비교한다. 축척을 다시 결정한 뒤 같은 크기의 다른 위치도 대조한다. 이 검증은 Tab 참조가 없는 `global_sweep`과 별개다.

### Windows 호환성 검사

`compatibility.rs`는 Windows 빌드와 캡처 제외 정책을 결정한다. `display.json`의 `compatibility`는 다음 시작 시 경량 모드와 캡처 제외 생략을 함께 적용한다. `native/startup.rs`에서 현재·직전 실행 로그를 유지한다. 빌드한 EXE의 `--check-windows`는 일반 로그와 별개인 `windows-check.log`에 GDI 캡처, GDI+, 지도 데이터, 창 초기화 결과를 남기고 종료한다. 게임 및 단축키를 사용하지 않는다.

Windows 10 22H2 x64에서 `powershell -NoProfile -File .\tools\check-windows.ps1 -RequireWin10_22H2`로 빌드 19045를 확인한 뒤 일반·호환 모드를 각각 검사한다. 다른 Windows 환경에서는 해당 스위치를 생략한다. 이 검사는 실제 인게임 경로, WebView2 표시와 단축키 동작까지 검증하지 않는다.

### 실시간 미니맵 디버깅

`cargo run --locked --manifest-path src-tauri/Cargo.toml --example route_watch -- 40`으로 40초간 현재 경로 창의 표시 여부와 별도 자동 인식 작업의 상태를 대조한다. 최대 180초이며 잠시 연산량이 증가한다. 디버그 빌드에서 환경 변수 `DIA4_TRACE_HUD=1`을 지정하면 위치 추적 실패 시 마지막 위치 검증과 지형 관측 이후 경과 시간, 보정 대기 여부를 출력한다. `layer`는 기존 창의 표시 플래그다. 인식 결과와 점수, 여백 보정 및 중단 횟수는 별도 작업의 값이며 실행 중인 EXE의 내부 상태와 다를 수 있다. 화면이나 OCR 원문을 파일로 저장하지 않는다.

게임 창 위치만 바뀌면 상대 좌표 기반의 추적을 유지하고 캡처·표시 원점은 갱신한다. 캡처 도중 이동한 화면은 표시하지 않는다. 게임 창 크기가 같으면 `vision::stable_bars`는 기존 상하 여백 경계가 2픽셀 이내로 변할 때 기존 좌표를 유지한다. 3~8픽셀 변화는 `vision::confirm_bars`에서 다음 측정으로 확인한다. 경계가 사라진 경우에는 양쪽 여백 안쪽까지 검은지 확인한다. 마지막 관측 후 90~180ms 구간에서 최근 900ms 이내 기준 위치가 있으면 아이콘을 제외한 지형 이동 검색을 ±3에서 ±10픽셀까지 넓힌다. 캡처 간격이 벌어져 지형이 바뀌면 350ms 이내에 새 화면으로 직전 위치 주변을 검증한다. 기본 정합이 실패하면 이미 메모리에 있는 지역 지도에서 밝거나 채도가 높은 아이콘을 제외하고 명암과 윤곽을 모두 대조한다. 트레이 진단 정보의 추적 중단 횟수는 게임 화면에서 미니맵 표시 데이터가 끊긴 경우를 집계하며 최근 복귀 시간은 마지막으로 복구된 구간 기준이다.

Tab을 열 때 최근 미니맵 위치와 축척만 남기고 이전 추적 작업은 폐기한다. 8초 이내 같은 경로로 돌아오면 첫 화면에서 즉시 지형을 검증한다. 미니맵 추적 실패 후에는 최근 900ms 동안 관측한 위치 주변을 우선 검색하며, 전체 지역 탐색을 시작해도 최대 12초간 이전 Tab 지형으로 추가 확인할 수 있다. 전체 검색에서 Tab 지형을 사용한 결과는 다음 HUD 화면에서 재검증한다. 던전, 로딩, 창 전환 및 수동 선택 변경 시 Tab 복귀용 위치를 지운다. 전체 화면이 세 번 연속 검으면 자동 선택과 이전 지형을 초기화해 다음 미니맵을 전체 지역에서 검색한다. 수동 선택과 던전 숨김은 유지한다.

### 표시 복구 및 진단

`native/mod.rs`에서 2초마다 F8/F9 등록 실패를 재시도하고 게임 활성 상태에서 창 표시와 순서를 점검한다. 창 재생성은 최소 5초 간격이다. 수동 복구는 내장 설정 메뉴를 사용한다. `native/diagnostics.rs`는 트레이에서 사용자가 복사를 요청할 때 Windows와 화면 환경, 최근 활성 게임 상태를 텍스트로 복사한다. 이미지, 창 제목, OCR 원문을 수집하거나 전송하지 않는다. `worker.rs`는 전체 화면 캡처에서 내부 표본이 세 번 연속 검으면 캡처 버퍼를 해제하고 재시도한다.

### 리소스 관리와 캡처 제외

`WindowRectInfo::can_track`은 포커스와 게임 영역 노출 여부를 구분한다. 비활성 상태에서 위쪽 창의 DWM 경계와 게임 클라이언트 영역을 대조한다. 알려진 Windows 영역 캡처 창이 보이면 기존 위치를 유지하고 캡처 화면을 정합하지 않는다. 트레이의 스크린샷·녹화 포함은 현재 실행의 UI 스레드에서만 캡처 제외를 해제하며 파일에 저장하지 않는다.

`src-tauri/src/resources.rs`에서 RAM 8GiB 이하, 가용 물리 메모리 1.5GiB 미만, 가용 커밋 1GiB 미만, 논리 프로세서 4개 이하, AVX2 미지원 중 하나에 해당하면 경량 모드를 사용한다. `DIA4_LOW_MEMORY=1`로 재현한다. 경량 모드는 실행 중 해제하지 않는다. 새 WebView2 생성과 GPU 지형 검색을 건너뛰고 지형 템플릿 캐시를 24개로 제한한다. 미니맵 이동 중 약 30Hz, 정지 중 약 15Hz, Tab 약 10Hz를 상한으로 둔다.

`SetWindowDisplayAffinity` 실패는 F9에서 알리고 계속 실행한다. 리소스 부족 오류(예: `0x80070008`)는 경량 모드 전환 사유다. 클릭 통과 스타일 적용 실패와 구분한다.

### 실행과 조작

Windows 10 x64 버전 2004 이상 또는 Windows 11 x64에서 `dia4-overlay.exe`를 실행한다. 게임은 창 모드 또는 테두리 없는 전체 화면으로 열고 야외에서 Tab 지도를 열어 현재 위치를 맞춘다. 게임을 실행하기 전에는 경로 미리보기를 사용할 수 있다. [무설치 단일 EXE 다운로드](https://github.com/sangkyu86/dia4-hellworm-navi/releases/latest/download/dia4-overlay.exe)

| 조작 | 결과 |
| --- | --- |
| 게임 창이 없을 때 | `native/desktop.rs`는 일반 창 상단에 설정을 자식 창으로 배치한다. F9로 접고 펼칠 수 있으며 지도는 그 아래 영역을 채운다. 창 크기를 조절할 때 상단 영역을 제외하고 지도 종횡비를 유지한다. 게임 감지 시 설정 창은 경로 창에 소유되지 않는 별도 최상위 창이 된다. Tab 인식 전에도 순환로를 선택할 수 있다. 최소화된 게임은 실행 중으로 간주한다. |
| Tab 지도 열기 | 지형과 플레이어 위치를 찾아 순환로를 표시한다. 확대·축소와 드래그에 경로선이 따라가고 방문점 원은 화면에서 같은 크기를 유지한다. |
| Tab 지도 닫기 | 야외에서 고정한 경로를 미니맵에 투영한다. 경로가 화면 밖에 있으면 복귀 방향을 화살표로 표시한다. |
| F8 / F9 | F8은 오버레이 표시·숨김, F9는 설정 열기·닫기다. |
| 트레이 아이콘 | 좌클릭으로 설정을 연다. 우클릭 메뉴에서 표시·숨김, 설정, 오버레이 복구, 진단 정보 복사, 종료를 선택한다. 종료 시 확인창이 열린다. |

F9 메뉴는 설치된 WebView2로 내장 React 화면을 연다. WebView2를 사용할 수 없는 PC에서는 같은 EXE가 메뉴를 직접 그린다. 표시 설정은 `%LOCALAPPDATA%\com.dia4tools.hellworm\display.json`에 저장한다.

### 반드시 지켜야 할 안전 규칙
오버레이는 OS가 제공하는 창 정보와 데스크톱 화면만 사용하며, **게임 프로세스와 완전히 격리**되어야 합니다.
- **절대 금지:** 프로세스 메모리 읽기/쓰기(`ReadProcessMemory`), DLL 인젝션 / DirectX 후킹, 네트워크 패킷 스니핑, 마우스·키보드 입력 자동화(매크로/SendInput).
- **허용 방식:**
  1. OS 레벨 데스크톱 화면 캡처 (`Win32 GDI BitBlt` 등)
  2. 외부 투명 최상위 클릭투과 윈도우 (`WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`)
  3. 오버레이 자기 자신 캡처 제외 (`SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`) — Windows에 오버레이 창의 캡처 제외를 요청합니다. 게임 창을 가린 다른 창은 캡처에 포함될 수 있습니다.

---

## 2. 기술 스택 및 개발 환경 주의사항

- **배포판:** Rust + Win32 레이어드 창, GDI+ 렌더링과 EXE에 정적으로 연결한 WebP 디코더, F9용 React 메뉴와 WebView2 미설치 시 사용하는 자체 그리기 메뉴. x64 MSVC CRT는 정적으로 연결합니다.
- **화면 인식:** `windows = "0.58"` (Win32 GDI, WinRT Windows.Media.Ocr) 및 `image = "0.25"`.
- **브라우저 미리보기:** React 19 + TypeScript + Vite 6 + Tailwind CSS v4 + Zustand 5.

### 환경 실행 주의사항
1. Windows EXE는 Rust stable x64 MSVC, Visual Studio Build Tools의 C++ 데스크톱 개발 도구와 Windows SDK로 빌드합니다. 브라우저 미리보기나 내장 React 메뉴를 변경할 때 Node v24.13.1과 pnpm 9를 사용합니다.
2. **Rust Dev 최적화:** 실시간 멀티스케일 ZNCC 지형 매칭 연산 속도를 위해 `src-tauri/Cargo.toml`에 `[profile.dev] opt-level = 2`가 설정되어 있습니다. 제거하지 마세요.

### 주요 명령어
```powershell
# 개발 모드 실행 (투명 오버레이 실행)
.\start-dev.ps1

# 프론트엔드 단독 타입 체크 및 번들 빌드
fnm use 24.13.1  # fnm이 설정된 셸에서 실행
node -v          # v24.13.1 확인
pnpm install --frozen-lockfile
pnpm build

# Rust 백엔드 컴파일 검증
cargo check --manifest-path src-tauri/Cargo.toml

# 인식·상태 전환·네이티브 렌더링 테스트
cargo test --locked --manifest-path src-tauri/Cargo.toml

# 지도 인식 속도와 좌표 검증 (입력 준비 후 각 단계의 중앙값을 ms로 출력)
cargo run --locked --release --target x86_64-pc-windows-msvc --manifest-path src-tauri/Cargo.toml --example timing

# 합성 화면 327개에서 위치와 배율 검증. 전체 지도 72개와 Tab 참조 미니맵 255개 모두 통과해야 한다.
cargo run --locked --release --target x86_64-pc-windows-msvc --manifest-path src-tauri/Cargo.toml --example accuracy_check

# Windows x64 무설치 배포 파일 빌드 (release/dia4-overlay.exe)
.\build-release.ps1
```

---

## 3. 완료된 작업 내역 요약

### 3.1 D4Guides 지형과 인벤 순환로
- 지도와 순간이동진은 [D4Guides](https://d4guides.gg/ko/world-map), 순환로와 방문점은 [인벤 게시글](https://www.inven.co.kr/board/diablo4/6023/11499)에서 가져옵니다.
- **`src/data/sanctuaryHellworms.json` 생성 완료:**
  - **순환로 방문점 364곳**. 전체 지도와 지역 지도가 동일한 `routePoints`를 사용합니다.
  - `hellwormSites`는 [TH.GL](https://diablo4.th.gl/ko/guides/지옥벌레)의 지옥벌레 출현 후보 756곳을 성역 정규화 좌표로 저장합니다. TH.GL과 D4Guides 양쪽에 같은 이름으로 올라온 순간이동진 48곳으로 아핀 변환을 구했습니다. D4Guides 32768픽셀 타일 좌표에서 각 방문점과 가장 가까운 후보의 거리는 모두 9픽셀 미만이며, 해당 순환로 ID를 후보의 `routeIds`에 넣었습니다. 360곳이 순환로와 겹치고 나머지 396곳은 어떤 순환로에도 속하지 않습니다. 원본 경로나 방문점 좌표를 갱신할 때에는 이 대응 관계를 재검증하세요.
  - **7개 전 지역 · 17개 최적 순환로** (`routes`):
    1. `kehjistan-north-desert` — 케지스탄 · 북부 사막 (황실 도서관, 21곳) **[기본 선택 루트]**
    2. `nahantu-kurast` — 나한투 · 쿠라스트 부두 (쿠라스트 부두, 21곳)
    3. `nahantu-samuk` — 나한투 · 사무크 (사무크, 24곳)
    4. `scosglen-marowen` — 스코스글렌 · 마로웬 (마로웬, 23곳)
    5. `scosglen-forest` — 스코스글렌 · 숲 (파로브루, 23곳)
    6. `skovos-west` — 스코보스 · 서쪽 (멍텅구리의 채석장, 22곳)
    7. `skovos-east` — 스코보스 · 동쪽 (티리엘의 야영지, 20곳)
    8. `dry-steppes-jirandai` — 메마른 평원 · 남부 (지란다이, 28곳)
    9. `fractured-peaks-ne` — 조각난 봉우리 · 북동부 (키요바샤드, 26곳)
    10. `fractured-peaks-nw` — 조각난 봉우리 · 북서부 (메네스타드, 23곳)
    11. `hawezar-wejinani` — 하웨자르 · 웨지나니 (웨지나니, 27곳)
    12. `hawezar-marsh` — 하웨자르 · 습지 (라카트 성채의 폐허: 내부 안뜰, 21곳)
    13. `kehjistan-geakul` — 케지스탄 · 남부 (게아 쿨, 21곳)
    14. `kehjistan-coast` — 케지스탄 · 해안 (강철늑대단 야영지, 23곳)
    15. `dry-steppes-north` — 메마른 평원 · 북부 (운명의 은신처, 21곳)
    16. `dry-steppes-fields-of-hatred` — 메마른 평원 · 증오의 전장 (알주다, 11곳)
    17. `kehjistan-fields-of-hatred` — 케지스탄 · 증오의 전장 (덴샤르, 9곳)
  - 모든 순환로는 **1번 시작점부터 시계 방향(`clockwise: true`) 순번 정렬**, 순간이동진이 지역 화면 안에 있을 때의 좌표(`waypointPos`), 성역 전체 지도 내 정규화 바운딩 박스(`boundsInSanctuary`)를 포함합니다. `boundsInD4Guides`는 성역 전체 화면이 차지하는 D4Guides 타일 좌표 범위입니다.
- **`public/maps/*.avif` (18종):** D4Guides 타일에서 직접 생성한 미리보기입니다. `tools/build_map_previews.py`가 AVIF와 네이티브 WebP를 함께 생성합니다. `src-tauri/tests/fixtures/maps/`의 과거 PNG는 회귀 테스트에만 사용합니다.
- **`src-tauri/resources/terrain_masks.bin` (`644.2 KiB`):** 성역 전체(`320×262`) 및 17개 순환로(`240×141`)의 D4Guides 길 대비(`0..255`) 바이너리 템플릿 (`automatch.rs`에서 `include_bytes!`로 직접 내장).

`pathVertices`는 굽은 길까지 표현하는 선의 꼭짓점이고, `routePoints`는 화면에 점으로 표시하는 방문 위치다. 현재 경로는 모두 시계 방향으로 닫힌다. 지역 지도 좌표 `(u, v)`는 0~1 범위다. `boundsInSanctuary`가 `(x, y, width, height)`이면 성역 좌표는 `(x + u × width, y + v × height)`다. 같은 방식으로 `boundsInD4Guides`를 적용하면 타일 좌표를 얻는다. `waypointPos`는 순간이동진이 해당 지역 지도 안에 있을 때만 들어간다.

### 3.2 Rust 백엔드 (`src-tauri/src/`)
- **`overlay.rs`:**
  - `Diablo IV Main Window Class` 및 창 제목(`Diablo IV` / `디아블로 IV`) 탐색, 클라이언트 영역 스크린 좌표 계산(`GetClientRect` + `ClientToScreen`), 포그라운드 포커스 감지.
  - `apply_overlay_flags`: `WDA_EXCLUDEFROMCAPTURE` 설정 및 클릭 투과(`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) 제어.
- **`vision.rs`:**
  - `screen_capture.rs`의 `capture_screen_roi`는 스레드별 GDI DIB 하나를 전체 화면·미니맵 ROI에 재사용합니다. `BitBlt`와 `GdiFlush` 후 요청 영역만 RGBA로 복사합니다.
  - `classify_from_image`: 하단 체력 구슬(붉은 픽셀 비율)과 화면 중앙 색채 통계를 이용해 현재 화면을 `"world_map"`(전체 지도 `Tab`), `"in_game"`(인게임 플레이), `"other"`(로딩/메뉴)로 판별.
  - `compute_d4_minimap_rect`: 창 높이 비례 방식으로 16:9 / 16:10 / 21:9 해상도 공통 우상단 미니맵 정규화 영역 계산.
- **`automatch.rs` (무설정 자동 지형 정합 엔진):**
  - x64에서 AVX2와 FMA를 지원하면 `correlation.cpp`로 후보를 추리고 Rust에서 전체 유효 샘플로 최종 점수를 계산합니다. C++ 코드는 정적으로 연결합니다. 지원하지 않는 CPU에서는 Rust로 계산합니다. 디버그 빌드에서 `DIA4_TEST_SCALAR=1` 환경 변수로 이 경로를 검증할 수 있습니다.
  - `terrain_index.rs`는 내장 지형을 여러 배율로 축소한 뒤 16×8칸의 밝기 특징을 128비트로 저장합니다. 인덱스는 시작 시 백그라운드에서 메모리에 생성합니다. 확대 지도에서는 `terrain_gpu.cpp`가 별도의 D3D11 장치에서 특징을 비교합니다. GPU 준비 중이거나 응답이 지연되면 CPU로 비교합니다. 게임 그래픽 장치나 프로세스에 접근하지 않습니다.
  - 후보를 화면 전체와 다시 대조하고, 점수가 불분명하면 기존 다중 배율 탐색을 진행합니다. 지도 이동을 예측할 때도 현재 지형으로 검증합니다. 동일 화면 재검사 시간은 캐시가 적용된 결과이므로 최초 탐색과 구분합니다. 미니맵은 Tab 지형을 1/2와 1/4로 축소한 자료로 후보를 찾고 원래 해상도로 위치와 배율을 확인합니다.
  - UI 요소·아이콘·텍스트 픽셀에 가중치 `0`을 부여하고 국소 박스 평균을 차감(`high_pass`)하여 지옥물결 붉은 색조나 밝기 편차에 영향받지 않도록 정규화.
  - **표시와 정합 범위:** 성역 전체 보기에는 각 순환로의 `routePoints` 364곳을 표시합니다. Tab 전체 지도 정합은 17개 순환로와 `sanctuary-overview`를 함께 검색합니다. 성역 템플릿이 일치하면 `boundsInSanctuary`로 선택한 순환로의 표시 영역을 계산합니다. 플레이 화면에서는 수동 선택 또는 Tab 후보를 우선 검색합니다. 후보가 없거나 자동 추적을 잃으면 미니맵에서 독립적으로 위치를 찾습니다.
  - **전체 지도(`Tab` 또는 사용자 지정 키) 정합:** Coarse(최소 `48px` 폭, 15단계 로그 스케일) → Fine(최소 `128px` 폭 정밀 보정) 및 이후 프레임별 경량 추적(`track_world`)으로 지도 확대/축소(Zoom) 및 드래그 이동(Pan) 실시간 반영.
  - 2:1보다 넓은 화면에서는 중앙 지도부터 검색하고 일치 영역을 창 좌표로 환산합니다.
  - 전체 지도와 미니맵은 D4Guides 길 대비와 명암(`resources/d4guides_luma.bin`)으로 정합합니다. `tools/build_d4guides_terrain.py`가 같은 타일 버전과 지역 범위로 표시·인식 자산을 모두 생성하며, 지역 안에 들어오는 순간이동진의 좌표를 원본과 대조합니다.
- **`ocr.rs`:**
  - Tab 지형 후보가 경합할 때 지역명 영역을 읽습니다. OCR로 하나의 순환로를 특정하고 지형도 그 후보를 지지할 때 선택합니다. 던전 층 목록 검사는 독립적으로 수행합니다.
- **`world_session.rs`**는 전체 탐색을 별도 스레드에서 실행하고 현재 화면의 지형으로 결과를 재검증합니다. 지도를 닫거나 던전을 확인하거나 창이 변경되면 대기 중인 결과를 폐기합니다. 재개방 시에는 10초 이내의 일치 지형을 다시 검증합니다. 줌 중 정합이 끊기면 재탐색하면서 마지막 위치를 최대 250ms 동안 표시합니다. 이 위치는 플레이어 좌표 확정에 사용하지 않습니다.
- **`worker.rs`:**
  - 미니맵에 오브젝트가 나타나면 `minimap_session.rs`에서 기존 정밀 이동 판정 실패 시 최대 ±3픽셀 이동을 비교합니다. 중앙 4점을 제외한 표본 96개 중 70개 이상이 일치하고 4개 구역 중 3개 이상에서 지형 명암이 충분할 때만 채택합니다. `tab_terrain.rs`의 `verify_tracked`는 이미 추적 중인 위치 주변에서만 밝거나 채도가 높은 아이콘을 가린 뒤 재검증합니다. 최초 탐색과 경쟁 후보 비교에는 이 마스크를 쓰지 않습니다.
  - 화면이 잠시 메뉴로 분류되거나 Tab 지도를 확인하기 전에 닫아도 확정한 순환로를 다시 탐색할 수 있습니다. 이전 좌표로 바로 그리지 않고 현재 미니맵 지형을 확인합니다. 던전 판정 시에는 선택과 추적을 초기화합니다.
  - `minimap_session.rs`는 정지한 미니맵이 마지막으로 위치를 확인한 지형과 계속 일치할 때 이동 추적 시간을 갱신합니다. 이동량으로만 추정한 위치에서는 갱신하지 않습니다. 이동 추적이 만료되면 현재 화면을 Tab 지형 또는 내장 지형과 국소 대조하고, 캡처 간격이 180ms 이상이면 이전 이동량과 대기 중인 보정을 버립니다. 마지막 관측 후 700ms 미만이고 남은 지형이 일치하면 이전 위치 주변을 새 화면으로 재검증합니다. 상대 이동 추적은 기본 900ms, 고유한 픽셀 이동을 확인하거나 여러 영역의 이동량과 전체 겹침 영역의 지형이 모두 일치할 때 최대 1500ms입니다.
  - 미니맵에서 2초 이내 확인한 경로를 Tab 개방 시 유지합니다. `world_from_hud`가 해당 지역만 먼저 대조하고 점수 0.70 이상과 후보 격차 0.10 이상을 요구합니다. 실패하면 전체 후보를 대조합니다. 미니맵 좌표를 Tab 화면에 그대로 투영하지 않습니다.
  - 야외 Tab 지도에서 플레이어 화살표를 찾으면 그 위치의 경로 후보를 우선합니다. 화살표가 보이지 않으면 화면에서 확인한 지역 경로(성역 전체 지도에서는 선택된 경로)를 미니맵 탐색 후보로 넘깁니다. Tab을 닫는 짧은 전환 화면에서는 후보를 유지하고, 실제 HUD 지형이 일치해야 경로를 표시합니다. 수동 선택은 자동 후보보다 우선합니다.
  - 백그라운드 스레드(`d4-auto-vision`)는 이동 중 목표 60Hz, 정지 중 약 30Hz, F8 숨김 중 최대 8Hz로 추적합니다. 150ms 간격으로 미니맵·Tab 버튼·로딩 표본을 한 번에 캡처하고 전환이 의심되면 전체 화면으로 확인합니다. 창 배치가 바뀌거나 울트라와이드 여백을 재확인할 때도 전체 화면을 읽습니다. 표시 중 좌표나 상태가 바뀌면 UI 스레드에 최신 스냅샷을 전달합니다.
  - 미니맵에서 2초 이내 확인한 경로를 Tab 개방 시 유지합니다. `world_from_hud`가 해당 지역만 먼저 대조하고 점수 0.70 이상과 후보 격차 0.10 이상을 요구합니다. 실패하면 전체 후보를 대조합니다. 미니맵 좌표를 Tab 화면에 그대로 투영하지 않습니다.
  - 야외 Tab 지도에서 플레이어 화살표를 찾으면 같은 프레임에서 성역 좌표를 계산합니다. 지도를 닫으면 `tab_terrain.rs`가 실제 Tab 지도와 미니맵의 지형을 대조합니다. 중앙 아이콘은 제외하며 서로 먼 두 위치가 비슷하면 좌표를 보류합니다. 스코보스 동·서처럼 범위가 겹치면 Tab에서 확인한 지역을 우선합니다. 수동 경로가 다른 지역에 있으면 확인된 좌표를 그 경로의 좌표계로 변환해 표시합니다. D4Guides 주변 지형과 저장된 지형 표본은 미니맵 추적에도 사용합니다.
- **`native/`:** GDI+가 지도와 마커를 메모리 비트맵에 그립니다. `UpdateLayeredWindow`로 현재 지도 영역만 갱신합니다. F8/F9는 `RegisterHotKey`로 등록하고, F9는 설치된 WebView2에서 브라우저와 공유하는 `ToolbarView`와 종료 확인창을 표시합니다. 런타임을 사용할 수 없으면 `native/panel_fallback.rs`가 메뉴를 직접 그립니다. `pnpm build:panel`은 내장 React 메뉴를 갱신합니다. 표시 설정은 앱 로컬 데이터의 `display.json`, 데스크톱 미리보기는 EXE에 내장된 WebP 18장을 사용합니다.

### 3.3 별도 브라우저 미리보기 (`src/`)
- **`types/route.ts`:** 데이터셋, 경로 프리셋, `AutoConfig`, `AutoVisionEvent` 등 전체 타입 정의.
- **`store/useOverlayStore.ts`:**
  - 경로는 내장 JSON만 사용합니다. 기본 상태는 게임 창 자동 연결, 자동 정합, 클릭 투과입니다.
  - 자동 순환로 선택은 Rust 워커가 담당합니다. Tab 플레이어 좌표에 겹친 후보는 HUD 지형으로 확인하고, 프론트엔드는 워커가 보낸 고정 경로와 수동 선택을 반영합니다.
- **`components/WorldMapOverlay.tsx`:**
  - 전체 지도(`Tab`) 및 `성역 전체(방문점 364곳)` 벡터 오버레이 렌더링.
  - Tab 지도에는 방향 화살촉 없이 금색 순환로와 고정 크기 방문점, 파란 순간이동진, 청록색 경로 밖 후보를 표시합니다. 미니맵의 복귀 화살표는 유지합니다.
  - 디아블로4 미실행 시에는 자동으로 깨끗한 지형 배경을 함께 보여주고, 디아블로4 실행 감지 시 배경을 투명하게 전환.
- **`components/MinimapOverlay.tsx`:**
  - 미니맵의 중앙 정사각형 지형으로 고정 순환로 내 플레이어 좌표를 추적합니다. 자동 모드는 Tab 지도와 독립적으로 미니맵에서도 순환로를 선택합니다. 플레이 중에는 선택을 유지하고, 현재 위치 주변에 경로선이 있으면 게임 미니맵에 투영합니다. 정합 실패 시 지형 조각의 프레임 간 이동량으로 최대 900ms까지 보완하고, 이동량도 불확실하면 마지막 위치를 최대 150ms 유지합니다. 경로가 미니맵 밖이면 가장 가까운 경로 방향을 화살표로 표시합니다.
- **`components/ControlToolbar.tsx` & `App.tsx`:**
  - 글로벌 단축키 연동: **`F8`**(표시/숨김), **`F9`**(잠금 클릭투과 ↔ 표시 설정 토글).

---

## 4. 디렉터리 구조

```text
./
├── AGENTS.md                        # 에이전트 핸드오프 문서 (본 파일)
├── README.md                        # 사용자용 안내서
├── start-dev.ps1                    # Rust 네이티브 앱 개발 실행
├── build-release.ps1                # Windows x64 단독 EXE 빌드
├── package.json
├── public/
│   └── maps/                        # D4Guides 지도 미리보기 AVIF 18종
├── src/
│   ├── App.tsx                      # 브라우저 미리보기
│   ├── main.tsx
│   ├── index.css
│   ├── types/route.ts               # 공통 TypeScript 인터페이스
│   ├── data/sanctuaryHellworms.json # 364곳 경로 방문점 + 17개 순환로 정밀 좌표 데이터
│   ├── store/useOverlayStore.ts     # 내장 경로, 지도 고정 상태 및 표시 설정
│   └── components/
│       ├── WorldMapOverlay.tsx      # 전체 지도 & 성역 순환로 SVG 오버레이
│       ├── MinimapOverlay.tsx       # 우상단 미니맵 클리핑 오버레이
│       └── ControlToolbar.tsx       # 상단 상태 및 표시 설정
└── src-tauri/
    ├── Cargo.toml                   # opt-level = 2 적용, windows 0.58 포함
    ├── app.manifest                 # 사용자 권한, PerMonitorV2 DPI
    ├── build.rs                     # 자원 압축·WebP 내장, 실행 파일 리소스
    ├── resources/
    │   └── terrain_masks.bin        # D4Guides 길 대비 18종 바이너리 템플릿 (헤더 바이트: 4D 54 34 44)
    └── src/
        ├── lib.rs                   # 공유 인식 엔진과 데이터 경로
        ├── main.rs
        ├── overlay.rs               # Win32 창 탐색, 클릭 투과, 캡처 자가 제외
        ├── vision.rs                # BitBlt 캡처, 화면 상태 분류, 미니맵 영역 계산
        ├── automatch.rs             # 멀티스케일 가중 ZNCC 전체지도/미니맵 정합 엔진
        ├── ocr.rs                   # Windows.Media.Ocr 한국어 지역명 인식
        ├── worker.rs                # 백그라운드 자동 추적 및 UI 스냅샷
        └── native/                  # Win32 메시지 루프, 설정 창, 지도 투영 및 렌더러
```

---

## 5. 참고 규약 및 향후 작업 가이드 (Next Steps)

### `terrain_masks.bin` 바이너리 구조
`automatch.rs`가 읽는 바이너리 포맷은 리틀 엔디안 기준 다음과 같습니다:
- Header: `[u32 magic = 0x4434544D][u32 entry_count]`
- 현재 파일의 첫 8바이트는 `4D 54 34 44 12 00 00 00`입니다. 앞 4바이트는 ASCII `MT4D`이고, 뒤 4바이트는 항목 수 18입니다. 재생성 시 매직 정수를 리틀 엔디안으로 기록합니다.
- Entry 반복: `[u16 id_len][utf8 id_bytes][u16 width][u16 height][f32 aspect_ratio][u8 * (width * height) walkable_density]`

### 변경 작업별 진입점

| 수정 대상 | 먼저 볼 파일과 함께 갱신할 항목 |
| --- | --- |
| 경로와 방문점 | [경로 JSON](src/data/sanctuaryHellworms.json)에서 ID, 순번, 경로선, 지역 범위, 순간이동진을 대조한다. 지역 범위가 바뀌면 기존 미니맵 캐시가 다른 좌표를 가리키는지도 확인한다. |
| 지도 자산 | [생성기](tools/build_d4guides_terrain.py)가 고정된 타일 버전과 순간이동진 좌표를 검사한다. AVIF 미리보기, EXE용 WebP, 지형 마스크, 명암·미니맵 주변 지형을 같은 데이터로 생성한다. |
| F9와 트레이 | [공유 React 메뉴](src/components/ToolbarView.tsx), [WebView2 패널](src-tauri/src/native/panel.rs), [자체 그리기 메뉴](src-tauri/src/native/panel_fallback.rs), [트레이](src-tauri/src/native/tray.rs)를 확인한다. |
| EXE 패키징 | [Rust 빌드 스크립트](src-tauri/build.rs)가 경로·지형을 압축하고 ID별 미리보기, 아이콘, Windows 매니페스트를 연결한다. [릴리스 스크립트](build-release.ps1)가 x64 배포 파일을 만든다. |

### 지도 변경 후 검증

지도 자산을 재생성할 때는 AVIF 인코딩을 지원하는 Pillow와 NumPy가 있는 Python 환경에서 `python tools/build_d4guides_terrain.py`를 실행한다. 생성기는 D4Guides 메타데이터와 타일을 조회하며 로컬 타일 캐시를 재사용한다. 기본 EXE 빌드에는 저장소에 포함된 자산을 사용한다.

경로를 수정한 뒤에는 원문의 방문 순서와 급회전 구간을 먼저 대조한다. 그다음 전체 지도·지역 지도에서 같은 점이 맞는지, Tab 줌과 던전 전환에서 표시가 올바른지, 미니맵에서 경로를 다시 찾는지 확인한다. 자동 테스트는 저장된 지도와 생성한 프레임으로 이를 검증한다. 실제 게임에서는 UI 배율, 해상도, 창 가림이 별도로 영향을 줄 수 있다. [지도 인식 통합 테스트](src-tauri/tests/map_views.rs) · [네이티브 표시 테스트](src-tauri/src/native/map/tests.rs)

### 이어서 진행할 만한 고도화 작업 후보
1. **실제 인게임 해상도·그래픽 환경별 정합 정밀 튜닝:**
   - 21:9 울트라와이드, HDR 활성화, 밝기 설정 차이에 따라 `src-tauri/src/vision.rs`의 `classify_from_image` 지도 탭 색상 기준 및 `compute_d4_minimap_rect` 여백 상수, `automatch.rs`의 `WORLD_ACCEPT(0.42)` 수치를 실측 스크린샷 기준으로 미세 보정할 수 있습니다.
   - 인게임 미니맵 영역이 해상도/UI 스케일 설정에 따라 미세하게 다를 경우 `AutoConfig.minimap_rect`를 UI에서 드래그로 미세 보정하는 가이드를 추가할 수 있습니다.
2. **지옥물결(Helltide) 타이머 & 수수께끼 상자 오버레이 확장:**
   - 월드보스 알림은 `src-tauri/src/native/boss.rs`에서 [D4Guides 공개 일정](https://d4guides.gg/ko/world-bosses)의 UTC 기준 시각과 210분 주기로 계산한다. 시즌 변경 시 기준 시각과 주기를 다시 확인한다. 게임이 추적 가능한 동안 5~1분 전 매분 4초간 표시한다. F9 메뉴의 남은 시간은 알림 사용 여부와 무관하게 같은 시각 기준으로 열려 있는 동안 매초 갱신한다. F9의 월드보스 알림은 기본으로 켜진다. `display.json`의 `hide_boss`가 true면 숨긴다. `DIA4_BANNER_PREVIEW`를 기존 폴더 경로로 지정하고 `cargo test --manifest-path src-tauri/Cargo.toml --bin dia4-overlay banner_renders`를 실행하면 5분 전과 1분 전 미리보기가 생성된다.
   - 지옥물결 남은 시간과 수수께끼의 고통받는 궤짝 위치를 추가할 수 있습니다.
3. **경로 진행도 시각화 개선:**
   - 이미 방문한 지옥벌레 포인트를 반투명 처리하거나 리스폰 내부 쿨타임 표시 기능을 추가할 수 있습니다.

## 6. 배포와 문제 확인

배포 산출물은 `release\dia4-overlay.exe`다. v0.1.0에서는 이 파일 한 개를 GitHub Release에 첨부했다. 다음 버전도 같은 첨부 파일명을 쓰면 README의 최신 버전 링크가 이어진다. 게시 후 README 링크로 받은 파일과 로컬 산출물의 SHA-256을 비교하면 업로드 결과를 확인할 수 있다. 빌드 결과, 의존성, 로컬 타일 캐시, 인증 정보는 Git에서 제외하고 빌드 입력인 내장 자산과 잠금 파일은 추적한다. [릴리스 기록](https://github.com/sangkyu86/dia4-hellworm-navi/releases) · [제외 규칙](.gitignore)

| 증상 | 확인할 내용 |
| --- | --- |
| 야외에서 경로가 보이지 않음 | F8 표시 상태와 게임 창 포커스를 확인하고, 다른 창이 지도를 가리지 않은 상태에서 야외 Tab 지도를 연다. |
| 던전을 나온 뒤 미니맵에 경로가 없음 | 야외 Tab 지도에서 플레이어 위치와 순환로를 확인한 뒤 지도를 닫는다. |
| React 메뉴 수정이 EXE에 반영되지 않음 | `pnpm build`로 `src-tauri/resources/settings.html.gz`를 다시 만든 뒤 EXE를 빌드한다. WebView2가 없는 PC에서 보이는 화면은 자체 그리기 메뉴에서 확인한다. |
