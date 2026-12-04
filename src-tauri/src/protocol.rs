// 消息协议（轻量帧格式）
//
// 文本帧:  [0x01][4 bytes len][text bytes]
// 文件帧:  [0x02][4 bytes namelen][name bytes][8 bytes filelen][16 bytes transfer-id][filelen bytes raw data]
//
// 文件数据紧跟在文件头之后，按原始字节流传输，不额外分块，
// 既省内存又简单。接收端按 filelen 精确读取并落盘。
// transfer-id 由发送端生成，随进度事件回传，用于前端匹配进度条。

use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const TYPE_TEXT: u8 = 0x01;
pub const TYPE_FILE: u8 = 0x02;

pub const TRANSFER_ID_LEN: usize = 16;

/// 写一帧文本
pub async fn write_text<W: AsyncWrite + Unpin>(w: &mut W, text: &str) -> io::Result<()> {
    let bytes = text.as_bytes();
    let len = bytes.len() as u32;
    w.write_all(&[TYPE_TEXT]).await?;
    w.write_all(&len.to_be_bytes()).await?;
    w.write_all(bytes).await?;
    w.flush().await?;
    Ok(())
}

/// 写文件头（不含数据），返回后由调用方继续写入 filelen 字节数据
pub async fn write_file_header<W: AsyncWrite + Unpin>(
    w: &mut W,
    name: &str,
    filelen: u64,
    transfer_id: &[u8; TRANSFER_ID_LEN],
) -> io::Result<()> {
    let name_bytes = name.as_bytes();
    let namelen = name_bytes.len() as u32;
    w.write_all(&[TYPE_FILE]).await?;
    w.write_all(&namelen.to_be_bytes()).await?;
    w.write_all(name_bytes).await?;
    w.write_all(&filelen.to_be_bytes()).await?;
    w.write_all(transfer_id).await?;
    w.flush().await?;
    Ok(())
}

/// 从读取流读出一帧的「类型 + 剩余结构」。
/// 返回 (type, ...)：文本则返回字符串；文件则返回 (name, filelen, transfer_id)，
/// 调用方需随后从同一个 reader 精确读取 filelen 字节。
pub enum Frame {
    Text(String),
    File {
        name: String,
        size: u64,
        transfer_id: [u8; TRANSFER_ID_LEN],
    },
}

pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Frame> {
    let mut ty = [0u8; 1];
    r.read_exact(&mut ty).await?;
    match ty[0] {
        TYPE_TEXT => {
            let mut len_buf = [0u8; 4];
            r.read_exact(&mut len_buf).await?;
            let len = u32::from_be_bytes(len_buf) as usize;
            let mut buf = vec![0u8; len];
            r.read_exact(&mut buf).await?;
            let s = String::from_utf8_lossy(&buf).into_owned();
            Ok(Frame::Text(s))
        }
        TYPE_FILE => {
            let mut nl = [0u8; 4];
            r.read_exact(&mut nl).await?;
            let namelen = u32::from_be_bytes(nl) as usize;
            let mut name_buf = vec![0u8; namelen];
            r.read_exact(&mut name_buf).await?;
            let name = String::from_utf8_lossy(&name_buf).into_owned();
            let mut sz = [0u8; 8];
            r.read_exact(&mut sz).await?;
            let size = u64::from_be_bytes(sz);
            let mut tid = [0u8; TRANSFER_ID_LEN];
            r.read_exact(&mut tid).await?;
            Ok(Frame::File {
                name,
                size,
                transfer_id: tid,
            })
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("未知帧类型: 0x{:02x}", other),
        )),
    }
}
