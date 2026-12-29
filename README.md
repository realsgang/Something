<p align="center"><img src="assets/logos/logo.png" alt="Something 로고: 돋보기가 있는 주황색 폴더" width="160"></p>

<h1 align="center">Something</h1>

<p align="center"><strong>입력하는 속도 그대로, 컴퓨터의 모든 파일을 찾습니다.</strong></p>

<p align="center">
  <a href="https://github.com/realsgang/Something/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/realsgang/Something/ci.yml?branch=main&label=CI&logo=github" alt="CI"></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-0078D4" alt="지원 환경: Windows | macOS | Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-4c1" alt="라이선스: GPL-3.0"></a>
</p>

<p align="center">
  <a href="#다운로드">다운로드</a> ·
  <a href="#주요-기능">주요 기능</a> ·
  <a href="docs/user-guide.md">사용 설명서</a> ·
  <a href="#개발">개발</a>
</p>

Something은 Windows, Linux, macOS에서 쓰는 무료 오픈 소스 파일 검색 프로그램입니다.
[Everything](https://www.voidtools.com/)과 비슷한 방식이며 Rust로 만들었습니다. 드라이브의 모든 파일과
폴더를 한 번 색인해 저장해 두고, 글자를 입력할 때마다 수백만 개 항목을 바로 걸러 냅니다.

Something은 [Pierruno](https://pierruno.dev/)의 [Anything](https://github.com/PierrunoYT/Anything)을
수정한 버전(포크)으로, 2026-12-29부터 변경했습니다. 이름과 설정, 색인 폴더가 따로 있어서 두 프로그램을
함께 설치해 쓸 수 있습니다.

<p align="center"><img src="docs/media/something-hero.png" alt="보허를 입력해 보험금 청구서 등을 찾은 Something 메인 창"></p>

<p align="center"><sub>글자를 다 치지 않고 <code>보허</code>까지만 입력해도 <code>보험금</code>을 찾습니다. (예시 파일로 찍은 화면)</sub></p>

## 주요 기능

- **모든 드라이브를 검색창 하나로.** 결과를 이름, 경로, 크기, 날짜로 정렬합니다.
- **한글에 맞춘 검색.** 초성(`ㅂㅎㄱ`)만 치거나 글자를 다 치지 않아도(`보허`) `보험금`을 찾습니다.
- **빠른 검색창 (Windows).** 어디서나 **Alt+Space**를 누르면 작은 검색창이 뜹니다. 프로그램과 이름이
  가까운 파일을 먼저 보여주고, **Alt+Enter**로 웹을 검색합니다. 검색 엔진이 구글이면 입력하는 동안 예상
  검색어도 보여줍니다. 이를 위해 입력한 말이 구글로 전송되며, 설정에서 끌 수 있습니다. 메인 창을 닫아도
  Something은 알림 영역에서 계속 실행됩니다.
- **빠른 NTFS 인덱싱 (Windows).** **⚡ 빠른 NTFS 인덱싱**을 켜면 관리자 권한을 가진 작은 도우미가
  드라이브의 마스터 파일 테이블(MFT)을 직접 읽어 드라이브 하나를 몇 초 만에 색인합니다. 메인 창에는 관리자
  권한이 필요 없으며, 도우미를 쓰지 않으면 폴더를 병렬로 훑어 색인합니다.
- **바로 시작.** 색인을 디스크에 저장해 두고 백그라운드에서 새로 고칩니다.
- **실시간 반영 (Windows).** Something이 실행되는 동안 새로 만들거나 바꾸거나 지운 파일이 보통 1~2초 안에
  결과에 나타납니다. 다시 색인하거나 관리자 권한을 줄 필요가 없습니다.
- **Everything 방식의 검색어.** 필터, 와일드카드, 연산자를 함께 쓸 수 있습니다.

  | 검색어 | 찾는 것 |
  | --- | --- |
  | `ext:pdf 청구서` | 이름에 "청구서"가 있는 PDF |
  | `size:>100mb` | 100MB보다 큰 파일 |
  | `dm:today` | 오늘 수정한 파일 |
  | `folder:src` | 이름에 `src`가 있는 폴더 |
  | `ㅂㅎㄱ` 또는 `보허` | `보험금`: 초성, 또는 아직 입력 중인 이름 |
  | `보고서 !초안` | "보고서"는 있고 "초안"은 없는 이름 |
  | `jpg\|png` | 둘 중 하나 |
  | `regex:^\d{4}-` | 정규식과 일치하는 이름 |

- **미리보기와 편집.** 텍스트 파일은 창 안에서 바로 고칠 수 있습니다. Ctrl+S로 저장하며 인코딩과 줄바꿈
  방식은 그대로 유지합니다. 이미지, 16진수 내용, 폴더 목록도 미리 볼 수 있습니다.
- **파일 작업.** 열기, 폴더에서 보기, 속성, 경로 복사, 외부 편집기로 열기를 할 수 있습니다.
- **한국어와 영어, 밝은 테마와 어두운 테마.** 시스템 설정을 따르거나 설정에서 고릅니다.

## 지원 환경

| | Windows | Linux | macOS |
| --- | :---: | :---: | :---: |
| 폴더 탐색 색인 | ✓ | ✓ (`/`부터) | ✓ (`/`부터) |
| 빠른 NTFS 인덱싱 | ✓ | | |
| 실시간 반영 | ✓ | | |
| 빠른 검색창 | ✓ | | |
| 속성 창 | ✓ | | |
| 검색, 미리보기, 편집 | ✓ | ✓ | ✓ |

## 성능

원본 Anything에서 잰 값입니다. 드라이브 7개에 파일 1,300만 개가 있는 컴퓨터에서 관리자 권한 없이 쟀습니다.

| 작업 | 시간 / 크기 |
| --- | --- |
| 항목 420만 개인 SSD의 폴더 탐색 | 18.7초 |
| 그 드라이브의 색인을 저장된 파일에서 불러오기 | 0.35초 |
| 보통의 검색 | 7~90ms |
| 1,300만 개 전체를 조건 없이 표시 | 35ms |
| 메모리 사용량 | 약 1.6GB |

## 다운로드

[릴리즈 페이지](https://github.com/realsgang/Something/releases/latest)에서 최신 버전을 받으세요.
릴리즈마다 환경별 설치 파일(`something-vX.Y.Z-<platform>`)과, 받은 파일이 온전한지 확인하는
`SHA256SUMS` 파일이 있습니다.

| 환경 | 파일 | 설치 방법 |
| --- | --- | --- |
| Windows 10/11 (x64) | `something-vX.Y.Z-windows-x64-setup.exe` | 실행합니다. 기본은 모든 사용자용 설치이고 관리자 권한을 한 번 묻습니다. 현재 사용자만 쓰도록 고르면 묻지 않습니다. 시작 메뉴에 추가되며, 제거는 Windows의 **설정 → 앱**에서 합니다. |
| macOS 11 이상 (Apple 실리콘, Intel) | `something-vX.Y.Z-macos-universal.dmg` | 열어서 **Something**을 **응용 프로그램**으로 끌어다 놓습니다. |
| Debian, Ubuntu (x64) | `something-vX.Y.Z-linux-x64.deb` | `sudo apt install ./something-vX.Y.Z-linux-x64.deb` |
| Fedora, openSUSE (x64) | `something-vX.Y.Z-linux-x64.rpm` | `sudo dnf install ./something-vX.Y.Z-linux-x64.rpm`, openSUSE에서는 `sudo zypper install --allow-unsigned-rpm ./something-vX.Y.Z-linux-x64.rpm` |

Linux 패키지에는 glibc 2.35 이상이 필요합니다. Ubuntu 22.04, Debian 12, Fedora 36, openSUSE Leap 15.6과
그 이후 버전입니다. Linux에서 명령 이름은 `something`이고, 데스크톱의 앱 메뉴에도 나타납니다.

설치 파일에는 아직 코드 서명이 없습니다.

- **Windows:** SmartScreen이 알 수 없는 게시자라고 경고할 수 있습니다. **추가 정보 → 실행**을 누르세요.
  **빠른 NTFS 인덱싱**은 모든 사용자용으로 설치했을 때만 쓰세요. 이 기능은 `Something.exe`를 관리자
  권한으로 실행하는데, 현재 사용자용으로 설치하면 다른 프로그램이 그 파일을 미리 바꿔치기할 수 있습니다.
  업데이트해도 설치 방식은 유지됩니다. 바꾸려면 먼저 Something을 제거하세요.
- **macOS:** 처음 실행할 때 Gatekeeper가 막습니다.
  `xattr -d com.apple.quarantine /Applications/Something.app`을 실행하거나
  **시스템 설정 → 개인정보 보호 및 보안**에서 허용하세요.

## 직접 빌드하기

소스에서 빌드하려면 최신 안정 버전의 [Rust](https://rustup.rs/)가 필요합니다.

**Windows**

```powershell
cargo build --release
.\target\release\Something.exe
```

상태 표시줄의 **⚡ 빠른 NTFS 인덱싱**을 누르면 MFT 색인으로 바뀝니다. 도우미를 실행하기 위해 관리자 권한을
한 번 묻습니다.

**Linux**에는 Wayland와 xkbcommon 개발 파일이 필요합니다(Debian/Ubuntu:
`sudo apt install pkg-config libwayland-dev libxkbcommon-dev`). **macOS**에는 더 필요한 것이 없습니다.

```sh
cargo build --release
./target/release/Something
```

## 문서

- [사용 설명서](docs/user-guide.md): 창, 검색 문법, 편집, 단축키, 설정
- [구조](docs/architecture.md)(영어): 색인 구조, MFT 읽기, 검색 엔진
- [변경 기록](CHANGELOG.md)(영어)
- [진행 기록](progress.md)

## 개발

변경은 `main`에 바로 커밋하며, 수정 하나에 커밋 하나를 씁니다. Pull request나 리뷰는 필요하지 않습니다.

올리기 전에 CI와 같은 검사를 실행하세요.

```powershell
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny check
```

커밋하지 않은 변경까지 포함해 CI의 Linux, macOS 검사를 [Daytona](https://www.daytona.io/docs)
샌드박스에서 실행할 수 있습니다(`DAYTONA_API_KEY` 설정 필요).

```powershell
pip install -r tools/daytona/requirements.txt
python tools/daytona/ci.py           # 또는: linux, macos; --keep은 샌드박스를 남겨 둡니다
```

Ctrl+C를 누르면 검사를 멈추고 샌드박스를 지웁니다(`--keep`이면 남겨 둡니다). `--macos-region`으로 예약한
Mac의 지역을 고르며, 지역 목록은 `mac_models.catalog()`로 볼 수 있습니다.

macOS 샌드박스는 Daytona 조직이 예약한 Mac에서 실행됩니다. 예약(또는 자동 예약)이 없으면
`NO_ACTIVE_RESERVATION` 오류로 실패합니다.

실제 드라이브로 속도를 재려면 다음과 같이 합니다.

```powershell
$env:SOMETHING_BENCH_ROOT = "D:\"; cargo test --release bench_real_drive -- --ignored --nocapture
```

CI([`.github/workflows/ci.yml`](.github/workflows/ci.yml))는 Windows(디버그와 릴리스), Linux, macOS에서
빌드와 코드 검사, 테스트를 하고, `cargo deny`(정책은 [`deny.toml`](deny.toml))와 `cargo audit`으로 의존성을
검사합니다. 올린 것이 없어도 새 보안 권고를 알 수 있도록 매주 한 번 실행됩니다. 외부 액션은 커밋 SHA로
고정하며, 액션과 `Cargo.lock`의 크레이트는 Dependabot이 최신으로 유지합니다.

### 릴리즈하기

버전은 [유의적 버전 2.0.0](https://semver.org/lang/ko/spec/v2.0.0.html)을 따릅니다.

1. `CHANGELOG.md`의 `[Unreleased]` 항목을 `## [X.Y.Z] - YYYY-MM-DD`로 옮기고 `Cargo.toml`의 `version`을
   `X.Y.Z`로 바꾼 뒤 커밋해서 올립니다.
2. 그 커밋에 태그를 붙여 올립니다.
   `git tag -a vX.Y.Z -m "Something vX.Y.Z"; git push origin vX.Y.Z`

태그를 올리면 [`.github/workflows/release.yml`](.github/workflows/release.yml)이 실행됩니다. 태그가
`Cargo.toml`과 맞는지 확인하고, 설치 파일을 만들어 `SHA256SUMS`와 함께 GitHub 릴리즈로 공개합니다. 릴리즈
설명은 변경 기록의 해당 버전 내용입니다. `-`가 든 버전(`1.0.0-rc.1`)은 최신 릴리즈가 아니라 시험판으로
공개됩니다. Linux 패키지에서는 이를 `1.0.0~rc.1`로 적으며, 패키지 관리자는 이것을 `1.0.0`보다 앞선 버전으로
봅니다.

설치 파일의 원본은 `packaging/`(Inno Setup 스크립트, macOS `Info.plist`, Linux `.desktop` 파일)과
`Cargo.toml`(`[package.metadata.deb]`, `[package.metadata.generate-rpm]`)에 있습니다. 워크플로를 직접
실행하면(**Actions → Release → Run workflow**) 공개하지 않고 설치 파일만 만듭니다.

## 라이선스

Something은 자유 소프트웨어이며 [GNU General Public License v3.0 이상](LICENSE)을 따릅니다. 어떠한 보증도
제공하지 않습니다. 자세한 내용은 [LICENSE](LICENSE)를 보세요.
