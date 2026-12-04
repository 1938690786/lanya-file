// 连接管理：一台作为服务端监听，另一台作为客户端连接。
// 连接建立后，后台 reader 任务循环读帧并通过 Tauri 事件推给前端；
// writer 半部分存入共享状态供发送命令使用。

use crate::protocol::{self, Frame};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinHandle;

/// 活动连接：写半部分 + 一个文件 id 计数器 + 接收到的文件路径表
pub struct ConnectionState {
    pub writer: Mutex<Option<OwnedWriteHalf>>,
    pub next_file_id: AtomicU64,
    pub received_files: Mutex<HashMap<String, PathBuf>>, // fileId -> 本地保存路径
    pub app_handle: AppHandle,
    /// 取消等待中的 accept（服务端未连接时）
    pub stop_tx: Mutex<Option<oneshot::Sender<()>>>,
    /// reader 任务句柄，断开时 abort
    pub reader_handle: Mutex<Option<JoinHandle<()>>>,
}

impl ConnectionState {
    pub fn new(app: AppHandle) -> Self {
        Self {
            writer: Mutex::new(None),
            next_file_id: AtomicU64::new(1),
            received_files: Mutex::new(HashMap::new()),
            app_handle: app,
            stop_tx: Mutex::new(None),
            reader_handle: Mutex::new(None),
        }
    }

    pub async fn set_connection(&self, stream: tokio::net::TcpStream) {
        let (read_half, write_half) = stream.into_split();
        *self.writer.lock().await = Some(write_half);
        // 连接建立，accept 已结束，清掉 stop_tx
        *self.stop_tx.lock().await = None;
        let _ = self.app_handle.emit("peer-connected", ());
        // 启动 reader
        let app = self.app_handle.clone();
        let handle = tokio::spawn(async move {
            run_reader(app, read_half).await;
        });
        *self.reader_handle.lock().await = Some(handle);
    }

    /// 主动断开：取消 accept、中止 reader、关写半部分、发断开事件
    pub async fn disconnect(&self) {
        if let Some(tx) = self.stop_tx.lock().await.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.reader_handle.lock().await.take() {
            h.abort();
        }
        *self.writer.lock().await = None;
        let _ = self.app_handle.emit("peer-disconnected", ());
    }

    /// reader 自然结束（EOF/错误）时调用
    pub async fn clear(&self) {
        *self.writer.lock().await = None;
        *self.reader_handle.lock().await = None;
        let _ = self.app_handle.emit("peer-disconnected", ());
    }
}

async fn run_reader(app: AppHandle, mut reader: OwnedReadHalf) {
    use std::fs;
    loop {
        match protocol::read_frame(&mut reader).await {
            Ok(Frame::Text(text)) => {
                let _ = app.emit("text-received", serde_json::json!({ "text": text }));
            }
            Ok(Frame::File { name, size, transfer_id }) => {
                // 精确读取 size 字节到下载目录
                let app_dir = match app.path().app_data_dir() {
                    Ok(p) => p.join("downloads"),
                    Err(_) => {
                        let _ = app.emit(
                            "peer-disconnected",
                            serde_json::json!({ "error": "无法定位下载目录" }),
                        );
                        break;
                    }
                };
                let _ = fs::create_dir_all(&app_dir);

                // 生成唯一文件名：原名 + fileId，避免重名覆盖
                let state = app.state::<crate::ConnectionState>();
                let fid = state.next_file_id.fetch_add(1, Ordering::SeqCst);
                let file_id = format!("f{}", fid);
                let safe_name = sanitize_filename(&name);
                let dest = unique_path(&app_dir, &safe_name);
                let tid_hex = hex_encode(&transfer_id);

                let written = match stream_to_file(
                    &mut reader,
                    size,
                    &dest,
                    &app,
                    &tid_hex,
                )
                .await
                {
                    Ok(n) => n,
                    Err(e) => {
                        log::error!("接收文件失败: {}", e);
                        let _ = app.emit(
                            "peer-disconnected",
                            serde_json::json!({ "error": format!("接收文件失败: {e}") }),
                        );
                        break;
                    }
                };

                state.received_files.lock().await.insert(file_id.clone(), dest.clone());
                // 传输完成事件（进度 100%）
                let _ = app.emit(
                    "transfer-progress",
                    serde_json::json!({
                        "transferId": tid_hex,
                        "direction": "receiving",
                        "transferred": written,
                        "total": size,
                        "done": true,
                    }),
                );
                let _ = app.emit(
                    "file-received",
                    serde_json::json!({
                        "fileId": file_id,
                        "name": name,
                        "size": written,
                        "transferId": tid_hex,
                    }),
                );
            }
            Err(e) => {
                log::info!("读取连接结束: {}", e);
                let state = app.state::<crate::ConnectionState>();
                state.clear().await;
                break;
            }
        }
    }
}

/// 从 reader 精确读取 `size` 字节写入文件，边读边写，不占大内存。
/// 每读一批就发一次进度事件。
async fn stream_to_file(
    reader: &mut OwnedReadHalf,
    size: u64,
    dest: &PathBuf,
    app: &AppHandle,
    transfer_id: &str,
) -> std::io::Result<u64> {
    use tokio::fs::File;
    use tokio::io::BufWriter;
    let mut file = BufWriter::new(File::create(dest).await?);
    let mut remaining = size;
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    // 进度节流：每 PROGRESS_INTERVAL_MS 毫秒最多发一次，避免事件风暴
    let mut last_emit = std::time::Instant::now();
    const PROGRESS_INTERVAL_MS: u64 = 200;
    while remaining > 0 {
        let want = std::cmp::min(buf.len() as u64, remaining) as usize;
        let n = reader.read_exact(&mut buf[..want]).await?;
        file.write_all(&buf[..n]).await?;
        remaining -= n as u64;
        written += n as u64;
        if last_emit.elapsed().as_millis() as u64 >= PROGRESS_INTERVAL_MS {
            let _ = app.emit(
                "transfer-progress",
                serde_json::json!({
                    "transferId": transfer_id,
                    "direction": "receiving",
                    "transferred": written,
                    "total": size,
                    "done": false,
                }),
            );
            last_emit = std::time::Instant::now();
        }
    }
    file.flush().await?;
    Ok(written)
}

/// 16 字节 transfer_id 转 hex 字符串（32 字符），便于前端比较
fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn sanitize_filename(name: &str) -> String {
    let trimmed = name.rsplit('/').next().unwrap_or(name);
    let trimmed = trimmed.rsplit('\\').next().unwrap_or(trimmed);
    let safe: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_control() || c == '/' || c == '\\' || c == ':' {
                '_'
            } else {
                c
            }
        })
        .collect();
    if safe.is_empty() {
        "received.bin".to_string()
    } else {
        safe
    }
}

fn unique_path(dir: &PathBuf, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) => (&name[..i], &name[i..]),
        None => (name, ""),
    };
    for i in 1..u64::MAX {
        let p = dir.join(format!("{} ({}){}", stem, i, ext));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{}_dup", name))
}
