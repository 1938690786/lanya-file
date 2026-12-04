mod protocol;
mod transport;

use crate::transport::ConnectionState;
use serde::Serialize;
use std::path::Path;
use tauri::{Emitter, Manager};

#[derive(Serialize)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
    pub transfer_id: String,
}

/// 生成 16 字节随机 transfer id（hex 字符串，32 字符）
fn new_transfer_id() -> [u8; 16] {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut tid = [0u8; 16];
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let nanos = now.as_nanos();
    // 用纳秒 + 简单 xorshift 填充，避免引入 rand 依赖
    let mut state = nanos as u64 ^ 0x9E3779B97F4A7C15;
    for i in 0..16 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        tid[i] = (state & 0xff) as u8;
    }
    tid
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

/// 获取本机所有非环回、非虚拟可能可用的 IP，用于提示用户
#[tauri::command]
fn local_ips() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in ifaces {
            if ip.is_loopback() {
                continue;
            }
            out.push(ip.to_string());
        }
    }
    if out.is_empty() {
        out.push("127.0.0.1".into());
    }
    out
}

/// 启动服务端：监听指定端口，接受一个连接。
#[tauri::command]
async fn start_server(
    state: tauri::State<'_, ConnectionState>,
    app: tauri::AppHandle,
    port: u16,
) -> Result<String, String> {
    let listener = TcpListener::bind(("0.0.0.0", port))
        .await
        .map_err(|e| format!("监听失败: {e}"))?;
    // 取一个对外的 IP 作为提示
    let hint_ip = local_ips().first().cloned().unwrap_or_else(|| "0.0.0.0".into());

    // 创建取消通道，存入 state 供 disconnect 使用
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    *state.stop_tx.lock().await = Some(stop_tx);

    let app_handle = app.clone();
    tokio::spawn(async move {
        // 用 select 让 accept 可被 stop_rx 取消
        let accept_result = tokio::select! {
            res = listener.accept() => res,
            _ = stop_rx => {
                log::info!("服务端等待被用户中断");
                return;
            }
        };
        match accept_result {
            Ok((stream, peer)) => {
                log::info!("接入连接: {}", peer);
                let st = app_handle.state::<ConnectionState>();
                st.set_connection(stream).await;
            }
            Err(e) => {
                log::error!("accept 失败: {e}");
            }
        }
    });
    let _ = state;
    Ok(hint_ip)
}

/// 主动断开：服务端取消等待 / 客户端断开已连接
#[tauri::command]
async fn disconnect(state: tauri::State<'_, ConnectionState>) -> Result<(), String> {
    state.disconnect().await;
    Ok(())
}

/// 作为客户端连接到对方
#[tauri::command]
async fn connect_peer(
    state: tauri::State<'_, ConnectionState>,
    ip: String,
    port: u16,
) -> Result<(), String> {
    let addr = format!("{}:{}", ip, port);
    let stream = TcpStream::connect(&addr)
        .await
        .map_err(|e| format!("连接 {addr} 失败: {e}"))?;
    log::info!("已连接到 {}", addr);
    state.set_connection(stream).await;
    Ok(())
}

/// 发送文本
#[tauri::command]
async fn send_text(state: tauri::State<'_, ConnectionState>, text: String) -> Result<(), String> {
    let mut guard = state.writer.lock().await;
    let w = guard
        .as_mut()
        .ok_or("未连接，无法发送".to_string())?;
    protocol::write_text(w, &text)
        .await
        .map_err(|e| format!("发送失败: {e}"))
}

/// 发送文件：读文件流式写入连接，并周期性发送进度事件
#[tauri::command]
async fn send_file(
    state: tauri::State<'_, ConnectionState>,
    app: tauri::AppHandle,
    path: String,
) -> Result<FileInfo, String> {
    let p = Path::new(&path);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let meta = tokio::fs::metadata(p)
        .await
        .map_err(|e| format!("读取文件信息失败: {e}"))?;
    let size = meta.len();

    let tid = new_transfer_id();
    let tid_hex = hex_encode(&tid);

    let file = tokio::fs::File::open(p)
        .await
        .map_err(|e| format!("打开文件失败: {e}"))?;

    // 先占住 writer 锁，写文件头
    let mut guard = state.writer.lock().await;
    let w = guard.as_mut().ok_or("未连接，无法发送".to_string())?;

    protocol::write_file_header(w, &name, size, &tid)
        .await
        .map_err(|e| format!("写文件头失败: {e}"))?;

    // 分块发送，每块之间发进度事件。
    // 不能用 tokio::io::copy（拿不到进度），自己循环。
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut reader = tokio::io::BufReader::new(file);
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    let mut last_emit = std::time::Instant::now();
    const PROGRESS_INTERVAL_MS: u64 = 200;

    loop {
        let n = reader.read(&mut buf).await.map_err(|e| format!("读文件失败: {e}"))?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])
            .await
            .map_err(|e| format!("传输文件数据失败: {e}"))?;
        written += n as u64;
        if last_emit.elapsed().as_millis() as u64 >= PROGRESS_INTERVAL_MS {
            let _ = app.emit(
                "transfer-progress",
                serde_json::json!({
                    "transferId": tid_hex,
                    "direction": "sending",
                    "transferred": written,
                    "total": size,
                    "done": false,
                }),
            );
            last_emit = std::time::Instant::now();
        }
    }
    w.flush()
        .await
        .map_err(|e| format!("flush 失败: {e}"))?;

    // 发送完成事件
    let _ = app.emit(
        "transfer-progress",
        serde_json::json!({
            "transferId": tid_hex,
            "direction": "sending",
            "transferred": written,
            "total": size,
            "done": true,
        }),
    );

    if written != size {
        return Err(format!("传输不完整: {written}/{} 字节", size));
    }
    Ok(FileInfo {
        name,
        size,
        transfer_id: tid_hex,
    })
}

/// 下载（返回已接收文件在本地的保存路径）
#[tauri::command]
async fn download_file(
    state: tauri::State<'_, ConnectionState>,
    file_id: String,
) -> Result<String, String> {
    let map = state.received_files.lock().await;
    map.get(&file_id)
        .map(|p| p.to_string_lossy().into_owned())
        .ok_or(format!("找不到文件 {file_id}"))
}

use tokio::net::TcpListener;
use tokio::net::TcpStream;
use tokio::sync::oneshot;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let state = ConnectionState::new(handle);
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            local_ips,
            start_server,
            connect_peer,
            disconnect,
            send_text,
            send_file,
            download_file,
        ])
        .run(tauri::generate_context!())
        .expect("启动应用失败");
}
