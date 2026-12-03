mod protocol;
mod transport;

use crate::transport::ConnectionState;
use serde::Serialize;
use std::path::Path;
use tauri::Manager;

#[derive(Serialize)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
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

    let app_handle = app.clone();
    tokio::spawn(async move {
        // 接受第一个连接
        match listener.accept().await {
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

/// 发送文件：读文件流式写入连接
#[tauri::command]
async fn send_file(
    state: tauri::State<'_, ConnectionState>,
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

    let file = tokio::fs::File::open(p)
        .await
        .map_err(|e| format!("打开文件失败: {e}"))?;
    let mut reader = tokio::io::BufReader::new(file);

    let mut guard = state.writer.lock().await;
    let w = guard.as_mut().ok_or("未连接，无法发送".to_string())?;

    protocol::write_file_header(w, &name, size)
        .await
        .map_err(|e| format!("写文件头失败: {e}"))?;

    // 流式复制文件内容到连接
    use tokio::io::AsyncWriteExt;
    let written = tokio::io::copy(&mut reader, w)
        .await
        .map_err(|e| format!("传输文件数据失败: {e}"))?;
    w.flush()
        .await
        .map_err(|e| format!("flush 失败: {e}"))?;

    if written != size {
        return Err(format!("传输不完整: {written}/{} 字节", size));
    }
    Ok(FileInfo { name, size })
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
            send_text,
            send_file,
            download_file,
        ])
        .run(tauri::generate_context!())
        .expect("启动应用失败");
}
