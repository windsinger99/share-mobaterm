use crate::model::{AuthMethod, SessionConfig};
use russh::client::{self, KeyboardInteractiveAuthResponse};
use russh::{ChannelMsg, CryptoVec};
use russh_sftp::client::SftpSession;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot};

#[derive(Clone, Debug)]
pub struct SftpEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: u32,
}

pub enum UiEvent {
    Log(String),
    Connected,
    Data(Vec<u8>),
    Closed(String),
    Error(String),
    HostKeyPrompt {
        fingerprint: String,
        changed: bool,
        responder: oneshot::Sender<bool>,
    },
    AuthPrompt {
        name: String,
        instructions: String,
        prompts: Vec<(String, bool)>,
        responder: oneshot::Sender<Vec<String>>,
    },
    SftpList {
        path: String,
        entries: Vec<SftpEntry>,
    },
    SftpDone(String),
    SftpError(String),
}

pub enum SftpCmd {
    List(String),
    Upload(PathBuf, String),
    Download(String, PathBuf),
    Mkdir(String),
    Rename(String, String),
    Delete(String, bool),
}

pub struct ConnHandles {
    pub input: mpsc::UnboundedSender<Vec<u8>>,
    pub resize: mpsc::UnboundedSender<(u32, u32)>,
    pub sftp: mpsc::UnboundedSender<SftpCmd>,
    pub disconnect: mpsc::UnboundedSender<()>,
}

struct Handler {
    host_key: String,
    known_hosts: HashMap<String, String>,
    events: crossbeam_channel::Sender<UiEvent>,
    ctx: egui::Context,
}

#[async_trait::async_trait]
impl client::Handler for Handler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::key::PublicKey,
    ) -> Result<bool, Self::Error> {
        let fingerprint = format!("SHA256:{}", server_public_key.fingerprint());
        match self.known_hosts.get(&self.host_key) {
            Some(saved) if saved == &fingerprint => Ok(true),
            saved => {
                let changed = saved.is_some();
                let _ = self.events.send(UiEvent::Log(format!(
                    "호스트 키 확인 필요: {fingerprint}"
                )));
                self.ctx.request_repaint();
                let (tx, rx) = oneshot::channel();
                let _ = self.events.send(UiEvent::HostKeyPrompt {
                    fingerprint,
                    changed,
                    responder: tx,
                });
                self.ctx.request_repaint();
                Ok(rx.await.unwrap_or(false))
            }
        }
    }
}

pub struct ConnectParams {
    pub config: SessionConfig,
    pub password: String,
    pub passphrase: String,
    pub known_hosts: HashMap<String, String>,
    pub cols: u32,
    pub rows: u32,
}

pub fn spawn_connection(
    rt: &tokio::runtime::Runtime,
    params: ConnectParams,
    events: crossbeam_channel::Sender<UiEvent>,
    ctx: egui::Context,
) -> ConnHandles {
    let (input_tx, input_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (resize_tx, resize_rx) = mpsc::unbounded_channel::<(u32, u32)>();
    let (sftp_tx, sftp_rx) = mpsc::unbounded_channel::<SftpCmd>();
    let (disc_tx, disc_rx) = mpsc::unbounded_channel::<()>();
    rt.spawn(async move {
        if let Err(e) = run(params, events.clone(), ctx.clone(), input_rx, resize_rx, sftp_rx, disc_rx).await {
            let _ = events.send(UiEvent::Error(format!("{e:#}")));
            ctx.request_repaint();
        }
    });
    ConnHandles {
        input: input_tx,
        resize: resize_tx,
        sftp: sftp_tx,
        disconnect: disc_tx,
    }
}

fn log(events: &crossbeam_channel::Sender<UiEvent>, ctx: &egui::Context, msg: impl Into<String>) {
    let _ = events.send(UiEvent::Log(msg.into()));
    ctx.request_repaint();
}

async fn run(
    params: ConnectParams,
    events: crossbeam_channel::Sender<UiEvent>,
    ctx: egui::Context,
    mut input_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    mut resize_rx: mpsc::UnboundedReceiver<(u32, u32)>,
    mut sftp_rx: mpsc::UnboundedReceiver<SftpCmd>,
    mut disc_rx: mpsc::UnboundedReceiver<()>,
) -> anyhow::Result<()> {
    let cfg = &params.config;
    let host_key = format!("{}:{}", cfg.host, cfg.port);
    let handler = Handler {
        host_key,
        known_hosts: params.known_hosts.clone(),
        events: events.clone(),
        ctx: ctx.clone(),
    };
    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(3600)),
        keepalive_interval: Some(Duration::from_secs(30)),
        ..Default::default()
    });
    log(
        &events,
        &ctx,
        format!("{}:{} 에 연결 중… (사용자 {})", cfg.host, cfg.port, cfg.username),
    );
    let mut session = tokio::time::timeout(
        Duration::from_secs(20),
        client::connect(config, (cfg.host.as_str(), cfg.port), handler),
    )
    .await
    .map_err(|_| anyhow::anyhow!("연결 시간 초과 (20초). 호스트와 포트를 확인하세요."))?
    .map_err(|e| {
        anyhow::anyhow!(
            "서버 연결 실패 ({}:{}): {e}. 호스트/포트, SSH 활성화 여부, NAS 자동 차단(IP 차단)을 확인하세요.",
            cfg.host,
            cfg.port
        )
    })?;
    log(&events, &ctx, "SSH 핸드셰이크 완료, 인증 중…");

    authenticate(&mut session, &params, &events, &ctx).await?;
    log(&events, &ctx, "인증 완료, 셸 여는 중…");

    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|e| anyhow::anyhow!("셸 채널을 열 수 없습니다: {e}"))?;
    channel
        .request_pty(false, "xterm-256color", params.cols, params.rows, 0, 0, &[])
        .await?;
    channel
        .request_shell(true)
        .await
        .map_err(|e| anyhow::anyhow!("셸 요청 실패: {e}"))?;

    // SFTP 채널 (실패해도 셸은 유지)
    let sftp = match session.channel_open_session().await {
        Ok(ch) => {
            if ch.request_subsystem(true, "sftp").await.is_ok() {
                SftpSession::new(ch.into_stream()).await.ok()
            } else {
                None
            }
        }
        Err(_) => None,
    };
    if let Some(sftp) = &sftp {
        sftp.set_timeout(30);
        if let Ok(home) = sftp.canonicalize(".").await {
            list_dir(sftp, &home, &events, &ctx).await;
        }
    }

    let _ = events.send(UiEvent::Connected);
    ctx.request_repaint();

    if !cfg.startup_command.trim().is_empty() {
        let cmd = format!("{}\n", cfg.startup_command.trim());
        let _ = channel.data(Cursor::new(cmd.into_bytes())).await;
    }

    loop {
        tokio::select! {
            msg = channel.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                        let _ = events.send(UiEvent::Data(data.to_vec()));
                        ctx.request_repaint();
                    }
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                        let _ = events.send(UiEvent::Closed("연결이 종료되었습니다.".into()));
                        ctx.request_repaint();
                        break;
                    }
                    _ => {}
                }
            }
            Some(bytes) = input_rx.recv() => {
                if channel.data(Cursor::new(bytes)).await.is_err() {
                    break;
                }
            }
            Some((cols, rows)) = resize_rx.recv() => {
                let _ = channel.window_change(cols, rows, 0, 0).await;
            }
            Some(cmd) = sftp_rx.recv() => {
                match &sftp {
                    Some(sftp) => handle_sftp(sftp, cmd, &events, &ctx).await,
                    None => {
                        let _ = events.send(UiEvent::SftpError("SFTP를 사용할 수 없습니다.".into()));
                        ctx.request_repaint();
                    }
                }
            }
            _ = disc_rx.recv() => {
                let _ = channel.eof().await;
                let _ = channel.close().await;
                let _ = session.disconnect(russh::Disconnect::ByApplication, "", "en").await;
                let _ = events.send(UiEvent::Closed("연결을 끊었습니다.".into()));
                ctx.request_repaint();
                break;
            }
        }
    }
    Ok(())
}

async fn authenticate(
    session: &mut client::Handle<Handler>,
    params: &ConnectParams,
    events: &crossbeam_channel::Sender<UiEvent>,
    ctx: &egui::Context,
) -> anyhow::Result<()> {
    let cfg = &params.config;
    let user = cfg.username.clone();
    let ok = match cfg.auth {
        AuthMethod::Key => {
            let pass = if params.passphrase.is_empty() {
                None
            } else {
                Some(params.passphrase.as_str())
            };
            let key = russh::keys::load_secret_key(&cfg.key_path, pass)
                .map_err(|e| anyhow::anyhow!("개인키를 읽을 수 없습니다: {e}"))?;
            session.authenticate_publickey(user, Arc::new(key)).await?
        }
        AuthMethod::Agent => {
            let mut agent = russh::keys::agent::client::AgentClient::connect_env()
                .await
                .map_err(|e| anyhow::anyhow!("SSH 에이전트에 연결할 수 없습니다: {e}"))?;
            let identities = agent
                .request_identities()
                .await
                .map_err(|e| anyhow::anyhow!("에이전트 키 목록을 가져올 수 없습니다: {e}"))?;
            let mut success = false;
            for identity in identities {
                let (a, result) = session
                    .authenticate_future(user.clone(), identity, agent)
                    .await;
                agent = a;
                if result.unwrap_or(false) {
                    success = true;
                    break;
                }
            }
            success
        }
        AuthMethod::KeyboardInteractive => {
            keyboard_interactive(session, &user, params, events, ctx).await?
        }
        AuthMethod::Password => {
            // 비밀번호가 없으면 먼저 입력받는다.
            // (키보드 대화형을 끈 서버는 바로 연결을 끊어 "Disconnected"만 보이기 때문)
            let password = if params.password.is_empty() {
                prompt_password(events, ctx).await
            } else {
                params.password.clone()
            };
            if !password.is_empty()
                && session
                    .authenticate_password(user.clone(), password)
                    .await
                    .unwrap_or(false)
            {
                true
            } else {
                // 2FA 등 키보드 대화형 폴백. 서버가 지원하지 않으면 인증 실패로 처리
                match keyboard_interactive(session, &user, params, events, ctx).await {
                    Ok(ok) => ok,
                    Err(_) => false,
                }
            }
        }
    };
    if ok {
        Ok(())
    } else {
        anyhow::bail!("인증에 실패했습니다. 사용자 이름과 비밀번호/키를 확인하세요.")
    }
}

async fn prompt_password(
    events: &crossbeam_channel::Sender<UiEvent>,
    ctx: &egui::Context,
) -> String {
    let (tx, rx) = oneshot::channel();
    let _ = events.send(UiEvent::AuthPrompt {
        name: "비밀번호 입력".into(),
        instructions: String::new(),
        prompts: vec![("비밀번호".into(), false)],
        responder: tx,
    });
    ctx.request_repaint();
    rx.await
        .unwrap_or_default()
        .into_iter()
        .next()
        .unwrap_or_default()
}

async fn keyboard_interactive(
    session: &mut client::Handle<Handler>,
    user: &str,
    params: &ConnectParams,
    events: &crossbeam_channel::Sender<UiEvent>,
    ctx: &egui::Context,
) -> anyhow::Result<bool> {
    let mut response = session
        .authenticate_keyboard_interactive_start(user.to_string(), None::<String>)
        .await?;
    let mut first = true;
    loop {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                // 첫 프롬프트가 비밀번호 하나뿐이고 저장된 비밀번호가 있으면 자동 응답
                if first
                    && prompts.len() == 1
                    && !params.password.is_empty()
                    && prompts[0].prompt.to_lowercase().contains("password")
                {
                    first = false;
                    response = session
                        .authenticate_keyboard_interactive_respond(vec![params.password.clone()])
                        .await?;
                    continue;
                }
                first = false;
                let (tx, rx) = oneshot::channel();
                let _ = events.send(UiEvent::AuthPrompt {
                    name,
                    instructions,
                    prompts: prompts.iter().map(|p| (p.prompt.clone(), p.echo)).collect(),
                    responder: tx,
                });
                ctx.request_repaint();
                let answers = rx.await.unwrap_or_default();
                response = session
                    .authenticate_keyboard_interactive_respond(answers)
                    .await?;
            }
        }
    }
}

async fn list_dir(
    sftp: &SftpSession,
    path: &str,
    events: &crossbeam_channel::Sender<UiEvent>,
    ctx: &egui::Context,
) {
    match sftp.read_dir(path.to_string()).await {
        Ok(read_dir) => {
            let mut entries: Vec<SftpEntry> = read_dir
                .map(|e| {
                    let meta = e.metadata();
                    SftpEntry {
                        name: e.file_name(),
                        is_dir: meta.is_dir(),
                        size: meta.size.unwrap_or(0),
                        mtime: meta.mtime.unwrap_or(0),
                    }
                })
                .collect();
            entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            let _ = events.send(UiEvent::SftpList {
                path: path.to_string(),
                entries,
            });
        }
        Err(e) => {
            let _ = events.send(UiEvent::SftpError(format!("목록을 가져올 수 없습니다: {e}")));
        }
    }
    ctx.request_repaint();
}

async fn handle_sftp(
    sftp: &SftpSession,
    cmd: SftpCmd,
    events: &crossbeam_channel::Sender<UiEvent>,
    ctx: &egui::Context,
) {
    let result: anyhow::Result<Option<String>> = async {
        match cmd {
            SftpCmd::List(path) => {
                list_dir(sftp, &path, events, ctx).await;
                Ok(None)
            }
            SftpCmd::Upload(local, remote) => {
                let mut src = tokio::fs::File::open(&local).await?;
                let mut dst = sftp.create(remote.clone()).await?;
                tokio::io::copy(&mut src, &mut dst).await?;
                dst.shutdown().await?;
                Ok(Some(format!("업로드 완료: {remote}")))
            }
            SftpCmd::Download(remote, local) => {
                let mut src = sftp.open(remote.clone()).await?;
                let mut dst = tokio::fs::File::create(&local).await?;
                tokio::io::copy(&mut src, &mut dst).await?;
                dst.flush().await?;
                Ok(Some(format!("다운로드 완료: {}", local.display())))
            }
            SftpCmd::Mkdir(path) => {
                sftp.create_dir(path.clone()).await?;
                Ok(Some(format!("폴더 생성: {path}")))
            }
            SftpCmd::Rename(from, to) => {
                sftp.rename(from, to.clone()).await?;
                Ok(Some(format!("이름 변경: {to}")))
            }
            SftpCmd::Delete(path, is_dir) => {
                if is_dir {
                    sftp.remove_dir(path.clone()).await?;
                } else {
                    sftp.remove_file(path.clone()).await?;
                }
                Ok(Some(format!("삭제: {path}")))
            }
        }
    }
    .await;
    match result {
        Ok(Some(msg)) => {
            let _ = events.send(UiEvent::SftpDone(msg));
        }
        Ok(None) => {}
        Err(e) => {
            let _ = events.send(UiEvent::SftpError(format!("{e:#}")));
        }
    }
    ctx.request_repaint();
}

// ---- 도구 ----

pub async fn port_check(host: String, port: u16) -> String {
    let start = std::time::Instant::now();
    match tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::TcpStream::connect((host.as_str(), port)),
    )
    .await
    {
        Ok(Ok(_)) => format!("{host}:{port} 열림 ({}ms)", start.elapsed().as_millis()),
        Ok(Err(e)) => format!("{host}:{port} 연결 실패: {e}"),
        Err(_) => format!("{host}:{port} 시간 초과"),
    }
}

pub async fn dns_lookup(host: String) -> String {
    match tokio::net::lookup_host((host.as_str(), 22)).await {
        Ok(addrs) => {
            let list: Vec<String> = addrs.map(|a| a.ip().to_string()).collect();
            if list.is_empty() {
                format!("{host}: 결과 없음")
            } else {
                format!("{host} → {}", list.join(", "))
            }
        }
        Err(e) => format!("{host}: 조회 실패 {e}"),
    }
}

pub fn generate_ed25519() -> anyhow::Result<(String, String)> {
    use russh::keys::PublicKeyBase64;
    let key = russh::keys::key::KeyPair::generate_ed25519()
        .ok_or_else(|| anyhow::anyhow!("키 생성 실패"))?;
    let mut pem = Vec::new();
    russh::keys::encode_pkcs8_pem(&key, &mut pem)?;
    let public = key.clone_public_key()?;
    let authorized = format!("{} {} mobaterm", public.name(), public.public_key_base64());
    Ok((String::from_utf8(pem)?, authorized))
}

pub fn generate_rsa() -> anyhow::Result<(String, String)> {
    use russh::keys::PublicKeyBase64;
    let key = russh::keys::key::KeyPair::generate_rsa(4096, russh::keys::key::SignatureHash::SHA2_512)
        .ok_or_else(|| anyhow::anyhow!("키 생성 실패"))?;
    let mut pem = Vec::new();
    russh::keys::encode_pkcs8_pem(&key, &mut pem)?;
    let public = key.clone_public_key()?;
    let authorized = format!("{} {} mobaterm", public.name(), public.public_key_base64());
    Ok((String::from_utf8(pem)?, authorized))
}

#[allow(dead_code)]
fn _unused(_: CryptoVec) {}

#[cfg(test)]
mod tests {
    #[test]
    fn generate_key() {
        let (private, public) = super::generate_ed25519().unwrap();
        assert!(private.contains("PRIVATE KEY"));
        assert!(public.starts_with("ssh-ed25519 "));
    }
}
