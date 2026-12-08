# dia4-hellworm-navi 개발·배포 인수인계

디아블로 IV의 야외 Tab 지도와 미니맵에 지옥벌레 파밍 순환로를 표시하는 Windows x64 오버레이다. 제작자는 **sangkyu86**이다. 이 문서는 v0.1.0의 데이터, 화면 인식, 소스 구조와 배포 방법을 다룬다. 처음 실행하는 사용자는 설치·조작 안내를, 저장소를 수정하는 개발자는 작업 규약을 함께 참고한다. [사용자 안내](README.md) · [저장소 작업 규약](AGENTS.md)

## 실행과 조작

Windows 10 x64 버전 2004 이상 또는 Windows 11 x64에서 `dia4-overlay.exe`를 실행한다. 게임은 창 모드 또는 테두리 없는 전체 화면으로 열고 야외에서 Tab 지도를 열어 현재 위치를 맞춘다. 게임을 실행하기 전에는 경로 미리보기를 사용할 수 있다. [무설치 단일 EXE 다운로드](https://github.com/sangkyu86/dia4-hellworm-navi/releases/latest/download/dia4-overlay.exe)

| 조작 | 결과 |
| --- | --- |
| Tab 지도 열기 | 지형과 플레이어 위치를 찾아 순환로를 표시한다. 확대·축소와 드래그에 경로선이 따라가고 방문점 원은 화면에서 같은 크기를 유지한다. |
| Tab 지도 닫기 | 야외에서 고정한 경로를 미니맵에 투영한다. 경로가 화면 밖에 있으면 복귀 방향을 화살표로 표시한다. |
| F8 / F9 | F8은 오버레이 표시·숨김, F9는 설정 열기·닫기다. |
| 트레이 아이콘 | 좌클릭으로 설정을 연다. 우클릭 메뉴에서 표시·숨김, 설정, 종료를 선택한다. 종료 시 확인창이 열린다. |

F9 메뉴는 설치된 WebView2로 내장 React 화면을 연다. WebView2를 사용할 수 없는 PC에서는 같은 EXE가 메뉴를 직접 그린다. 표시 설정은 `%LOCALAPPDATA%\com.dia4tools.hellworm\display.json`에 저장한다.

## 지도와 순환로

배경과 인식용 지형은 D4Guides 성역 지도를 사용한다. 경로선과 방문 순서는 2026년 12월 7일 인벤 개정본을 따른다. **7개 지역, 순환로 17개, 경로 위 방문점 364곳**이다. 방문점은 지옥벌레가 출현할 수 있는 위치다. [D4Guides 지도](https://d4guides.gg/ko/world-map) · [인벤 개정본](https://www.inven.co.kr/board/diablo4/6023/11499) · [내장 경로 데이터](src/data/sanctuaryHellworms.json)

| 경로 ID | 지역 · 순환로 | 순간이동진 | 방문점 |
| --- | --- | --- | ---: |
| kehjistan-north-desert | 케지스탄 · 북부 사막 | 황실 도서관 | 21 |
| nahantu-kurast | 나한투 · 쿠라스트 부두 | 쿠라스트 부두 | 21 |
| nahantu-samuk | 나한투 · 사무크 | 사무크 | 24 |
| scosglen-marowen | 스코스글렌 · 마로웬 | 마로웬 | 23 |
| scosglen-forest | 스코스글렌 · 숲 | 파로브루 | 23 |
| skovos-west | 스코보스 · 서쪽 | 멍텅구리의 채석장 | 22 |
| skovos-east | 스코보스 · 동쪽 | 티리엘의 야영지 | 20 |
| dry-steppes-jirandai | 메마른 평원 · 남부 | 지란다이 | 28 |
| fractured-peaks-ne | 조각난 봉우리 · 북동부 | 키요바샤드 | 26 |
| fractured-peaks-nw | 조각난 봉우리 · 북서부 | 메네스타드 | 23 |
| hawezar-wejinani | 하웨자르 · 웨지나니 | 웨지나니 | 27 |
| hawezar-marsh | 하웨자르 · 습지 | 라카트 성채의 폐허: 내부 안뜰 | 21 |
| kehjistan-geakul | 케지스탄 · 남부 | 게아 쿨 | 21 |
| kehjistan-coast | 케지스탄 · 해안 | 강철늑대단 야영지 | 23 |
| dry-steppes-north | 메마른 평원 · 북부 | 운명의 은신처 | 21 |
| dry-steppes-fields-of-hatred | 메마른 평원 · 증오의 전장 | 알주다 | 11 |
| kehjistan-fields-of-hatred | 케지스탄 · 증오의 전장 | 덴샤르 | 9 |

`pathVertices`는 굽은 길까지 표현하는 선의 꼭짓점이고, `routePoints`는 화면에 점으로 표시하는 방문 위치다. 현재 경로는 모두 시계 방향으로 닫힌다. 지역 지도 좌표 `(u, v)`는 0~1 범위다. `boundsInSanctuary`가 `(x, y, width, height)`이면 성역 좌표는 `(x + u × width, y + v × height)`다. 같은 방식으로 `boundsInD4Guides`를 적용하면 타일 좌표를 얻는다. `waypointPos`는 순간이동진이 해당 지역 지도 안에 있을 때만 들어간다.

## 인식과 표시 흐름

1. **게임 창 찾기와 캡처** — Win32로 게임 창의 클라이언트 영역과 포커스를 확인한다. GDI 캡처 버퍼를 재사용하며, 이동 중에는 주로 우상단 미니맵 영역을 읽는다. HUD 전환 표본을 약 150ms마다 확인하고 전환이 의심되면 전체 화면을 판독한다. [창 탐색](src-tauri/src/overlay.rs) · [화면 캡처](src-tauri/src/screen_capture.rs) · [화면 분류](src-tauri/src/vision.rs)
2. **야외 Tab 지도** — 지형 명암과 길 패턴을 여러 배율에서 비교해 성역 전체 또는 지역 지도를 찾는다. 비슷한 후보는 지역명 OCR과 지형을 함께 확인한다. 줌·드래그 중에는 앞 프레임의 위치에서 추적한다. 일시적으로 지형을 놓치면 마지막 위치를 최대 250ms 동안 표시하면서 재탐색한다. 그 위치는 플레이어 좌표 확정에 사용하지 않는다. [지형 정합](src-tauri/src/automatch.rs) · [Tab 추적](src-tauri/src/world_session.rs) · [지역명 OCR](src-tauri/src/ocr.rs)
3. **미니맵** — Tab에서 확인한 플레이어 좌표 주변 경로를 후보로 삼고, 겹치는 후보는 HUD 지형으로 구분한다. 지형 정합이 끊기면 프레임 간 이동량으로 최대 900ms 보완한다. 이동량까지 불확실하면 마지막 위치의 표시 유예는 최대 150ms다. 이전에 확인한 지형 표본은 앱 로컬 데이터의 버전별 캐시에 저장한다. [미니맵 추적](src-tauri/src/minimap_session.rs) · [지형 표본 캐시](src-tauri/src/minimap_landmarks.rs)
4. **던전과 화면 전환** — 던전 Tab 지도의 층 목록에서 ‘세계 지도’가 감지되면 경로를 숨기고 이전 위치 후보를 비운다. 야외 지형이 다시 확인되면 표시를 재개한다. 워커는 이동·정지·숨김 상태에 따라 처리 주기를 조절해 UI 스레드로 최신 상태를 전달한다. [상태 전환과 작업 주기](src-tauri/src/worker.rs)
5. **렌더링과 설정** — 네이티브 앱은 GDI+로 지도와 마커를 그린 뒤 투명 최상위 창을 갱신한다. 브라우저 미리보기는 React·TypeScript·Zustand를 사용한다. 배포판의 렌더링을 바꿀 때는 네이티브 구현을, 미리보기에도 같은 변경이 필요하면 React 구현을 함께 확인한다. [네이티브 지도](src-tauri/src/native/map.rs) · [React 전체 지도](src/components/WorldMapOverlay.tsx) · [React 미니맵](src/components/MinimapOverlay.tsx)

**게임과의 격리 원칙.** 인식에는 운영체제의 창 정보와 데스크톱 화면만 사용한다. 게임 프로세스 메모리 읽기·쓰기, DLL 주입, DirectX 후킹, 패킷 스니핑, 게임에 대한 키보드·마우스 입력 자동화는 금지한다. 오버레이는 클릭을 통과시키고 Windows에 자체 창의 캡처 제외를 요청한다. 다른 창이 게임을 가리면 그 창이 캡처될 수 있다.

## 변경 작업별 진입점

| 수정 대상 | 먼저 볼 파일과 함께 갱신할 항목 |
| --- | --- |
| 경로와 방문점 | [경로 JSON](src/data/sanctuaryHellworms.json)에서 ID, 순번, 경로선, 지역 범위, 순간이동진을 대조한다. 지역 범위가 바뀌면 기존 미니맵 캐시가 다른 좌표를 가리키는지도 확인한다. |
| 지도 자산 | [생성기](tools/build_d4guides_terrain.py)가 고정된 타일 버전과 순간이동진 좌표를 검사한다. AVIF 미리보기, EXE용 WebP, 지형 마스크, 명암·미니맵 주변 지형을 같은 데이터로 생성한다. |
| F9와 트레이 | [공유 React 메뉴](src/components/ToolbarView.tsx), [WebView2 패널](src-tauri/src/native/panel.rs), [자체 그리기 메뉴](src-tauri/src/native/panel_fallback.rs), [트레이](src-tauri/src/native/tray.rs)를 확인한다. |
| EXE 패키징 | [Rust 빌드 스크립트](src-tauri/build.rs)가 경로·지형을 압축하고 ID별 미리보기, 아이콘, Windows 매니페스트를 연결한다. [릴리스 스크립트](build-release.ps1)가 x64 배포 파일을 만든다. |

## 개발과 검증

저장소 루트에서 PowerShell을 사용한다. Windows 네이티브 빌드에는 Rust stable x64 MSVC, Visual Studio Build Tools의 C++ 데스크톱 개발 도구, Windows SDK가 필요하다. 개발 프로필의 `opt-level = 2`는 실시간 지형 탐색에 쓰인다. 릴리스는 x64 MSVC CRT를 정적으로 연결한다. [Rust 설정](src-tauri/Cargo.toml) · [대상별 컴파일 옵션](.cargo/config.toml)

```powershell
# 개발 실행
.\start-dev.ps1

# 인식·상태 전환·네이티브 렌더링 테스트
cargo test --locked --manifest-path src-tauri/Cargo.toml

# Windows 단일 EXE 생성
.\build-release.ps1
```

React 미리보기와 F9 메뉴 개발에는 Node.js 24.13.1과 pnpm 9를 사용한다. `pnpm dev`로 미리보기를 열 수 있다. 메뉴 수정 후에는 아래 순서로 내장 HTML과 EXE를 갱신한다.

```powershell
pnpm install --frozen-lockfile
pnpm build
.\build-release.ps1
```

지도 자산을 재생성할 때는 AVIF 인코딩을 지원하는 Pillow와 NumPy가 있는 Python 환경에서 `python tools/build_d4guides_terrain.py`를 실행한다. 생성기는 D4Guides 메타데이터와 타일을 조회하며 로컬 타일 캐시를 재사용한다. 기본 EXE 빌드에는 저장소에 포함된 자산을 사용한다.

경로를 수정한 뒤에는 원문의 방문 순서와 급회전 구간을 먼저 대조한다. 그다음 전체 지도·지역 지도에서 같은 점이 맞는지, Tab 줌과 던전 전환에서 표시가 올바른지, 미니맵에서 경로를 다시 찾는지 확인한다. 자동 테스트는 저장된 지도와 생성한 프레임으로 이를 검증한다. 실제 게임에서는 UI 배율, 해상도, 창 가림이 별도로 영향을 줄 수 있다. [지도 인식 통합 테스트](src-tauri/tests/map_views.rs) · [네이티브 표시 테스트](src-tauri/src/native/map/tests.rs)

## 배포와 문제 확인

배포 산출물은 `release\dia4-overlay.exe`다. v0.1.0에서는 이 파일 한 개를 GitHub Release에 첨부했다. 다음 버전도 같은 첨부 파일명을 쓰면 README의 최신 버전 링크가 이어진다. 게시 후 README 링크로 받은 파일과 로컬 산출물의 SHA-256을 비교하면 업로드 결과를 확인할 수 있다. 빌드 결과, 의존성, 로컬 타일 캐시, 인증 정보는 Git에서 제외하고 빌드 입력인 내장 자산과 잠금 파일은 추적한다. [릴리스 기록](https://github.com/sangkyu86/dia4-hellworm-navi/releases) · [제외 규칙](.gitignore)

| 증상 | 확인할 내용 |
| --- | --- |
| 야외에서 경로가 보이지 않음 | F8 표시 상태와 게임 창 포커스를 확인하고, 다른 창이 지도를 가리지 않은 상태에서 야외 Tab 지도를 연다. |
| 던전을 나온 뒤 미니맵에 경로가 없음 | 야외 Tab 지도에서 플레이어 위치와 순환로를 확인한 뒤 지도를 닫는다. |
| React 메뉴 수정이 EXE에 반영되지 않음 | `pnpm build`로 `src-tauri/resources/settings.html.gz`를 다시 만든 뒤 EXE를 빌드한다. WebView2가 없는 PC에서 보이는 화면은 자체 그리기 메뉴에서 확인한다. |
