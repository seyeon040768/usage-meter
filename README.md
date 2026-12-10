<div align="center">

<img src="docs/images/logo.png" alt="Usage Meter 로고" width="96">

# Usage Meter

**Claude · Codex · agy의 남은 사용량을 Windows 11 작업표시줄에서 바로 확인하세요.**

![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?logo=windows11&logoColor=white)
![Rust 2024](https://img.shields.io/badge/Rust-2024_edition-CE422B?logo=rust&logoColor=white)
![gpui](https://img.shields.io/badge/UI-gpui_0.3-6E56CF)
![Installer](https://img.shields.io/badge/installer-Inno_Setup_6-264B99)

[설치](#설치) · [사용법](#사용법) · [설정](#설정) · [데이터 출처](#데이터-출처) · [문제 해결](#문제-해결) · [개발](#개발)

<img src="docs/images/widget.png" alt="작업표시줄 위젯: Claude, Codex, agy의 5시간/1주 남은 사용량 막대" width="708">

</div>

Usage Meter는 작업표시줄 위에 붙어 표시되는 작은 위젯입니다. 서비스마다 **5시간(5h)** 한도와 **1주(1w)** 한도의
남은 비율을 막대와 숫자로 보여 주고, 남은 양이 기준(기본 10%) 아래로 떨어지면 빨간색으로 바꿔 알려 줍니다.
CLI를 열거나 웹 대시보드에 들어가지 않아도 "지금 얼마나 남았는지"를 한눈에 볼 수 있습니다.

<img src="docs/images/taskbar.png" alt="작업표시줄에 놓인 Usage Meter" width="610">

## 기능

- **세 서비스 한눈에** — Claude Code, OpenAI Codex, Antigravity CLI(agy)의 5h / 1w 한도를 나란히 표시
- **경고 색** — 남은 비율이 `warn_threshold` 미만이면 막대와 숫자가 빨간색으로 바뀜
- **작업표시줄 일체형** — 작업표시줄(48 px) 안에 들어가는 약 324×44 크기, 라이트/다크 테마 자동 추적, 전체 화면 앱 실행 시 자동 숨김
- **오프라인에 강함** — 조회 실패 시 Codex는 로컬 로그 값, agy는 마지막 정상 값을 흐리게(Stale) 표시
- **GUI 설정 + 즉시 반영** — 설정 앱이나 `config.toml`에서 바꾸면 재시작 없이 바로 적용
- **가벼운 상주** — 트레이 아이콘 메뉴, 중복 실행 방지, Windows 시작 시 자동 실행

## 설치

### 설치 프로그램 사용 (권장)

1. `usage-meter-setup-<버전>.exe`를 실행합니다. 설치 파일을 직접 만드는 방법은 [설치 프로그램 만들기](#설치-프로그램-만들기)를 참고하세요.
2. 추가 작업에서 **Windows 시작 시 자동 실행**과 **바탕 화면 바로 가기** 여부를 고르고 설치합니다.
3. 마지막 화면에서 **Usage Meter 실행**을 체크해 두면 곧바로 작업표시줄에 위젯이 나타납니다.

<img src="docs/images/installer.png" alt="설치 프로그램의 추가 작업 선택 화면" width="598">

- 사용자 단위로 `%LOCALAPPDATA%\Programs\Usage Meter`에 설치되며 **관리자 권한이 필요 없습니다.**
- 시작 메뉴에 `Usage Meter`(위젯)와 `Usage Meter 설정`(설정 앱) 바로 가기가 생깁니다.
- 실행 중인 위젯이 있으면 설치·업데이트 전에 자동으로 종료합니다. 새 버전은 같은 설치 파일로 덮어쓰면 됩니다.
- 무인 설치: `usage-meter-setup-0.1.0.exe /VERYSILENT /TASKS=autostart`

> [!TIP]
> **제거**는 Windows 설정 › 앱 › 설치된 앱 › *Usage Meter*에서 할 수 있습니다. 자동 실행 등록도 함께 지워지며,
> `%APPDATA%\usage-meter`의 설정과 캐시를 지울지는 제거 중에 묻습니다(기본값: 유지).

### 사전 준비

위젯은 각 CLI가 이미 저장해 둔 로그인 정보를 **읽기만** 합니다. 표시하려는 서비스의 CLI에 한 번 로그인해 두세요.

| 서비스 | 필요한 것 |
|---|---|
| Claude | Claude Code 로그인 (`%USERPROFILE%\.claude\.credentials.json`) |
| Codex | Codex CLI 로그인 (`%USERPROFILE%\.codex\auth.json`) |
| agy | Antigravity CLI 로그인 (Windows 자격 증명 관리자 `gemini:antigravity`) |

쓰지 않는 서비스는 설정에서 끄면 됩니다.

## 사용법

### 위젯 읽는 법

서비스마다 블록이 하나씩 있고, 왼쪽에 서비스 아이콘, 오른쪽 위에 `5h` 막대, 아래에 `1w` 막대가 있습니다.

| 상태 | 표시 |
|---|---|
| 정상 | 서비스 색 막대와 남은 비율(%) |
| 경고 | 남은 비율이 `warn_threshold` 미만 → 막대와 숫자가 경고 색(기본 빨강) |
| 오래된 값(Stale) | 최신 값을 못 받아 마지막 값을 표시 → 아이콘이 흐려짐 |
| 값 없음 | `—` (예: agy `week_model = "none"`) |

- 위쪽 막대(5h): Claude는 `five_hour`, Codex는 길이 18000초 창, agy는 `agy.model` 모델의 할당량.
- 아래쪽 막대(1w): Claude는 `seven_day`, Codex는 길이 604800초 창, agy는 `agy.week_model` 모델의 할당량.
- 한도 초기화 시각이 지난 창은 100%로 간주합니다.

### 트레이 메뉴

알림 영역의 Usage Meter 아이콘을 우클릭합니다.

| 메뉴 | 동작 |
|---|---|
| 설정… | 설정 앱을 엽니다. 설정 앱이 없으면 설정 파일을 엽니다. |
| 지금 새로고침 | 다음 주기를 기다리지 않고 모든 서비스를 다시 조회합니다. |
| 설정 파일 열기 | `%APPDATA%\usage-meter\config.toml`을 엽니다. |
| Windows 시작 시 실행 | 로그인 시 자동 실행(HKCU Run 키) 켜기/끄기. 설치 프로그램의 같은 옵션과 연동됩니다. |
| 종료 | 위젯과 트레이 아이콘을 닫습니다. |

## 설정

### 설정 앱

트레이의 **설정…** 또는 시작 메뉴의 **Usage Meter 설정**으로 엽니다. 모든 항목을 화면에서 바꿀 수 있고,
**저장**하면 실행 중인 위젯에 바로 반영됩니다.

<img src="docs/images/settings.png" alt="Usage Meter 설정 앱" width="420">

> [!NOTE]
> agy 모델 목록은 마지막으로 받아 온 agy 사용량 캐시(`%APPDATA%\usage-meter\agy-cache.json`)에서 가져옵니다.
> agy 값을 한 번도 받아 오지 못했다면 모델 이름을 직접 입력해야 합니다.

### 설정 파일

위치: `%APPDATA%\usage-meter\config.toml` — 처음 실행할 때 모든 키에 한국어 주석이 달린 기본 파일이 만들어집니다.

- 저장하면 약 300 ms 뒤 자동으로 다시 읽습니다.
- 허용 범위를 벗어난 값은 가장 가까운 허용 값으로 보정됩니다.
- 문법 오류가 있는 파일은 시작 시엔 기본값으로, 실행 중엔 **마지막 정상 설정을 유지**한 채 무시됩니다.

<details>
<summary><b>전체 설정 키 보기</b></summary>

#### 최상위

| 키 | 기본값 | 설명 |
|---|---|---|
| `refresh_secs` | `60` | 조회 간격(초). 최소 `30`. |
| `warn_threshold` | `10.0` | 남은 비율(%)이 이보다 작으면 경고 색. `0`~`100`. |
| `services` | `["claude", "codex", "agy"]` | 왼쪽부터 표시할 서비스 순서. 빼면 숨김. 중복은 첫 번째만 사용. |
| `autostart` | `false` | Windows 시작 시 자동 실행. 트레이 메뉴 항목과 같은 설정. |

`refresh_secs`, `services`, `agy` 값이 바뀌면 즉시 다시 조회합니다.

#### `[appearance]`

| 키 | 기본값 | 설명 |
|---|---|---|
| `theme` | `"auto"` | `"auto"`는 작업표시줄 색을 따르고, `"light"` / `"dark"`는 고정. |
| `claude_color` | `"#D97757"` | Claude 막대 색(`#RRGGBB`, 잘못된 값이면 기본값). |
| `codex_color` | `"#10A37F"` | Codex 막대 색. |
| `agy_color` | `"#4285F4"` | agy 막대 색. |
| `warn_color` | `"#E5484D"` | 경고 색. |
| `scale` | `1.0` | Windows 배율 위에 곱하는 추가 배율. `0.75`~`1.5`. |
| `show_window_labels` | `true` | 막대 옆 "5h"/"1w" 라벨 표시. |

#### `[placement]`

| 키 | 기본값 | 설명 |
|---|---|---|
| `offset_x` | `8` | 위젯 오른쪽 끝과 알림 영역 사이 간격(논리 픽셀). 작업표시줄 앱 아이콘과 겹치면 값을 키워 왼쪽으로 옮기세요. |
| `hide_on_fullscreen` | `true` | 전체 화면 앱이 앞에 있으면 위젯을 숨김. |

#### `[agy]`

| 키 | 기본값 | 설명 |
|---|---|---|
| `model` | `""` | 위쪽(5h) 막대에 쓸 모델. 비우면 서버 기본 에이전트 모델. |
| `week_model` | `""` | 아래쪽(1w) 막대에 쓸 모델. 비우면 "pro" 계열 모델, `"none"`이면 `—` 표시. |

</details>

## 데이터 출처

> [!WARNING]
> 아래 엔드포인트는 모두 **공식 API가 아닌 비공개(unofficial) 엔드포인트**입니다. 사전 통지 없이 바뀌거나 막힐 수 있습니다.

자격 증명은 읽기만 하며, 토큰을 로그에 남기거나 다른 앱의 자격 증명 저장소에 쓰지 않습니다.

| 서비스 | 자격 증명 | 조회 엔드포인트 | 실패 시 |
|---|---|---|---|
| Claude | `.claude\.credentials.json` (`claudeAiOauth.accessToken`) | `api.anthropic.com/api/oauth/usage` | 오류 표시. 401이면 "Claude Code 로그인 필요". |
| Codex | `.codex\auth.json` (`tokens.access_token`, `tokens.account_id`) | `chatgpt.com/backend-api/wham/usage` | `.codex\sessions\`의 최신 rollout 로그 값을 Stale로 표시. |
| agy | 자격 증명 관리자 `gemini:antigravity` | `daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels` | 마지막 정상 값(`agy-cache.json`)을 흐리게 표시. |

> [!NOTE]
> agy 액세스 토큰은 약 1시간 유효하고 **agy를 실행 중일 때만 갱신**됩니다. Usage Meter는 토큰을 갱신하지 않으므로,
> agy 값이 흐리게 보이면 agy를 한 번 실행하세요.

## 문제 해결

| 증상 | 해결 |
|---|---|
| 위젯이 보이지 않음 | 전체 화면 앱이 앞에 있으면 숨겨집니다(`hide_on_fullscreen`). `offset_x`로 위치를 조정해 보세요. 작업표시줄 구조가 특이하면 일반 팝업 창처럼 동작할 수 있습니다(로그: "overlay styling unavailable"). |
| 위젯이 작업표시줄 아이콘과 겹침 | `offset_x`를 키워 위젯을 왼쪽으로 옮기세요. |
| 설정 변경이 반영되지 않음 | 트레이 › **설정 파일 열기**로 연 파일이 맞는지 확인하세요. TOML 문법 오류가 있으면 무시되며, 고치면 자동 적용됩니다. |
| Claude가 "로그인 필요" | Claude Code를 한 번 실행해 토큰을 갱신하세요. |
| Codex 값이 Stale | Codex CLI를 실행해 세션을 갱신하세요. |
| agy 값이 흐림 | 캐시된 값입니다. agy를 실행하면 최신 값으로 돌아옵니다. |
| 두 번째 실행이 바로 종료됨 | 중복 실행 방지 동작입니다. 트레이에서 기존 인스턴스를 종료한 뒤 다시 실행하세요. |
| 설정 파일을 지웠는데 다시 생기지 않음 | 실행 중에는 다시 만들지 않습니다. 다음 실행 때 기본 파일이 생성됩니다. |

## 개발

### 구조

```
usage-meter/
├─ src/                  위젯 (usage-meter.exe)
│  ├─ providers/         Claude · Codex · agy 사용량 조회
│  ├─ platform/          작업표시줄 오버레이, 테마, 자동 실행, 중복 실행 방지
│  ├─ ui/                막대·툴팁 렌더링 (gpui)
│  └─ tray.rs            트레이 아이콘과 메뉴
├─ crates/core/          설정·모델 공용 크레이트 (usage-meter-core)
├─ crates/settings/      설정 앱 (usage-meter-settings.exe, gpui-kit)
├─ installer/            Inno Setup 스크립트
├─ scripts/              설치 프로그램 빌드, 아이콘 생성
└─ assets/               서비스 아이콘(SVG), 앱 아이콘(app.ico)
```

### 빌드

Rust 툴체인은 `rust-toolchain.toml`(1.100.1)에 고정되어 있어 `rustup`이 처음 빌드할 때 자동으로 설치합니다.

```powershell
cargo build --release --workspace   # target\release\usage-meter.exe, usage-meter-settings.exe
cargo test --workspace
```

두 실행 파일은 같은 폴더에 있어야 트레이의 **설정…**이 설정 앱을 찾습니다.
릴리스 빌드는 콘솔 창 없이 실행되므로 로그를 보려면 디버그 빌드(`cargo run`)를 쓰세요.

### 설치 프로그램 만들기

[Inno Setup 6](https://jrsoftware.org/isinfo.php)이 필요합니다.

```powershell
winget install JRSoftware.InnoSetup
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
# → dist\usage-meter-setup-<버전>.exe
```

스크립트는 릴리스 빌드 후 `Cargo.toml`의 버전으로 `installer\usage-meter.iss`를 컴파일합니다.
이미 빌드했다면 `-SkipBuild`를 붙이세요.
자동 실행 선택은 설치 프로그램이 `usage-meter.exe --set-autostart on|off`로 처리합니다. 이 옵션은 `config.toml`의
`autostart`와 Run 키를 함께 바꾸고 UI 없이 종료합니다(위젯은 시작할 때 Run 키를 설정 파일 값에 맞추기 때문입니다). 앱 아이콘을 바꿨다면 `python scripts\make-icon.py`(Pillow 필요)로 `assets\app.ico`를 다시 만듭니다.

### 환경 변수

| 변수 | 설명 |
|---|---|
| `USAGE_METER_LOG` | `tracing` 필터. 기본값 `usage_meter=info`. 예: `usage_meter=debug` |
| `USAGE_METER_DEMO=1` | 디버그 빌드 전용. 자격 증명·네트워크 없이 데모 값을 표시합니다(README 스크린샷도 이 모드로 촬영). |

```powershell
$env:USAGE_METER_DEMO = "1"; $env:USAGE_METER_LOG = "usage_meter=debug"
cargo run
```
