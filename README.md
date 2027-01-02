# SnapSubPlayer

영상을 재생하면 **실시간으로 음성을 인식하고 번역 자막을 띄워주는** 가벼운 미디어 플레이어입니다.
별도의 Python, Ollama, CUDA Toolkit 설치 없이 앱 안의 버튼 한 번으로 필요한 파일만 받아 바로 사용할 수 있습니다.

- **지원 플랫폼**: Windows 11 (x64) · macOS (Apple Silicon `arm64`, `13.0+`) · Android (폰/태블릿 `arm64-v8a`) · Meta Quest 2 / 3 / 3S / Pro (VR `arm64-v8a`)
- **주요 특징**: 원문+번역 동시 표시, 기존 `.srt` 자동 감지·재활용, SRT 파일 저장, 외부 OpenAI 호환 API 연결
- **코덱 한계**:
  - **Windows / macOS**: MP4 · MKV · AVI · WMV 등 대부분의 영상·음성 포맷 지원 (DRM 보호 영상 제외)
  - **Android / Meta Quest**: MP4 · MKV · WebM 등 표준 포맷(H.264/HEVC, AAC/MP3/Opus/FLAC) 지원 (Quest 2: 4K~6K H.264/HEVC·일부 8K / Quest 3·3S: 8K HEVC·AV1 포함) · **미지원/제한**: AVI · WMV · FLV 파일, DTS · TrueHD · WMA(일부 기기의 AC-3/E-AC-3) 음성, DRM 보호 영상

<p align="center">
  <img src="docs/screenshots/macos-main.png" alt="SnapSubPlayer macOS 실행 화면" width="760" />
</p>

---

## 빠른 시작

### Windows 11
1. 릴리스에서 `SnapSubPlayer-v<버전>-win-x64.zip`을 받아 압축을 풉니다.
2. `SnapSubPlayer.exe`를 실행합니다.
3. 상단 **[자동 설치 / 다운로드]** 버튼을 눌러 필요한 런타임과 모델을 한 번에 받습니다.
4. 영상 파일을 창으로 끌어다 놓거나 **[영상 열기]**를 눌러 재생합니다.

### macOS (Apple Silicon)
1. 릴리스에서 `SnapSubPlayer-v<버전>-macos-arm64.dmg`를 열어 `SnapSubPlayer.app`을 `Applications` 폴더로 옮깁니다 (`.zip`도 동일).
2. 최초 실행 시 보안 경고가 뜨면 터미널에서 아래 명령을 한 번 실행합니다:
   ```bash
   xattr -cr SnapSubPlayer.app
   ```
3. `SnapSubPlayer.app`을 실행하고 상단 **[자동 설치 / 다운로드]** 버튼을 누릅니다.
   - Homebrew가 설치되어 있으면 `mpv` / `ffmpeg`도 자동으로 설치됩니다.
4. 영상 파일을 열어 재생합니다.

### Android (폰 / 태블릿)
1. 릴리스에서 `SnapSubPlayer-v<버전>-android-arm64.apk`를 받아 설치합니다.
2. 상단 **설정(⚙)**에서:
   - **음성 언어**를 고릅니다 (기본 `자동 감지`, 동아시아 언어 우선 정렬)
   - 번역이 필요하면 **외부 / Tailscale 번역 API** 주소(`llama-server`, Ollama 등)를 입력하고 **연결 테스트**를 누릅니다 (여러 모델이 있으면 팝업에서 선택).
3. 홈 화면에서 **기기 비디오 목록** / **파일 직접 선택**으로 폰 내 영상을 열거나, **`+`** 버튼으로 NAS(SMB2/3 · WebDAV, Tailscale IP 포함)를 추가해 영상을 재생합니다.
   - 필요한 음성 인식 모델은 첫 재생 시 자동으로 내려받거나 설정의 **모델 미리 받기**로 미리 받아둘 수 있습니다.

### Meta Quest (Quest 2 / 3 / 3S / Pro)
> 일반 Android용과 **동일한 단일 APK**를 사이드로드해 사용합니다.

1. **최초 1회 — 개발자 모드 활성화** (사이드로드 필수)
   - 웹 브라우저에서 [Meta Horizon 개발자 대시보드](https://developers.meta.com/horizon/)에 Quest와 **동일한 Meta 계정**으로 로그인합니다.
   - **새 단체(Organization)**를 생성하고 본인 계정을 등록한 뒤, **2단계 인증(2FA)** 또는 **결제 카드 등록**으로 개발자 인증을 완료합니다. (이 과정을 거쳐야 앱에 개발자 모드 메뉴가 열립니다.)
   - 스마트폰의 **Meta Horizon 앱**을 열고 연결된 Quest를 선택한 뒤, **헤드셋 설정 → 개발자 모드(Developer Mode)**를 켭니다. 필요 시 헤드셋을 재시작합니다.
2. **APK 설치 (사이드로드)**
   - Quest를 PC/Mac에 USB-C 데이터 케이블로 연결하고, 헤드셋 안에 뜨는 **USB 디버깅 허용** 팝업에서 **허용**("항상 허용" 권장)을 선택합니다.
   - 아래 명령 또는 SideQuest / Meta Quest Developer Hub로 설치합니다:
     ```bash
     adb install -r SnapSubPlayer-v<버전>-android-arm64.apk
     ```
3. **실행 및 VR 시청**
   - Quest **앱 라이브러리 → 오른쪽 상단 필터 → 알 수 없는 출처(Unknown Sources)**에서 **SnapSubPlayer**를 실행합니다.
   - 상단 **`VR 모드`** 칩이 켜진 상태에서 NAS 또는 기기 내 영상을 열면 몰입형 VR 플레이어로 바로 진입합니다.

---

## 주요 기능

### 데스크톱 (Windows · macOS)
- **자동 숨김 모던 플레이어**: `mpv` + `ModernZ` OSC 기반으로 마우스를 움직일 때만 컨트롤 바가 나타납니다.
- **기존 자막 자동 감지 & 페어 저장**: 같은 폴더의 `<영상명>.srt` / `<영상명>.<언어>.srt`가 있으면 즉시 불러와 미리보기로 보여주고, 번역 저장 시 두 파일을 함께 저장합니다.
- **빈 구간 자동 채우기**: 영상을 건너뛰며 봐도 유휴 시간에 빈 구간을 자동으로 채워 온전한 전체 SRT 자막을 만들 수 있습니다 (`전체 자동 채우기` / 커버리지 `%` 표시).
- **자막 검색 · 편집 · 일괄 수정**: 통합 검색과 필터(`전체` / `미번역` / `편집됨`), 일시 정지 중 인라인 편집, 같은 문구 일괄 수정 확인, 미저장 편집 보호를 지원합니다.
- **원문으로 재번역 & 규칙 바로 등록**: 기존 `.srt`도 필요할 때만 번역 서버를 띄워 재번역할 수 있고, 수정한 짧은 구절을 용어집이나 오인식 교정 규칙으로 바로 등록할 수 있습니다.
- **외부 API 연결**: 내장 번역 모델 대신 별도 `llama-server` / Ollama / LM Studio / 원격 OpenAI 호환 API에 연결할 수 있습니다.
- **프로필 & 용어집 호환**: 기존 `Kotoba-Whisper-CLI`의 `translation-profiles.json`을 그대로 가져올 수 있습니다.

#### `mpv` 재생 중 단축키
| 단축키 | 동작 |
| --- | --- |
| `Alt+B` | 원문 + 번역 동시 표시(Bilingual) ON/OFF |
| `Alt+S` | 번역 말투 전환 (`존댓말` → `반말` → `완전 반말`) |
| `Alt+=` / `Alt+-` | 자막 크기 크게 / 작게 (`20..=60`) |
| `Alt+E` | 현재까지 추출·번역된 자막을 `.srt`(원문 포함 시 `.<lang>.srt` 함께)로 저장 |

### Android (폰 · 태블릿)
- **기기 내 비디오 & NAS 읽기 전용 재생**: 폰 저장소(`MediaStore` 목록 / 권한 없는 파일 직접 선택)와 NAS(SMB2/3 · WebDAV, LAN · Tailscale IP)를 모두 지원하며, NAS는 보안을 위해 **읽기 전용**으로 접근합니다. 서버 추가·편집·삭제와 뒤로가기 폴더 이동을 지원합니다.
- **이어서 재생 & 최근 재생 관리**: 재생 위치를 자동 저장해 다시 열면 이어서 재생하며, 상단 **`처음부터`** 버튼과 최근 재생 개별 삭제(`×`)·`전체 지우기`를 제공합니다.
- **끊김 적은 실시간 자막**: 음성 인식과 번역을 분리해 처리하고, 번역 사용 시 첫 번역 자막이 도착할 때까지 잠시 대기(`바로 재생`으로 즉시 시작 가능)하며 좌상단에 진행 상태 배지를 표시합니다. 한국어 등 동일 언어 영상은 번역을 자동으로 생략합니다.
- **몰입형 시청 & 자막 조정**: 전체화면 시스템 바 자동 숨김, 다른 앱 전환(`ON_PAUSE`) 시 자동 일시정지, 재생 화면 상단 `A-`/`A+` · `▼`/`▲`로 크기와 수직 위치를 즉시 조정할 수 있습니다.
- **자동 캐시 & SRT 내보내기**: 처리한 자막과 구간을 앱 내부에 자동 보관해 재오픈 시 즉시 재활용하고, 빈 구간만 이어서 인식합니다. 재생 화면 상단 **`⬇ SRT`** 또는 홈 화면 최근 재생 카드의 **`⬇`** 버튼으로 `Download/SnapSubPlayer/`(`.srt` + `.<언어>.srt` 페어)나 원하는 폴더에 내보낼 수 있습니다. 최근 재생 카드의 자막 삭제 아이콘이나 SRT 팝업의 **`캐시 삭제`** 버튼으로 영상별 캐시만 삭제할 수 있으며, 설정에서 언어를 바꾸면 불일치 캐시를 자동으로 비우고 새로 인식합니다. (설정 화면은 자동 저장됩니다.)
- **프로필 & 용어집 가져오기**: 데스크톱/Kotoba의 `translation-profiles.json`을 불러와 고유명사·교정 규칙·필터를 그대로 적용합니다.

### Meta Quest VR (Quest 2 / 3 / 3S / Pro)
- **단일 APK 하이브리드 구조**: 2D 패널 화면(홈·NAS·설정)과 몰입형 OpenXR VR 플레이어를 한 앱에서 매끄럽게 전환하며, 재생 위치와 자막 설정이 자동 유지됩니다.
- **다양한 VR / 3D 포맷 & 파일명 자동 감지**: **투영**(`180°` / `360°` / `어안 180°·190°·200°` / `평면 극장`) × **입체**(`SBS L/R` / `SBS R/L` / `TB` / `모노 2D`) 2축 독립 조합을 지원하며, `MKX200`, `RF52`, `360_TB`, `HSBS` 등 파일명 태그를 자동으로 인식합니다.
- **컴포지터 직결 HQ 화질**: `180°`/`360°`/`평면` 영상은 디코더 실제 해상도(최대 8K)를 OpenXR 컴포지터(`Equirect2`/`Quad`)와 자동 동기화해 이중 리샘플링 없이 표시하고, Meta 자동 필터·4-tap 슈퍼샘플링 & MQSR 샤프닝(`화질: 자동 / 모아레 억제 / 균형 / 선명하게`)과 성능 힌트(`SUSTAINED_HIGH`)를 적용합니다.
- **레이저 포인터 VR OSC & 화면 이동**: 자막과 분리된 선명한 전용 `Quad` 레이어로 자막을 띄우고(기본 거리 `3.5m`, `1.5m~8.0m` 조절 · `양안 / 오른눈 / 왼눈` 단안 표시 전환 및 저장), **오른쪽 트리거**로 인터랙티브 OSC를 호출하거나 **오른쪽 그립을 누른 채** 화면을 상하·좌우로 잡아서 이동할 수 있습니다. 핸드 트래킹 사용 시 제스처 실행 직후 시선 상단에 간단한 도움말 툴팁을 표시합니다.

#### Quest Touch 컨트롤러 단축키
| 버튼 / 스틱 | 동작 |
| --- | --- |
| **오른쪽 트리거** | OSC 열기 / 버튼·탐색 바 클릭 (바깥 클릭 시 닫기) |
| **오른쪽 그립 (누른 채 이동)** | 화면 상하·좌우 잡아서 이동 (누워서 보기 지원) |
| **A** / **B** | 재생·일시정지 / VR 나가기 (2D 목록 복귀) |
| **X** / **왼쪽 스틱 클릭** | 투영 방식 전환 / 입체 배치 전환 |
| **Y** 또는 **오른쪽 스틱 클릭** | 정면 맞춤 (시점 리센터) |
| **오른쪽 / 왼쪽 스틱 좌·우** | `±10초` / `±60초` 탐색 |
| **오른쪽 / 왼쪽 스틱 상·하** | 자막 높이(`-35°~+10°`) / 자막 거리(`1.5m~8.0m`) |
| **왼쪽 그립** | 원문 + 번역 병기 ON/OFF |

#### 핸드 트래킹 제스처 (컨트롤러 없이 오른손 조작)
> Touch 컨트롤러를 내려놓으면 자동으로 핸드 트래킹 모드로 전환됩니다. (손바닥을 얼굴 쪽으로 향한 엄지+검지 핀치는 Meta 시스템 메뉴용으로 무시됩니다.)

| 제스처 | 동작 |
| --- | --- |
| **오른손 엄지+검지** 짧게 핀치 | OSC 열기 / 버튼·탐색 바 클릭 (바깥 핀치 시 닫기) |
| **오른손 엄지+검지** 핀치 후 좌/우 튕기기 *(OSC 닫힘)* | `-60초` / `+60초` 탐색 |
| **오른손 엄지+중지** 짧게 핀치 | 재생 · 일시정지 |
| **오른손 엄지+중지** 핀치한 채 이동 | 화면 상하·좌우 잡아서 이동 (누워서 보기 지원) |

---

## 기술 구조 및 상세 사양

### 데스크톱 아키텍처
- **음성 인식(CPU)**: `tinyasr` (VRAM 0 MB, 기본 `4s/2s` 슬라이딩 윈도우 + `Silero VAD` + `tinylid` 78개 언어 자동 감지 + TinyASR 38개 모델 팩)
- **번역(GPU / API)**: 내장 `llama-server` + `Hy-MT3` (7B / 1.8B / 30B-A3B, Windows CUDA 12.4 / macOS arm64 Metal) 또는 외부 OpenAI 호환 API (`/v1` 자동 정규화, `/v1/models` → `/health` 연결 테스트, `SNAPSUB_API_KEY` 환경 변수 지원)
- **선행 디코딩 & 탐색 복구**: 시청 위치보다 앞서 추출·번역을 완료하고, 건너뛰기(seek) 시 `Debounce + Generation 취소 + Pre-roll(-4s) + 2단계 패스트 스타트`로 빠르게 복구합니다.
- **플레이어 OSC**: `ModernZ` (`v0.3.3`, LGPL-2.1) 자동 설치 및 독립 설정 (`runtime/mpv-config/`)
- **Windows 자동 설치 항목**: `ffmpeg`(PATH 또는 `runtime/ffmpeg/` 재사용), `mpv`, `ModernZ OSC`, `llama-server (CUDA 12.4)`, `Silero VAD`, `tinylid`, `TinyASR`, `Hy-MT3`
- **macOS 자동 설치 항목**: `llama-server (arm64 Metal)`, `ModernZ OSC`, `Silero VAD`, `tinylid`, `TinyASR`, `Hy-MT3` (`mpv` / `ffmpeg`는 Homebrew가 있을 때 자동 `brew install`)

### Android 아키텍처 & 보안
- **공유 코어**: `crates/snapsub-core` (TinyASR, SRT 캐시, 언어 매핑, OpenAI 호환 번역 클라이언트, 번역 프로필/용어집)
- **JNI 브리지**: `crates/snapsub-android` (비동기 번역 워커 분리, 커버 구간 스킵 및 점프, 부분 캐시 복원·내보내기, 프로필 파싱)
- **스트리밍 & 오디오**: AndroidX **Media3 (ExoPlayer)** + 내장 로컬 HTTP Range 프록시 + `MediaExtractor` / `MediaCodec` 16 kHz PCM 추출
- **NAS 클라이언트**: SMB2/3 (`smbj`) 및 WebDAV (`OkHttp` + `Range` 스트리밍) 읽기 전용 구현
- **Meta Quest VR 렌더러**: Khronos OpenXR `1.0` (`openxr_loader_for_android`) + OpenGL ES 3.0, `XR_KHR_android_surface_swapchain`, `XR_KHR_composition_layer_equirect2`, `XR_FB_composition_layer_settings`, `XR_META_automatic_layer_filter`, `XR_FB_swapchain_update_state_android_surface`, `XR_FB_composition_layer_image_layout`, `XR_EXT_performance_settings`, `XR_EXT_hand_tracking`, `XR_FB_hand_tracking_aim`, 자막/OSC/툴팁 전용 `XrCompositionLayerQuad` 레이어
- **보안 저장**: `android:allowBackup="false"`, NAS 자격증명 및 API Key **AndroidKeyStore AES-256-GCM 암호화** 저장

### 데이터 저장 위치
| 플랫폼 | 기본 경로 | 포터블 / 기타 |
| --- | --- | --- |
| Windows 11 | `%LOCALAPPDATA%\SnapSubPlayer` | `.exe` 옆에 `.portable` 파일이나 `runtime/`·`models/` 폴더가 있으면 포터블 모드 (`SNAPSUB_HOME` 지정 가능) |
| macOS | `~/Library/Application Support/SnapSubPlayer` | `.app` 옆에 `.portable` 파일이나 `runtime/`·`models/` 폴더가 있으면 포터블 모드 (`SNAPSUB_HOME` 지정 가능) |
| 프로필 (데스크톱) | `config/translation-profiles.json` | `.gitignore` 제외, `profiles` 배열/맵, UTF-8 BOM, `instruction` / `terms` / `corrections` / `subtitle_filters` 스키마 호환 |
| Android 모델 | 앱 내부 `files/models/tinyasr/` | `.gz` 자동 다운로드 및 압축 해제 |
| Android 자막 캐시 | 앱 내부 `files/subtitles/<해시>/` | 원문/번역 `.srt` + `meta.json` (정확한 처리 구간 `covered`), 설정에서 용량 확인 및 초기화 가능 |
| Android 프로필 | 앱 내부 `files/config/translation-profiles.json` | 데스크톱과 동일 스키마 |

---

## CLI 사용법 (데스크톱)

Windows는 `target\release\snapsub.exe`, macOS는 `SnapSubPlayer.app/Contents/MacOS/snapsub` (또는 `./scripts/setup-macos.sh`)로 실행합니다.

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

---

## 소스 빌드 · 패키징 · 릴리스

### 데스크톱 빌드 & 테스트
Rust toolchain (Windows는 `stable-x86_64-pc-windows-msvc` 및 MSVC Build Tools)이 필요합니다.

```powershell
cargo test
cargo build --release
```

산출물:
- `target\release\SnapSubPlayer.exe` (네이티브 GUI)
- `target\release\snapsub.exe` (CLI)

### Android 로컬 빌드
JDK 17, Android SDK 35, NDK `27.2.12479018`, CMake `3.22.1`, `cargo-ndk`, `aarch64-linux-android` 타깃이 필요합니다.

```bash
cargo ndk -t arm64-v8a --platform 26 -o android/app/src/main/jniLibs build -p snapsub-android --release --locked
cd android && gradle assembleDebug
```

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

### GitHub Actions
- **CI** ([ci.yml](.github/workflows/ci.yml)): 수동 실행(`workflow_dispatch`) 시 `windows-latest` 테스트와 `macos-latest` (Apple Silicon) 테스트·릴리스 빌드·`.app`/`.dmg` 패키징을 검증합니다.
- **Android Build** ([android.yml](.github/workflows/android.yml)): 수동 실행(`workflow_dispatch`) 시 `SnapSubPlayer-android-arm64-debug.apk` 아티팩트를 생성합니다.
- **Release** ([release.yml](.github/workflows/release.yml)): `v*` 태그를 푸시하면 Windows x64 `.zip` + macOS arm64 `.dmg`/`.zip` + Android arm64 `.apk` 및 `.sha256`을 병렬 빌드해 GitHub Release에 업로드합니다. `android-v*` 태그를 푸시하면 서명된 Android / Meta Quest `.apk`만 빌드·게시하며 기존 데스크톱 `Latest` 릴리스는 유지합니다 (`workflow_dispatch` 지원).

```powershell
git tag v0.2.0
git push origin v0.2.0
```

---

## 라이선스

GNU General Public License v3.0 or later ([LICENSE](LICENSE)). 제3자 고지는 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)를 참고하세요.
