# SnapSubPlayer

**TinyASR + 내장 `llama.cpp` (`Hy-MT3`) / 외부 API + `mpv` (`ModernZ` OSC) 기반 초경량 실시간 선행(Lookahead) 자막·번역 플레이어**

- 별도 Python / uv / Ollama / CUDA Toolkit / `ffmpeg` 설치 없이 동작합니다 (Windows에서 `ffmpeg`도 자동 다운로드되며, 기존 `ffmpeg`가 PATH 또는 `runtime/ffmpeg/`에 있으면 재사용).
- **CPU 전용 초고속 음성 인식 (`tinyasr`, VRAM 0 MB, 기본 `4s/2s` 슬라이딩 윈도우 + `Silero VAD` + `tinylid`)** + **GPU 전담 번역 (`llama-server` + `Hy-MT3` 7B / 1.8B / 30B-A3B)** 또는 **외부 OpenAI 호환 API**를 지원합니다.
- **선행 디코딩(Lookahead)** 으로 시청 위치보다 앞서 추출·번역을 완료하고, 건너뛰기(seek) 시에는 `Debounce + Generation 취소 + Pre-roll(-4s) + 2단계 패스트 스타트`로 빠르게 복구합니다.
- **유휴 시간 백그라운드 빈 구간 자동 채우기 (`전체 자동 채우기`)** + **전체 커버리지 `%` 표시** + **저장 시 빈 구간 마저 채우고 전체 SRT 저장**을 지원해 영상을 건너뛰며 시청해도 온전한 전체 자막을 만들 수 있습니다.
- `tinylid`(78개 언어 자동 감지) + TinyASR 38개 모델 팩 + Hy-MT3 다국어 번역을 지원합니다.

## 주요 기능

### 플레이어 & OSC
- **`ModernZ` 자동 숨김 OSC** (`v0.3.3`, LGPL-2.1) 자동 설치 및 독립 설정(`runtime/mpv-config/`) — 마우스 이동 시 모던 컨트롤 바가 나타났다가 1.5초 후 부드럽게 사라집니다.
- **기존 자막 자동 감지·미리보기·페어 저장**:
  - 영상 열기(`[영상 열기]`) 시 같은 폴더의 `<영상명>.srt` / `<영상명>.<언어>.srt`를 즉시 **자막 미리보기**로 표시합니다.
  - 기존 `.srt`가 있으면 TinyASR과 번역 서버를 띄우지 않고 즉시 재생하며, `.<언어>.srt`만 있으면 번역 서버만 기동해 바로 번역합니다 (`기존 자막 사용` 토글 지원).
  - 번역 포함 저장 시 **`<영상명>.srt`** + 원문 **`<영상명>.<언어>.srt`** 페어 저장을 지원합니다 (원문 전용은 `<영상명>.<언어>.srt`).
- **원문 + 번역 동시 표시(Bilingual)**, **자막 크기 슬라이더(`20..=60`)**, **말투 전환(`존댓말` / `반말` / `완전 반말`)**, **`MM:SS` 버퍼 표시**.

### 외부 LLM API 지원 (OpenAI 호환)
- GUI `번역` 드롭다운에서 **`외부 API (OpenAI 호환)`** 선택 시 별도 `llama-server` / Ollama / LM Studio / 원격 API에 연결할 수 있습니다.
- `API URL` (`/v1` 자동 정규화), `모델명` (비워두면 자동 감지), 마스킹된 `API Key` (`보기`/`숨김`, 미입력 시 `SNAPSUB_API_KEY` 환경 변수 사용), **`연결 테스트`**(`/v1/models` → `/health`)를 지원합니다.

### 자막 검색 · 편집 · 프로필 연동
- **검색 & 필터 칩**: 원문·번역 통합 검색 + `전체` / `미번역` / `편집됨` 필터.
- **안전한 인라인 편집**: 일시 정지/정지 상태에서 1클릭 **`편집`** 버튼 또는 더블클릭으로 원문·번역을 수정합니다.
- **같은 자막 일괄 수정 확인**: 수정 전 원문·번역문과 동일한 다른 자막이 있으면 시점 미리보기와 함께 `모두 함께 저장` / `이 자막만 저장`을 선택할 수 있습니다.
- **온디맨드 `원문으로 재번역`**: 기존 `.srt`를 불러온 상태에서도 필요할 때만 번역 서버를 자동 기동해 재번역하며, 편집 창을 닫지 않고 `번역` 입력칸만 갱신합니다.
- **짧은 구절 `+ 규칙 등록`**: 편집 창에서 드래그한 구절이나 수정된 변경 구절만 자동 추출해 현재 프로필의 **용어집(`terms`)** 또는 **오인식 교정(`corrections`)**에 바로 추가합니다.
- **미저장 편집 보호**: 미저장 수정 건수 표시 + 원클릭 `바로 저장`, 창 닫기/새 영상 열기/재생 시작 시 확인 창 표시.

### 프로필 & 용어집 (`Kotoba-Whisper-CLI` 호환)
- 로컬 저장 경로: `config/translation-profiles.json` (개인 데이터 보호를 위해 `.gitignore`로 제외, 최초 실행 시 기본 프로필 자동 생성).
- 기존 `Kotoba-Whisper-CLI`의 `translation-profiles.json` 파일을 그대로 복사하거나 GUI **[프로필 & 용어집] → [가져오기]**로 즉시 불러올 수 있습니다 (`profiles` 배열/맵, UTF-8 BOM, `instruction` / `terms` / `corrections` / `subtitle_filters` 스키마 호환).

## 지원 환경
- **Windows 11 (x86_64 + NVIDIA CUDA)** — 지원
- **macOS (Apple Silicon arm64 + Metal)** — 지원 (`macOS 13.0+`)

## 빠른 시작 (macOS Apple Silicon)
1. 릴리스에서 `SnapSubPlayer-v<버전>-macos-arm64.dmg` (열어서 `SnapSubPlayer.app`을 `Applications`로 드래그) 또는 `.zip`을 받아 설치합니다.
2. 최초 실행 시 macOS 보안 경고(Gatekeeper)가 뜨면 터미널에서 한 번 해제합니다:
   ```bash
   xattr -cr SnapSubPlayer.app
   ```
3. `SnapSubPlayer.app`을 실행하고 상단 **[자동 설치 / 다운로드]** 버튼을 누릅니다.
   - `llama-server (arm64 Metal)`, `ModernZ OSC`, `Silero VAD`, `tinylid`, `TinyASR`, `Hy-MT3`가 자동 설치됩니다.
   - `mpv` / `ffmpeg`는 Homebrew가 설치되어 있으면 자동으로 `brew install mpv ffmpeg`를 실행하고, Homebrew가 없다면 설치 안내 메시지를 표시합니다.
4. **데이터 저장 위치**: 기본값은 `~/Library/Application Support/SnapSubPlayer`. `SnapSubPlayer.app` 옆에 `.portable` 파일이나 `runtime/` · `models/` 폴더를 두면 포터블 모드로 동작합니다 (`SNAPSUB_HOME` 환경 변수로 직접 지정 가능).
5. **CLI 사용**: `SnapSubPlayer.app/Contents/MacOS/snapsub` 또는 소스 빌드 시 `./scripts/setup-macos.sh`로 실행합니다.

## 빠른 시작 (Windows 11)

### 1. GUI로 실행 (권장)
`target\release\SnapSubPlayer.exe`를 실행하거나 영상 파일을 `.exe` 위로 끌어다 놓습니다.
- 런타임/모델이 없으면 상단 **[자동 설치 / 다운로드]** 버튼으로 `ffmpeg`, `mpv`, `ModernZ OSC`, `llama-server (CUDA 12.4)`, `Silero VAD`, `tinylid`, `TinyASR`, `Hy-MT3`를 원클릭 설치합니다.
- **데이터 저장 위치**: 기본값은 `%LOCALAPPDATA%\SnapSubPlayer` (ZIP 업데이트나 읽기 전용 폴더에서도 안전). 실행 파일 옆에 `.portable` 파일이나 `runtime/` · `models/` 폴더가 있으면 포터블 모드로 해당 폴더에 저장하며, `SNAPSUB_HOME` 환경 변수로 직접 지정할 수도 있습니다.

### 2. CLI로 실행
```powershell
# 최초 1회 런타임 및 모델 다운로드
.\target\release\snapsub.exe setup --lang ja --model 7b

# 영상 재생 + 실시간 번역 자막 (원문 병기 / 자막 크기 / 프로필 지정)
.\target\release\snapsub.exe play "D:\Videos\sample.mp4" --lang auto --target ko --style polite --profile AV --bilingual --font-size 36

# 백그라운드 빈 구간 채우기 끄기 / 기존 자막 무시하고 새로 추출
.\target\release\snapsub.exe play "D:\Videos\sample.mp4" --no-backfill --no-existing-srt

# 외부 OpenAI 호환 API 사용 (API 키는 --api-key 또는 SNAPSUB_API_KEY 환경 변수)
.\target\release\snapsub.exe play "D:\Videos\sample.mp4" --api-url "http://127.0.0.1:8080" --model "my-model" --api-key "sk-..."

# 시청한 자막을 SRT로 저장하며 재생 (번역 시 .srt + .<lang>.srt 페어 저장)
.\target\release\snapsub.exe play "D:\Videos\sample.mp4" --save-srt "D:\Videos\sample.srt"

# 헤드리스 추출·번역 테스트 (mpv 창 없음)
.\target\release\snapsub.exe transcribe "D:\Videos\sample.mp4" --lang auto --target ko --model 7b

# 지원 언어 및 로컬 캐시 확인
.\target\release\snapsub.exe models
```

### 3. `mpv` 재생 중 단축키
| 단축키 | 동작 |
| --- | --- |
| `Alt+B` | 원문 + 번역 동시 표시(Bilingual) ON/OFF |
| `Alt+S` | 번역 말투 전환 (`존댓말` → `반말` → `완전 반말`) |
| `Alt+=` / `Alt+-` | 자막 크기 크게 / 작게 (`20..=60`) |
| `Alt+E` | 현재까지 추출·번역된 자막을 `.srt`(원문 포함 시 `.<lang>.srt` 함께)로 저장 |

## 빌드 & 테스트

Rust toolchain (`stable-x86_64-pc-windows-msvc`) 및 MSVC Build Tools가 필요합니다.

```powershell
cargo test
cargo build --release
```

산출물:
- `target\release\SnapSubPlayer.exe` (네이티브 GUI)
- `target\release\snapsub.exe` (CLI)

## 패키징 & 릴리스

### 로컬 패키징
```powershell
# Windows x64
.\scripts\package-windows.ps1
# 포터블 마커(.portable) 포함
.\scripts\package-windows.ps1 -Portable
```
```bash
# macOS Apple Silicon (arm64)
./scripts/package-macos.sh
# 포터블 마커(.portable) 포함
./scripts/package-macos.sh --portable
```
`dist\SnapSubPlayer-v<버전>-win-x64.zip` / `dist/SnapSubPlayer-v<버전>-macos-arm64.dmg`·`.zip`과 `.sha256` 체크섬 파일이 생성됩니다. 개인 설정(`settings.json`), 용어집(`config/`), `runtime/`, `models/`, `*.srt`는 포함되지 않습니다.

### GitHub Actions 자동 검증 & 릴리스
- **CI** ([ci.yml](.github/workflows/ci.yml)): `main` 푸시 및 PR마다 `windows-latest` 테스트와 `macos-latest` (Apple Silicon) 테스트·릴리스 빌드·`.app`/`.dmg` 패키징을 자동 검증합니다.
- **Release** ([release.yml](.github/workflows/release.yml)): `v*` 태그를 푸시하면 Windows x64 `.zip` + macOS arm64 `.dmg`/`.zip` 및 `.sha256`을 병렬 빌드해 GitHub Release에 자동 업로드합니다. 수동 실행(`workflow_dispatch`)도 지원합니다.
```powershell
git tag v0.2.0
git push origin v0.2.0
```

## Android (폰 / 태블릿, NAS + Tailscale + 로컬 비디오)

기존 Windows 11 / macOS 빌드와 완전히 분리된 경량 안드로이드 클라이언트(`android/` + `crates/snapsub-android`)를 제공합니다.

- **공유 코어**: `crates/snapsub-core` (TinyASR, SRT 캐시, 언어 매핑, OpenAI 호환 번역 클라이언트, 번역 프로필/용어집)
- **로컬 비디오 & NAS 접속**:
  - 기기 내 비디오(`MediaStore` 목록 + 권한 없는 SAF 파일 직접 선택) 재생 지원
  - **SMB2/3** (`smbj`) 및 **WebDAV** (`OkHttp` + `Range` 스트리밍) **읽기 전용** 접속 — LAN 및 Tailscale IP(`100.x.y.z`) 지원, 서버 목록 추가·편집·삭제
- **플레이어 & 오디오**: AndroidX **Media3 (ExoPlayer)** 몰입형 전체화면 + 내장 로컬 HTTP Range 프록시 + `MediaExtractor`/`MediaCodec` 16 kHz PCM 추출 + 자동 이어서 재생(`처음부터` 버튼 포함) + `ON_PAUSE` 자동 일시정지
- **실시간 인식 & 비동기 번역**:
  - 온디바이스 **TinyASR** (`.gz` 자동 다운로드, 동아시아 우선 검색형 전체 언어 목록) + 외부/Tailscale LLM API (`/v1/models` 다중 모델 선택 팝업)
  - ASR과 번역을 비동기 워커로 분리해 끊김 최소화, 첫 번역 자막 도착 대기 프로그레스 바(`바로 재생` 지원), 좌상단 상시 상태 HUD 배지, 동일 언어(한국어 등) 영상 번역 자동 생략
  - 데스크톱/Kotoba `translation-profiles.json` 가져오기 지원 (용어집·교정·필터 적용)
- **자막 캐시 & SRT 내보내기**:
  - 앱 내부(`files/subtitles/`)에 원문/번역 `.srt` + `meta.json`(처리 구간 `covered`) 자동 보관 및 재활용 (미처리 구간만 이어서 인식, 긴 캐시 구간 자동 점프)
  - 재생 화면 상단 `⬇ SRT` 및 홈 화면 최근 재생 카드의 `⬇` 버튼으로 **`Download/SnapSubPlayer/`** (`.srt` + `.<언어>.srt` 페어) 또는 SAF 지정 위치에 내보내기
- **보안**: `allowBackup="false"`, NAS 자격증명·API Key **AndroidKeyStore AES-256-GCM 암호화** 저장, NAS 읽기 전용 접근
- **기존 자막 호환**: NAS 폴더에 데스크톱 버전이 만든 `.srt` / `.<언어>.srt`가 있으면 ASR 없이 즉시 불러옵니다.

### APK 빌드 및 받기
1. **GitHub Actions (권장)**: [.github/workflows/android.yml](.github/workflows/android.yml)이 `crates/**` / `android/**` 변경 시 (또는 수동 `workflow_dispatch`) `SnapSubPlayer-android-arm64-debug.apk` 아티팩트를 자동 생성합니다.
2. **로컬 빌드**: JDK 17, Android SDK 35, NDK `27.2.12479018`, `cargo-ndk`, `aarch64-linux-android` 타깃이 필요합니다.
   ```bash
   cargo ndk -t arm64-v8a --platform 26 -o android/app/src/main/jniLibs build -p snapsub-android --release --locked
   cd android && gradle assembleDebug
   ```

## 라이선스

GNU General Public License v3.0 or later ([LICENSE](LICENSE)). 제3자 고지는 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)를 참고하세요.
