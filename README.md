# 디아블로 IV 지옥벌레 경로 오버레이

![지옥벌레 픽셀 아이콘](src-tauri/icons/32x32.png)

디아블로 IV의 Tab 지도와 미니맵에 지옥벌레 파밍 순환로를 겹쳐 보여주는 Windows용 오버레이입니다. 성역 7개 지역의 순환로 17개와 방문점 364곳을 담았습니다. Windows가 캡처한 화면에서 지형을 찾아 경로를 맞추며, 게임 창 위에 마우스 클릭이 통과하는 레이어를 그립니다.

**[Windows x64 무설치 EXE 다운로드](https://github.com/sangkyu86/dia4-hellworm-navi/releases/latest/download/dia4-overlay.exe)**

## 실행과 조작

1. Windows 10 x64 버전 2004 이상 또는 Windows 11 x64에서 `dia4-overlay.exe`를 실행합니다. 배포 파일은 약 4.6MB의 무설치 단일 EXE입니다.
2. 디아블로 IV를 창 모드 또는 테두리 없는 전체 화면으로 실행하고 야외에서 Tab 지도를 엽니다. 위치가 확인되면 노란 순환로와 방문점이 표시됩니다. 지도를 확대해도 방문점의 원 크기는 일정합니다.
3. Tab 지도를 닫고 이동하면 미니맵에 같은 순환로가 표시됩니다. 경로가 미니맵 밖에 있으면 화살표가 복귀 방향을 가리킵니다. 던전의 층 목록에서 **세계 지도**가 감지되면 경로가 숨겨지고, 야외 Tab 지도를 다시 확인하면 표시를 재개합니다.

| 조작 | 기능 |
| --- | --- |
| F8 | 오버레이 표시·숨김 |
| F9 | 표시 설정 열기·닫기 |
| 트레이 아이콘 좌클릭 | 표시 설정 열기 |
| 트레이 아이콘 우클릭 | 오버레이 표시·숨김, 설정, 프로그램 종료. 종료를 선택하면 한 번 더 확인합니다. |

게임을 찾지 못하면 일반 창 상단에 설정이 표시되고 그 아래를 지도가 채웁니다. 제목 표시줄로 창을 옮기거나 최소화하고, 창 가장자리를 드래그해 지도 비율에 맞춰 크기를 바꿀 수 있습니다. **F9**로 상단 설정을 접거나 펼칩니다. 게임을 실행하면 자동으로 오버레이로 바뀌며, 게임을 최소화하면 오버레이도 숨겨집니다.

Tab 지도와 일반 창의 **작은 청록색 점**은 표시 중인 순환로에 속하지 않는 지옥벌레 출현 후보입니다. 성역 전체 보기에서는 17개 순환로에 포함되지 않은 후보만 청록색으로 표시합니다. 실제 활성화 여부는 게임에서 확인하세요. 미니맵에는 선택한 순환로와 복귀 안내만 표시합니다.

WebView2가 설치되어 있으면 React 설정 메뉴가 열리고, WebView2가 없는 PC에서는 EXE에 내장된 설정 메뉴가 바로 열립니다. 표시 설정은 `%LOCALAPPDATA%\com.dia4tools.hellworm\display.json`에 저장됩니다.

**F9 → 경로 외 지옥벌레 표시**를 끄면 Tab 지도와 일반 창에서 청록색 점만 숨깁니다. 현재 순환로와 성역 전체 보기 모두에 적용되며 미니맵은 그대로 유지됩니다. 기본값은 켜짐이며 다음 실행에도 선택이 유지됩니다.

## 저사양 PC와 화면 녹화

RAM이 8GB 이하이거나 논리 프로세서가 4개 이하인 PC, AVX2를 지원하지 않는 PC에서는 경량 모드로 시작합니다. 사용 가능한 메모리가 부족해져도 경량 모드로 전환하며 프로그램을 다시 실행할 때까지 유지합니다. 이 모드에서는 F9에 내장 메뉴를 사용하고, 미니맵 추적은 이동 중 약 30Hz, 정지 중 약 15Hz를 목표로 합니다. 게임의 FPS 설정은 변경하지 않습니다.

Windows에서 오버레이 캡처 제외 요청을 거부해도 프로그램은 계속 실행됩니다. 이 경우 게임에서 F9을 열면 안내가 표시되며, 화면 녹화나 방송에 오버레이가 보일 수 있습니다.

경량 모드를 직접 테스트하려면 EXE가 있는 폴더에서 PowerShell을 열고 실행하세요.

```powershell
$env:DIA4_LOW_MEMORY = '1'
.\dia4-overlay.exe
```

## 소스에서 빌드

Windows에서 Rust stable의 x64 MSVC 도구 체인, Visual Studio Build Tools의 **C++를 사용한 데스크톱 개발** 워크로드와 Windows SDK를 준비합니다. 저장소 루트의 PowerShell에서 다음 명령을 실행합니다.

```powershell
.\build-release.ps1
```

결과 파일은 `release\dia4-overlay.exe`입니다. 지도와 설정 메뉴가 저장소에 포함되어 있어 기본 EXE 빌드에는 Rust 도구 체인과 Windows 빌드 도구만 필요합니다.

```powershell
# 개발 모드 실행
.\start-dev.ps1

# 화면 인식, 경로 표시, 네이티브 UI 테스트
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

### 브라우저 미리보기와 설정 메뉴 개발

Node.js 24와 pnpm 9를 사용합니다. `pnpm dev`로 브라우저 미리보기를 열고, `pnpm build`로 타입 검사와 미리보기 빌드를 실행한 뒤 EXE에 포함할 React 설정 메뉴를 갱신합니다.

```powershell
pnpm install --frozen-lockfile
pnpm dev
```

설정 메뉴를 수정했다면 개발 서버를 닫고 다음 순서로 EXE에 반영합니다.

```powershell
pnpm build
.\build-release.ps1
```

## 프로젝트 구성

| 경로 | 내용 |
| --- | --- |
| [src-tauri/src](src-tauri/src/) | 화면 캡처, 지형 정합, OCR, 미니맵 추적, Windows 트레이 및 지도 렌더링 |
| [src](src/) | React 설정 메뉴와 브라우저 미리보기 |
| [경로 데이터](src/data/sanctuaryHellworms.json) | 순환로별 방문 순서, 방문점 좌표, 성역 지도상의 범위 |
| [src-tauri/resources](src-tauri/resources/) · [public/maps](public/maps/) | EXE 내장 지형 데이터·미리보기와 브라우저 지도 |
| [tools](tools/) | 지도 자산 생성 및 React 설정 메뉴 패키징 |

## 제작 및 자료 출처

오버레이 제작 · **sangkyu86**

- [TH.GL 지옥벌레 가이드](https://diablo4.th.gl/ko/guides/지옥벌레)의 출현 후보 756곳을 D4Guides 지도에 맞췄습니다. 기존 방문점 364개가 중복을 제외한 360곳에 해당하며, 순환로 밖에 396곳이 더 있습니다.

- 지도 배경과 지형 정합에 사용하는 자료는 D4Guides 성역 지도에서 가져왔습니다. [D4Guides 성역 지도](https://d4guides.gg/ko/world-map)
- 순환로와 방문점은 2026년 12월 7일 인벤 개정본을 기준으로 합니다. 메마른 평원 북부·남부와 메마른 평원·케지스탄의 증오의 전장 경로를 포함합니다. [인벤 경로 업데이트](https://www.inven.co.kr/board/diablo4/6023/11499)
