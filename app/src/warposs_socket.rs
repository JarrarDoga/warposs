use std::path::{Path, PathBuf};

use async_channel::Sender;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use warpui::{AppContext, Entity, ModelContext, SingletonEntity};

use crate::workspace::WorkspaceRegistry;

pub(crate) const SOCKET_ENV_VAR: &str = "WARPOSS_SOCKET_PATH";
pub(crate) const PANE_ID_ENV_VAR: &str = "WARPOSS_PANE_ID";
const DEFAULT_SOCKET_PATH: &str = "/tmp/warposs.sock";

pub(crate) fn socket_path() -> String {
    std::env::var(SOCKET_ENV_VAR)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_SOCKET_PATH.to_owned())
}

pub(crate) fn init(ctx: &mut AppContext) {
    ctx.add_singleton_model(WarpOssSocketServer::new);
}

type RpcResult = Result<Value, RpcError>;

#[derive(Debug)]
pub(crate) struct RpcError {
    code: &'static str,
    message: String,
}

impl RpcError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

enum SocketCommand {
    IdentifyActive {
        response_tx: oneshot::Sender<RpcResult>,
    },
    Split {
        caller_pane_id: Option<String>,
        command: String,
        cwd: Option<PathBuf>,
        response_tx: oneshot::Sender<RpcResult>,
    },
    SendKeys {
        pane_id: String,
        keys: String,
        response_tx: oneshot::Sender<RpcResult>,
    },
    Close {
        pane_id: String,
        response_tx: oneshot::Sender<RpcResult>,
    },
}

struct WarpOssSocketServer {
    _server_thread: Option<std::thread::JoinHandle<()>>,
}

impl WarpOssSocketServer {
    fn new(ctx: &mut ModelContext<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded();
        let path = socket_path();

        let server_thread = std::thread::Builder::new()
            .name("warposs-socket-server".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_io()
                    .enable_time()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        log::error!("Failed to create WarpOss socket runtime: {error:#}");
                        return;
                    }
                };

                if let Err(error) = runtime.block_on(run_socket_server(PathBuf::from(path), tx)) {
                    log::error!("WarpOss socket server failed: {error:#}");
                }
            })
            .ok();

        ctx.spawn_stream_local(
            rx,
            |_, command, ctx| handle_socket_command(command, ctx),
            |_, _| {},
        );

        Self {
            _server_thread: server_thread,
        }
    }
}

impl Entity for WarpOssSocketServer {
    type Event = ();
}

impl SingletonEntity for WarpOssSocketServer {}

fn handle_socket_command(command: SocketCommand, ctx: &mut ModelContext<WarpOssSocketServer>) {
    match command {
        SocketCommand::IdentifyActive { response_tx } => {
            let Some(pane_group) = pane_group_for_socket_request(None, ctx) else {
                let _ = response_tx.send(Err(RpcError::new(
                    "pane_not_found",
                    "No WarpOss pane group is available",
                )));
                return;
            };

            let result = pane_group.update(ctx, |pane_group, ctx| {
                Ok(json!({ "pane_id": pane_group.focused_warposs_socket_pane_id(ctx) }))
            });
            let _ = response_tx.send(result);
        }
        SocketCommand::Split {
            caller_pane_id,
            command,
            cwd,
            response_tx,
        } => {
            let Some(pane_group) = pane_group_for_socket_request(caller_pane_id.as_deref(), ctx)
            else {
                let _ = response_tx.send(Err(RpcError::new(
                    "pane_not_found",
                    "No WarpOss pane group is available for the split request",
                )));
                return;
            };

            let result = pane_group.update(ctx, |pane_group, ctx| {
                pane_group.open_warposs_socket_split(caller_pane_id.as_deref(), command, cwd, ctx)
            });
            let _ = response_tx.send(result.map(|(pane_id, caller_pane_id)| {
                json!({ "pane_id": pane_id, "caller_pane_id": caller_pane_id })
            }));
        }
        SocketCommand::SendKeys {
            pane_id,
            keys,
            response_tx,
        } => {
            let Some(pane_group) = pane_group_for_socket_pane(&pane_id, ctx) else {
                let _ = response_tx.send(Err(RpcError::new(
                    "pane_not_found",
                    format!("No pane found for id {pane_id}"),
                )));
                return;
            };

            let result = pane_group.update(ctx, |pane_group, ctx| {
                pane_group.send_keys_to_warposs_socket_pane(&pane_id, keys, ctx)
            });
            let _ = response_tx.send(result.map(|_| json!({})));
        }
        SocketCommand::Close {
            pane_id,
            response_tx,
        } => {
            let Some(pane_group) = pane_group_for_socket_pane(&pane_id, ctx) else {
                let _ = response_tx.send(Err(RpcError::new(
                    "pane_not_found",
                    format!("No pane found for id {pane_id}"),
                )));
                return;
            };

            let result = pane_group.update(ctx, |pane_group, ctx| {
                pane_group.close_warposs_socket_pane(&pane_id, ctx)
            });
            let _ = response_tx.send(result.map(|_| json!({})));
        }
    }
}

fn pane_group_for_socket_request(
    caller_pane_id: Option<&str>,
    ctx: &AppContext,
) -> Option<warpui::ViewHandle<crate::pane_group::PaneGroup>> {
    caller_pane_id
        .and_then(|pane_id| pane_group_for_socket_pane(pane_id, ctx))
        .or_else(|| {
            WorkspaceRegistry::as_ref(ctx)
                .all_workspaces(ctx)
                .into_iter()
                .next()
                .map(|(_, workspace)| workspace.as_ref(ctx).active_tab_pane_group().clone())
        })
}

fn pane_group_for_socket_pane(
    socket_pane_id: &str,
    ctx: &AppContext,
) -> Option<warpui::ViewHandle<crate::pane_group::PaneGroup>> {
    WorkspaceRegistry::as_ref(ctx)
        .all_workspaces(ctx)
        .into_iter()
        .find_map(|(_, workspace)| {
            workspace
                .as_ref(ctx)
                .tab_views()
                .find(|pane_group| {
                    pane_group
                        .as_ref(ctx)
                        .has_warposs_socket_pane_id(socket_pane_id)
                })
                .cloned()
        })
}

async fn run_socket_server(path: PathBuf, tx: Sender<SocketCommand>) -> anyhow::Result<()> {
    remove_stale_socket(&path)?;

    let listener = UnixListener::bind(&path)?;
    set_owner_only_permissions(&path)?;
    log::info!("WarpOss socket server listening at {}", path.display());

    loop {
        let (stream, _) = listener.accept().await?;
        let tx = tx.clone();
        tokio::spawn(async move {
            if let Err(error) = handle_connection(stream, tx).await {
                log::warn!("WarpOss socket connection failed: {error:#}");
            }
        });
    }
}

fn remove_stale_socket(path: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
fn set_owner_only_permissions(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_owner_only_permissions(_path: &Path) -> anyhow::Result<()> {
    Ok(())
}

async fn handle_connection(stream: UnixStream, tx: Sender<SocketCommand>) -> anyhow::Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut line = String::new();

    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line).await?;
        if bytes_read == 0 {
            break;
        }

        let response = handle_rpc_line(line.trim_end(), &tx).await;
        writer.write_all(response.as_bytes()).await?;
        writer.write_all(b"\n").await?;
        writer.flush().await?;
    }

    Ok(())
}

async fn handle_rpc_line(line: &str, tx: &Sender<SocketCommand>) -> String {
    let request: Result<RpcRequest, _> = serde_json::from_str(line);
    match request {
        Ok(request) => {
            let id = request.id.clone();
            let result = dispatch_rpc(request, tx).await;
            encode_rpc_response(id, result)
        }
        Err(error) => encode_rpc_response(
            String::new(),
            Err(RpcError::new(
                "invalid_request",
                format!("Invalid JSON-RPC request: {error}"),
            )),
        ),
    }
}

async fn dispatch_rpc(request: RpcRequest, tx: &Sender<SocketCommand>) -> RpcResult {
    match request.method.as_str() {
        "pane.identify_active" => {
            let (response_tx, response_rx) = oneshot::channel();
            tx.send(SocketCommand::IdentifyActive { response_tx })
                .await
                .map_err(|_| RpcError::new("server_unavailable", "WarpOss UI channel is closed"))?;
            response_rx.await.map_err(|_| {
                RpcError::new(
                    "server_unavailable",
                    "WarpOss UI dropped the identify_active response",
                )
            })?
        }
        "pane.split" => {
            let params: SplitParams = serde_json::from_value(request.params)
                .map_err(|error| RpcError::new("invalid_params", error.to_string()))?;
            let (response_tx, response_rx) = oneshot::channel();
            tx.send(SocketCommand::Split {
                caller_pane_id: params.caller_pane_id,
                command: params.command,
                cwd: params.cwd.map(PathBuf::from),
                response_tx,
            })
            .await
            .map_err(|_| RpcError::new("server_unavailable", "WarpOss UI channel is closed"))?;
            response_rx.await.map_err(|_| {
                RpcError::new(
                    "server_unavailable",
                    "WarpOss UI dropped the split response",
                )
            })?
        }
        "pane.send_keys" => {
            let params: SendKeysParams = serde_json::from_value(request.params)
                .map_err(|error| RpcError::new("invalid_params", error.to_string()))?;
            let (response_tx, response_rx) = oneshot::channel();
            tx.send(SocketCommand::SendKeys {
                pane_id: params.pane_id,
                keys: params.keys,
                response_tx,
            })
            .await
            .map_err(|_| RpcError::new("server_unavailable", "WarpOss UI channel is closed"))?;
            response_rx.await.map_err(|_| {
                RpcError::new(
                    "server_unavailable",
                    "WarpOss UI dropped the send_keys response",
                )
            })?
        }
        "pane.close" => {
            let params: CloseParams = serde_json::from_value(request.params)
                .map_err(|error| RpcError::new("invalid_params", error.to_string()))?;
            let (response_tx, response_rx) = oneshot::channel();
            tx.send(SocketCommand::Close {
                pane_id: params.pane_id,
                response_tx,
            })
            .await
            .map_err(|_| RpcError::new("server_unavailable", "WarpOss UI channel is closed"))?;
            response_rx.await.map_err(|_| {
                RpcError::new(
                    "server_unavailable",
                    "WarpOss UI dropped the close response",
                )
            })?
        }
        _ => Err(RpcError::new(
            "method_not_found",
            format!("Unknown method {}", request.method),
        )),
    }
}

fn encode_rpc_response(id: String, result: RpcResult) -> String {
    match result {
        Ok(result) => json!({
            "id": id,
            "ok": true,
            "result": result,
        })
        .to_string(),
        Err(error) => json!({
            "id": id,
            "ok": false,
            "error": {
                "code": error.code,
                "message": error.message,
            },
        })
        .to_string(),
    }
}

#[derive(Debug, Deserialize)]
struct RpcRequest {
    id: String,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Deserialize)]
struct SplitParams {
    command: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    caller_pane_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SendKeysParams {
    pane_id: String,
    keys: String,
}

#[derive(Debug, Deserialize)]
struct CloseParams {
    pane_id: String,
}
