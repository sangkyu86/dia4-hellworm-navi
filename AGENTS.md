# AGENTS.md — Diablo IV 지옥벌레 파밍 경로 오버레이 (`dia4-tools`)

이 문서는 다른 AI 에이전트나 개발자가 현재 프로젝트를 즉시 파악하고 이어서 작업할 수 있도록 작성된 핸드오프 가이드입니다.

---

## 1. 프로젝트 목적 및 절대 안전 원칙 (Zero-Intrusion Guardrails)

디아블로4 실행 창 위에 **지옥벌레 파밍 순환로 17개와 경로 위 방문점 364곳**를 표시하는 외부 투명 오버레이 애플리케이션입니다.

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
1. Windows EXE는 Rust x64 MSVC 도구 체인과 Windows SDK로 빌드합니다. 브라우저 미리보기나 내장 React 메뉴를 변경할 때 Node v24.13.1과 pnpm을 사용합니다.
2. **Rust Dev 최적화:** 실시간 멀티스케일 ZNCC 지형 매칭 연산 속도를 위해 `src-tauri/Cargo.toml`에 `[profile.dev] opt-level = 2`가 설정되어 있습니다. 제거하지 마세요.

### 주요 명령어
```powershell
# 개발 모드 실행 (투명 오버레이 실행)
.\start-dev.ps1

# 프론트엔드 단독 타입 체크 및 번들 빌드
fnm use 24.13.1  # fnm이 설정된 셸에서 실행
node -v          # v24.13.1 확인
pnpm build

# Rust 백엔드 컴파일 검증
cargo check --manifest-path src-tauri/Cargo.toml

# Windows x64 무설치 배포 파일 빌드 (release/dia4-overlay.exe)
.\build-release.ps1
```

---

## 3. 완료된 작업 내역 요약

### 3.1 D4Guides 지형과 인벤 순환로
- 지도와 순간이동진은 [D4Guides](https://d4guides.gg/ko/world-map), 순환로와 방문점은 [인벤 게시글](https://www.inven.co.kr/board/diablo4/6023/11499)에서 가져옵니다.
- **`src/data/sanctuaryHellworms.json` 생성 완료:**
  - **순환로 방문점 364곳**. 전체 지도와 지역 지도가 동일한 `routePoints`를 사용합니다.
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

### 3.2 Rust 백엔드 (`src-tauri/src/`)
- **`overlay.rs`:**
  - `Diablo IV Main Window Class` 및 창 제목(`Diablo IV` / `디아블로 IV`) 탐색, 클라이언트 영역 스크린 좌표 계산(`GetClientRect` + `ClientToScreen`), 포그라운드 포커스 감지.
  - `apply_overlay_flags`: `WDA_EXCLUDEFROMCAPTURE` 설정 및 클릭 투과(`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) 제어.
- **`vision.rs`:**
  - `screen_capture.rs`의 `capture_screen_roi`는 스레드별 GDI DIB 하나를 전체 화면·미니맵 ROI에 재사용합니다. `BitBlt`와 `GdiFlush` 후 요청 영역만 RGBA로 복사합니다.
  - `classify_from_image`: 하단 체력 구슬(붉은 픽셀 비율)과 화면 중앙 색채 통계를 이용해 현재 화면을 `"world_map"`(전체 지도 `Tab`), `"in_game"`(인게임 플레이), `"other"`(로딩/메뉴)로 판별.
  - `compute_d4_minimap_rect`: 창 높이 비례 방식으로 16:9 / 16:10 / 21:9 해상도 공통 우상단 미니맵 정규화 영역 계산.
- **`automatch.rs` (무설정 자동 지형 정합 엔진):**
  - UI 요소·아이콘·텍스트 픽셀에 가중치 `0`을 부여하고 국소 박스 평균을 차감(`high_pass`)하여 지옥물결 붉은 색조나 밝기 편차에 영향받지 않도록 정규화.
  - **표시와 정합 범위:** 성역 전체 보기에는 각 순환로의 `routePoints` 364곳을 표시합니다. Tab 전체 지도 정합은 17개 순환로와 `sanctuary-overview`를 함께 검색합니다. 성역 템플릿이 일치하면 `boundsInSanctuary`로 선택한 순환로의 표시 영역을 계산합니다. 플레이 화면에서는 Tab에서 고정한 순환로만 미니맵 위치 추적 대상으로 사용합니다.
  - **전체 지도(`Tab` 또는 사용자 지정 키) 정합:** Coarse(최소 `48px` 폭, 15단계 로그 스케일) → Fine(최소 `128px` 폭 정밀 보정) 및 이후 프레임별 경량 추적(`track_world`)으로 지도 확대/축소(Zoom) 및 드래그 이동(Pan) 실시간 반영.
  - 2:1보다 넓은 화면에서는 중앙 지도부터 검색하고 일치 영역을 창 좌표로 환산합니다.
  - 전체 지도와 미니맵은 D4Guides 길 대비와 명암(`resources/d4guides_luma.bin`)으로 정합합니다. `tools/build_d4guides_terrain.py`가 같은 타일 버전과 지역 범위로 표시·인식 자산을 모두 생성하며, 지역 안에 들어오는 순간이동진의 좌표를 원본과 대조합니다.
- **`ocr.rs`:**
  - Tab 지형 후보가 경합할 때 지역명 영역을 읽습니다. OCR로 하나의 순환로를 특정하고 지형도 그 후보를 지지할 때 선택합니다. 던전 층 목록 검사는 독립적으로 수행합니다.
- **`world_session.rs`**는 전체 탐색을 별도 스레드에서 실행하고 현재 화면의 지형으로 결과를 재검증합니다. 지도를 닫거나 던전을 확인하거나 창이 변경되면 대기 중인 결과를 폐기합니다. 재개방 시에는 10초 이내의 일치 지형을 다시 검증합니다.
- **`worker.rs`:**
  - 백그라운드 스레드(`d4-auto-vision`)는 이동 중 목표 60Hz, 정지 중 약 30Hz, F8 숨김 중 최대 8Hz로 추적합니다. 150ms 간격으로 미니맵·Tab 버튼·로딩 표본을 한 번에 캡처하고 전환이 의심되면 전체 화면으로 확인합니다. 창 배치가 바뀌거나 울트라와이드 여백을 재확인할 때도 전체 화면을 읽습니다. 표시 중 좌표나 상태가 바뀌면 UI 스레드에 최신 스냅샷을 전달합니다.
  - 야외 Tab 지도에서 고유한 플레이어 화살표를 찾으면 동일 프레임의 지형 정합으로 성역 좌표를 계산합니다. 지도를 닫으면 고정 순환로 주변부터 확인하고, 점수가 비슷한 미니맵 위치는 다음 프레임의 이동량과 대조합니다. 경로 가장자리 정합은 D4Guides 주변 지형(`resources/d4guides_minimap_context.png`)을 사용합니다.
- **`native/`:** GDI+가 지도와 마커를 메모리 비트맵에 그립니다. `UpdateLayeredWindow`로 현재 지도 영역만 갱신합니다. F8/F9는 `RegisterHotKey`로 등록하고, F9는 설치된 WebView2에서 브라우저와 공유하는 `ToolbarView`와 종료 확인창을 표시합니다. 런타임을 사용할 수 없으면 `native/panel_fallback.rs`가 메뉴를 직접 그립니다. `pnpm build:panel`은 내장 React 메뉴를 갱신합니다. 표시 설정은 앱 로컬 데이터의 `display.json`, 데스크톱 미리보기는 EXE에 내장된 WebP 18장을 사용합니다.

### 3.3 별도 브라우저 미리보기 (`src/`)
- **`types/route.ts`:** 데이터셋, 경로 프리셋, `AutoConfig`, `AutoVisionEvent` 등 전체 타입 정의.
- **`store/useOverlayStore.ts`:**
  - 경로는 내장 JSON만 사용합니다. 기본 상태는 게임 창 자동 연결, 자동 정합, 클릭 투과입니다.
  - 자동 순환로 선택은 Rust 워커가 담당합니다. Tab 플레이어 좌표에 겹친 후보는 HUD 지형으로 확인하고, 프론트엔드는 워커가 보낸 고정 경로와 수동 선택을 반영합니다.
- **`components/WorldMapOverlay.tsx`:**
  - 전체 지도(`Tab`) 및 `성역 전체(방문점 364곳)` 벡터 오버레이 렌더링.
  - 이중 테두리 황금색 순환 경로선, 일정 간격 자동 회전 화살촉(`>`), 화면 픽셀 단위의 고정 크기 방문점, 순간이동진 다이아몬드 표시.
  - 디아블로4 미실행 시에는 자동으로 깨끗한 지형 배경을 함께 보여주고, 디아블로4 실행 감지 시 배경을 투명하게 전환.
- **`components/MinimapOverlay.tsx`:**
  - 미니맵의 중앙 정사각형 지형으로 고정 순환로 내 플레이어 좌표를 추적합니다. Tab 지도에서만 순환로를 선택합니다. 플레이 중에는 선택을 유지하고, 현재 위치 주변에 경로선이 있으면 게임 미니맵에 투영합니다. 정합 실패 시 지형 조각의 프레임 간 이동량으로 최대 900ms까지 보완하고, 이동량도 불확실하면 마지막 위치를 최대 150ms 유지합니다. 경로가 미니맵 밖이면 가장 가까운 경로 방향을 화살표로 표시합니다.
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

### 이어서 진행할 만한 고도화 작업 후보
1. **실제 인게임 해상도·그래픽 환경별 정합 정밀 튜닝:**
   - 21:9 울트라와이드, HDR 활성화, 밝기 설정 차이에 따라 `src-tauri/src/vision.rs`의 `classify_from_image` 지도 탭 색상 기준 및 `compute_d4_minimap_rect` 여백 상수, `automatch.rs`의 `WORLD_ACCEPT(0.42)` 수치를 실측 스크린샷 기준으로 미세 보정할 수 있습니다.
   - 인게임 미니맵 영역이 해상도/UI 스케일 설정에 따라 미세하게 다를 경우 `AutoConfig.minimap_rect`를 UI에서 드래그로 미세 보정하는 가이드를 추가할 수 있습니다.
2. **지옥물결(Helltide) 타이머 & 수수께끼 상자 오버레이 확장:**
   - 초기 기획에서 논의된 지옥물결 남은 시간 / 월드 보스 타이머 위젯 및 수수께끼의 고통받는 궤짝 위치를 레이어로 추가할 수 있습니다.
3. **경로 진행도 시각화 개선:**
   - 이미 방문한 지옥벌레 포인트를 반투명 처리하거나 리스폰 내부 쿨타임 표시 기능을 추가할 수 있습니다.
