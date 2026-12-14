# MobaTerm (Rust)

MobaXterm 스타일 UI의 SSH/SFTP 데스크톱 터미널을 Rust로 다시 작성한 버전입니다.
Electron 버전(설치파일 118MB)과 달리 네이티브 바이너리 하나로 동작합니다.

## 구성

- GUI: egui/eframe (glow 렌더러, GPU 가속)
- 터미널 에뮬레이션: alacritty_terminal (VT 파서, 스크롤백, 선택)
- SSH: russh (비밀번호·개인키·SSH 에이전트·키보드 대화형/2FA)
- SFTP: russh-sftp (업로드·다운로드·폴더 생성·이름 변경·삭제)
- 비밀번호 저장: OS 보안 저장소 (Windows 자격 증명 관리자 / macOS Keychain / Linux Secret Service)
- 호스트 키: SHA256 지문 확인, 변경 시 경고, known_hosts 저장

## 최적화

- 릴리스 프로필: `opt-level=3`, fat LTO, `codegen-units=1`, `panic=abort`, 심볼 스트립
- 터미널 렌더링: 같은 색상의 연속 셀을 하나의 텍스트 런으로 묶어 그리기 호출 최소화
- SSH 데이터는 채널로 UI 스레드에 전달, 변경 시에만 다시 그림 (유휴 시 CPU 0%)
- tokio 워커 2개로 제한

## 빌드

빌드 전에 Pretendard 폰트 파일 2개를 `assets/`에 넣어야 합니다 (바이너리라 저장소에 포함하지 않음).
[Pretendard 릴리스](https://github.com/orioncactus/pretendard/releases)에서 받아
`assets/Pretendard-Regular.otf`, `assets/Pretendard-Bold.otf`로 저장하세요.

```bash
cargo build --release
```

Windows 크로스컴파일 (Linux에서):

```bash
rustup target add x86_64-pc-windows-gnu
# mingw-w64 설치 필요
cargo build --release --target x86_64-pc-windows-gnu
```

## 기능

- 세션 폴더/검색/복제/최근 세션, 빠른 연결 (`user@host:port`)
- 탭 터미널 + SFTP 브라우저 동시 표시
- 명령 매크로, 포트 확인, DNS 조회, SSH 키 생성 (Ed25519/RSA 4096)
- 터미널 테마(어둡게/밝게), 글자 크기, 스크롤백 설정
- 마우스 선택 후 Ctrl+C 복사 (선택 없으면 실행 중단), Ctrl+Shift+C/V 복사·붙여넣기, 우클릭 메뉴(복사/이 줄 복사/붙여넣기), 더블클릭 단어 선택, 트리플클릭 한 줄 선택, Ctrl+Shift+L 커서 줄 복사, Shift+방향키 키보드 선택, 스크롤백 탐색

## 제한

- RDP/VNC/X11/Telnet/Serial 미지원
- ProxyJump/포트 포워딩 UI 미지원
- SFTP 폴더 삭제는 비어 있는 폴더만 가능
- 코드 서명 없음 (Windows SmartScreen 경고 가능)
