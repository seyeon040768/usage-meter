# usage-meter

Windows 11 작업표시줄에 붙어 표시되는 위젯입니다. Claude, Codex, agy(Antigravity CLI)의 남은 사용량을
**5시간(5h)** 및 **1주(1w)** 한도 기준으로 보여줍니다. 남은 양이 설정한 기준(기본 10%) 미만이면 막대와 숫자가
빨간색으로 바뀝니다.

Rust(edition 2024)로 작성했고 UI는 gpui 0.3, 트레이 아이콘은 tray-icon을 사용합니다.

## 화면 구성

서비스마다 블록 하나가 있고, 블록 왼쪽에 서비스 아이콘이, 오른쪽에 `5h 막대`(위)와 `1w 막대`(아래)가 있습니다.
각 막대 옆에는 남은 비율(%)이 표시됩니다. 위젯 전체는 약 324×44 논리 픽셀이며 작업표시줄(48 px) 안에 들어갑니다.
아이콘은 Herdr가 에이전트 표시에 쓰는 것과 같은 컬러 SVG입니다(`assets/icons/`).

```
  +--------------------+   +--------------------+   +--------------------+
  |        5h ████░ 72%|   |        5h ██░░░ 41%|   |        5h █░░░░  9%|   <- 9% < 10 → 빨강
  | [icon]             |   | [icon]             |   | [icon]             |
  |        1w ███░░ 60%|   |        1w ██░░░ 30%|   |        1w ████░ 80%|
  +--------------------+   +--------------------+   +--------------------+
         Claude                  Codex                    agy
```

- 위쪽 막대(5h): Claude는 `five_hour`, Codex는 창 길이 18000초, agy는 `agy.model` 모델.
- 아래쪽 막대(1w): Claude는 `seven_day`, Codex는 창 길이 604800초, agy는 `agy.week_model` 모델.
- `appearance.show_window_labels = true`이면 막대 옆에 "5h"/"1w" 라벨이 붙습니다.

## 설치 및 빌드

요구 사항: Windows 11, Rust 툴체인. 툴체인 버전은 `rust-toolchain.toml`(1.100.1)에 고정되어 있어
`rustup`이 있으면 처음 빌드할 때 자동으로 설치됩니다.

```powershell
cargo build --release --workspace
```

`cargo build --release --workspace`로 빌드하면 위젯 `target\release\usage-meter.exe`와 설정 프로그램
`target\release\usage-meter-settings.exe`가 함께 생깁니다. 두 파일은 같은 폴더에 두세요.
실행 파일은 `target\release\`에 생깁니다. 출력 경로는 `.cargo/config.toml`의
`build.target-dir` 설정에 따라 달라질 수 있습니다.

릴리스 빌드는 콘솔 창 없이 실행되므로 로그를 볼 수 없습니다. 로그가 필요하면 `cargo run`으로 디버그 빌드를 실행하세요.

## 실행

`usage-meter.exe`를 실행하면 작업표시줄 위에 위젯이 나타나고 트레이 아이콘이 등록됩니다.
같은 실행 파일을 다시 실행하면 이미 실행 중인 인스턴스가 있다는 로그만 남기고 종료합니다(중복 실행 방지).

## 트레이 메뉴

트레이 아이콘을 우클릭하면 다음 항목이 나옵니다.

| 메뉴 | 동작 |
|---|---|
| 설정… | 설정 프로그램(`usage-meter-settings.exe`)을 엽니다. 없으면 설정 파일을 엽니다. |
| 지금 새로고침 | 다음 주기를 기다리지 않고 모든 서비스의 사용량을 즉시 다시 가져옵니다. |
| 설정 파일 열기 | `%APPDATA%\usage-meter\config.toml`을 탐색기로 엽니다. |
| Windows 시작 시 실행 | 체크하면 로그인 시 자동 실행되도록 등록합니다(HKCU Run 키). `autostart` 설정과 같습니다. |
| 종료 | 위젯과 트레이 아이콘을 닫고 종료합니다. |

## 설정 프로그램

트레이의 "설정…" 또는 `usage-meter-settings.exe`로 엽니다. 아래 설정 파일의 모든 항목을 화면에서 바꿀 수 있고,
**저장**하면 실행 중인 위젯에 바로 반영됩니다. agy 모델 목록은 마지막으로 받아온 agy 사용량 캐시
(`%APPDATA%\usage-meter\agy-cache.json`)에서 가져오므로, agy를 한 번도 실행하지 않았다면 직접 입력해야 합니다.

## 설정 파일

위치: `%APPDATA%\usage-meter\config.toml`

처음 실행할 때 파일이 없으면 모든 키에 한국어 주석이 달린 기본 파일을 자동으로 만듭니다.

- 파일을 저장하면 실행 중인 위젯에 바로 반영됩니다(약 300 ms 디바운스 후 다시 읽음).
- 허용 범위를 벗어난 값은 가장 가까운 허용 값으로 보정됩니다.
- 파싱할 수 없는 파일은 시작 시에는 기본값으로 실행되고, 실행 중 수정된 경우에는 **마지막으로 정상 적용된 설정을 유지**합니다.

### 최상위 키

| 키 | 타입 / 기본값 | 설명 |
|---|---|---|
| `refresh_secs` | 정수, `60` | 사용량을 다시 가져오는 간격(초). 최소 `30`으로 보정됩니다. |
| `warn_threshold` | 실수, `10.0` | 남은 비율(%)이 이 값보다 작으면 막대와 숫자를 경고 색으로 표시합니다. `0`~`100`으로 보정됩니다. |
| `services` | 문자열 배열, `["claude", "codex", "agy"]` | 표시할 서비스를 왼쪽에서 오른쪽 순서로 적습니다. 빼면 숨겨집니다. 사용 가능한 값은 `claude`, `codex`, `agy`이며, 중복은 첫 번째만 사용합니다. |
| `autostart` | 불리언, `false` | Windows 시작 시 자동 실행 여부. 트레이 메뉴 항목과 같은 설정입니다. |

`refresh_secs`, `services`, `agy` 값이 바뀌면 다음 주기를 기다리지 않고 바로 새로고침합니다.

### `[appearance]`

| 키 | 타입 / 기본값 | 설명 |
|---|---|---|
| `theme` | `"auto"` | `"auto"`는 작업표시줄 색을 따라가고, `"light"` / `"dark"`는 고정합니다. |
| `claude_color` | `"#D97757"` | Claude 막대 색. `#RRGGBB` 형식이며, 잘못된 값이면 기본값을 씁니다. |
| `codex_color` | `"#10A37F"` | Codex 막대 색. |
| `agy_color` | `"#4285F4"` | agy 막대 색. |
| `warn_color` | `"#E5484D"` | 경고 색(남은 양이 `warn_threshold`보다 적을 때). |
| `scale` | 실수, `1.0` | Windows 배율 위에 추가로 곱하는 크기 배율. `0.75`~`1.5`로 보정됩니다. |
| `show_window_labels` | 불리언, `true` | 막대 옆 "5h"/"1w" 라벨 표시 여부. |

### `[placement]`

| 키 | 타입 / 기본값 | 설명 |
|---|---|---|
| `offset_x` | 정수, `8` | 위젯 오른쪽 가장자리와 알림 영역(트레이) 사이 간격(논리 픽셀). |
| `hide_on_fullscreen` | 불리언, `true` | 전체 화면 앱이 앞에 있을 때 위젯을 숨깁니다. |

### `[agy]`

| 키 | 타입 / 기본값 | 설명 |
|---|---|---|
| `model` | 문자열, `""` | 위쪽 "5h" 막대에 쓸 모델. 비워 두면 서버가 정한 기본 에이전트 모델을 씁니다. |
| `week_model` | 문자열, `""` | 아래쪽 "1w" 막대에 쓸 모델. 비워 두면 "pro" 계열 모델을 쓰고, `"none"`이면 막대 대신 '—'를 표시합니다. |

## 데이터 출처

모든 엔드포인트는 **공식 API가 아닌 비공개(unofficial) 엔드포인트**입니다. 사전 통지 없이 바뀌거나 막힐 수 있습니다.
자격 증명은 읽기만 하며, 토큰은 로그에 기록하지 않고 다른 앱의 자격 증명 저장소에 쓰지 않습니다.

| 서비스 | 자격 증명 위치 | 조회 | 주의 사항 |
|---|---|---|---|
| Claude | `%USERPROFILE%\.claude\.credentials.json` (`claudeAiOauth.accessToken`) | `https://api.anthropic.com/api/oauth/usage` | 토큰이 만료되어 401이 나오면 "Claude Code 로그인 필요"로 표시됩니다. Claude Code를 실행하면 토큰이 갱신됩니다. |
| Codex | `%USERPROFILE%\.codex\auth.json` (`tokens.access_token`, `tokens.account_id`) | `https://chatgpt.com/backend-api/wham/usage` | HTTP 조회가 실패하면 `%USERPROFILE%\.codex\sessions\`의 최신 rollout 로그에서 마지막 사용량 값을 읽고 Stale로 표시합니다. |
| agy | Windows 자격 증명 관리자, 대상 `gemini:antigravity` (읽기 전용) | `https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels` | 액세스 토큰은 약 1시간 유효하고, agy를 실행 중일 때만 갱신됩니다. usage-meter는 토큰을 갱신하지 않습니다. 만료되면 마지막 정상 값을 **흐리게(dim) 표시**하며, agy를 다시 실행하면 최신 값으로 돌아갑니다. 마지막 정상 값은 `%APPDATA%\usage-meter\agy-cache.json`에 저장되어 재시작 후에도 남습니다. |

- Claude는 조회가 실패하면 오류로 표시하고, Codex는 rollout 로그 값으로 대체하며, agy는 마지막 정상 값을 Stale로 유지합니다.
- 한도 초기화 시각이 지난 창은 100%로 간주합니다.

## 환경 변수

| 변수 | 설명 |
|---|---|
| `USAGE_METER_LOG` | `tracing` 필터 문자열. 예: `USAGE_METER_LOG=usage_meter=debug`. 기본값은 `usage_meter=info`입니다. 디버그 빌드에서 콘솔에 출력됩니다. |
| `USAGE_METER_DEMO=1` | 디버그 빌드 전용. 실제 자격 증명을 읽지 않고 데모 값을 표시합니다. 릴리스 빌드에서는 무시됩니다. |

예시(PowerShell):

```powershell
$env:USAGE_METER_LOG = "usage_meter=debug"
cargo run
```

## 문제 해결

- **위젯이 보이지 않음**: `hide_on_fullscreen`이 켜져 있으면 전체 화면 앱이 앞에 있을 때 숨겨집니다. `offset_x`를 조정해 위치를 바꿀 수 있습니다. 작업표시줄 레이아웃이 특이한 환경에서는 위젯이 일반 팝업 창처럼 동작할 수 있으며, 로그에 "overlay styling unavailable"이 남습니다.
- **설정 변경이 반영되지 않음**: 파일 경로가 `%APPDATA%\usage-meter\config.toml`인지 확인하세요. 트레이 메뉴의 "설정 파일 열기"로 여는 파일이 같은 파일입니다. 로그에 "config reload skipped"가 있으면 TOML 문법 오류입니다. 오류를 고치면 자동으로 다시 적용됩니다.
- **설정 파일을 지워도 기본 파일이 다시 생성되지 않음**: 실행 중에는 다시 만들지 않습니다. 실행 중 설정 파일이 없으면 마지막 설정을 유지하고, 다음 실행 때 기본 파일을 만듭니다.
- **Claude가 "로그인 필요"로 표시됨**: Claude Code를 한 번 실행해 로그인 상태와 토큰을 갱신하세요.
- **Codex 값이 오래됨(Stale)**: `%USERPROFILE%\.codex\auth.json`의 토큰이 만료되었거나 엔드포인트 조회에 실패한 상태입니다. Codex CLI를 실행해 세션을 갱신하세요.
- **agy 값이 흐리게 표시됨**: 캐시된 값입니다. agy를 한 번 실행하면 토큰이 갱신되고 값이 최신으로 바뀝니다.
- **같은 위젯이 두 개 뜨지 않음**: 중복 실행 방지로 두 번째 인스턴스는 바로 종료됩니다. 기존 인스턴스를 트레이에서 종료한 뒤 다시 실행하세요.
- **빨간색이 계속 보임**: `warn_threshold`가 현재 남은 비율보다 높게 설정되어 있는지 확인하세요. 기본값은 `10.0`입니다.
