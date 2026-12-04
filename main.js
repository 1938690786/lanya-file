// 蓝亚互传 - 前端逻辑
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

const $ = (id) => document.getElementById(id);

let connectionActive = false;
// transferId -> { barEl, percentEl, doneEl }
const transferBars = {};

// ===== 状态管理 =====
function setStatus(text, cls = "") {
  const el = $("status");
  el.textContent = text;
  el.className = "status " + cls;
}

function setConnected(connected) {
  connectionActive = connected;
  $("text-input").disabled = !connected;
  $("btn-send-text").disabled = !connected;
  $("btn-send-file").disabled = !connected;
}

// ===== 消息渲染 =====
function addSystem(text) {
  const div = document.createElement("div");
  div.className = "msg system";
  div.textContent = text;
  $("messages").appendChild(div);
  scrollBottom();
}

function addTextMessage(text, fromMe, ts) {
  const div = document.createElement("div");
  div.className = "msg " + (fromMe ? "me" : "peer");
  div.textContent = text;
  const meta = document.createElement("span");
  meta.className = "meta";
  meta.textContent = fmtTime(ts);
  div.appendChild(meta);
  $("messages").appendChild(div);
  scrollBottom();
}

// 创建一个文件消息卡片，返回 progress 容器引用
function addFileMessage(name, size, fromMe, ts, fileId, transferId) {
  const div = document.createElement("div");
  div.className = "msg file " + (fromMe ? "me" : "peer");

  const card = document.createElement("div");
  card.className = "file-card";

  const nameEl = document.createElement("div");
  nameEl.className = "file-name";
  nameEl.textContent = "📎 " + name;
  card.appendChild(nameEl);

  const sizeEl = document.createElement("div");
  sizeEl.className = "file-size";
  sizeEl.textContent = humanSize(size);
  card.appendChild(sizeEl);

  // 进度条容器（先放一个占位，传输进行中显示，完成后替换为完成状态/下载按钮）
  const progressWrap = document.createElement("div");
  progressWrap.className = "progress-wrap";
  const bar = document.createElement("div");
  bar.className = "progress-bar";
  const fill = document.createElement("div");
  fill.className = "progress-fill";
  bar.appendChild(fill);
  const percentEl = document.createElement("div");
  percentEl.className = "progress-text";
  percentEl.textContent = fromMe ? "发送中 0%" : "接收中 0%";
  progressWrap.appendChild(bar);
  progressWrap.appendChild(percentEl);
  card.appendChild(progressWrap);

  // 下载按钮（接收方才有，默认隐藏，传输完成后显示）
  let dlBtn = null;
  if (!fromMe && fileId) {
    dlBtn = document.createElement("button");
    dlBtn.className = "download-btn";
    dlBtn.textContent = "下载";
    dlBtn.style.display = "none";
    dlBtn.onclick = async () => {
      dlBtn.disabled = true;
      dlBtn.textContent = "已保存";
      try {
        const saved = await invoke("download_file", { fileId });
        dlBtn.textContent = "已保存到下载目录";
        dlBtn.title = saved;
      } catch (e) {
        dlBtn.textContent = "失败";
        dlBtn.disabled = false;
        console.error(e);
      }
    };
    card.appendChild(dlBtn);
  }

  div.appendChild(card);

  const meta = document.createElement("span");
  meta.className = "meta";
  meta.textContent = fmtTime(ts);
  div.appendChild(meta);

  $("messages").appendChild(div);
  scrollBottom();

  // 登记进度条
  if (transferId) {
    transferBars[transferId] = { fill, percentEl, progressWrap, dlBtn, fromMe, size };
  }
  return div;
}

// 更新进度条
function updateProgress(p) {
  const entry = transferBars[p.transferId];
  if (!entry) return;
  const pct = p.total > 0 ? Math.min(100, (p.transferred / p.total) * 100) : 0;
  entry.fill.style.width = pct.toFixed(1) + "%";
  const label = entry.fromMe ? "发送中" : "接收中";
  entry.percentEl.textContent = `${label} ${pct.toFixed(0)}% · ${humanSize(p.transferred)}/${humanSize(p.total)}`;
  if (p.done) {
    entry.fill.classList.add("done");
    entry.percentEl.textContent = entry.fromMe ? "已发送 ✓" : "已接收 ✓";
    // 接收方：显示下载按钮
    if (!entry.fromMe && entry.dlBtn) {
      entry.dlBtn.style.display = "";
    }
  }
}

function fmtTime(ts) {
  const d = ts ? new Date(ts) : new Date();
  return d.toLocaleTimeString("zh-CN", { hour12: false });
}

function humanSize(n) {
  if (n < 1024) return n + " B";
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + " KB";
  if (n < 1024 * 1024 * 1024) return (n / 1024 / 1024).toFixed(1) + " MB";
  return (n / 1024 / 1024 / 1024).toFixed(2) + " GB";
}

function scrollBottom() {
  const m = $("messages");
  m.scrollTop = m.scrollHeight;
}

// ===== 角色切换 =====
document.querySelectorAll('input[name="role"]').forEach((r) => {
  r.addEventListener("change", () => {
    const role = document.querySelector('input[name="role"]:checked').value;
    $("server-config").style.display = role === "server" ? "" : "none";
    $("client-config").style.display = role === "client" ? "" : "none";
  });
});

// ===== 启动服务端 =====
$("btn-start").addEventListener("click", async () => {
  const port = parseInt($("listen-port").value, 10);
  setStatus("启动中…", "connecting");
  try {
    const ip = await invoke("start_server", { port });
    setStatus("等待连接 · " + ip, "connecting");
    $("btn-start").disabled = true;
    $("btn-stop").style.display = "";
    addSystem("服务已启动，监听 " + ip + ":" + port);
    addSystem("提示：请先在两台机器的系统蓝牙设置里配对并启用蓝牙网络（PAN），再用客户端输入对方 IP 连接。");
  } catch (e) {
    setStatus("启动失败", "error");
    addSystem("启动失败: " + e);
  }
});

// 中断服务端等待
$("btn-stop").addEventListener("click", async () => {
  try {
    await invoke("disconnect");
  } catch (e) {
    console.error(e);
  }
  resetServerUI();
});

function resetServerUI() {
  $("btn-start").disabled = false;
  $("btn-stop").style.display = "none";
  setStatus("未连接");
}

// ===== 客户端连接 =====
$("btn-connect").addEventListener("click", async () => {
  const ip = $("peer-ip").value.trim();
  const port = parseInt($("peer-port").value, 10);
  if (!ip) return;
  setStatus("连接中…", "connecting");
  try {
    await invoke("connect_peer", { ip, port });
    $("btn-connect").disabled = true;
    $("btn-stop-client").style.display = "";
  } catch (e) {
    setStatus("连接失败", "error");
    addSystem("连接失败: " + e);
  }
});

// 中断客户端连接
$("btn-stop-client").addEventListener("click", async () => {
  try {
    await invoke("disconnect");
  } catch (e) {
    console.error(e);
  }
  resetClientUI();
});

function resetClientUI() {
  $("btn-connect").disabled = false;
  $("btn-stop-client").style.display = "none";
  setStatus("未连接");
}

// ===== 发送文本 =====
async function sendText() {
  const input = $("text-input");
  const text = input.value.trim();
  if (!text || !connectionActive) return;
  input.value = "";
  try {
    await invoke("send_text", { text });
    addTextMessage(text, true, Date.now());
  } catch (e) {
    addSystem("发送失败: " + e);
  }
}
$("btn-send-text").addEventListener("click", sendText);
$("text-input").addEventListener("keydown", (e) => {
  if (e.key === "Enter") sendText();
});

// ===== 发送文件 =====
$("btn-send-file").addEventListener("click", async () => {
  if (!connectionActive) return;
  try {
    const selected = await open({
      multiple: false,
      directory: false,
    });
    if (!selected) return;
    // 先在界面上放一个「发送中」的文件消息卡片，transferId 由后端生成后通过进度事件回填
    const info = await invoke("send_file", { path: selected });
    addFileMessage(info.name, info.size, true, Date.now(), null, info.transferId);
  } catch (e) {
    addSystem("发送文件失败: " + e);
  }
});

// ===== 启动 =====
setStatus("未连接");

// ===== 监听后端事件（包进 async IIFE，避免顶层 await） =====
(async () => {
  await listen("peer-connected", () => {
    setStatus("已连接", "connected");
    setConnected(true);
    addSystem("对方已连接");
    // 连接建立后，中断按钮变成「断开连接」
    $("btn-stop").textContent = "断开连接";
    $("btn-stop-client").textContent = "断开连接";
  });

  await listen("peer-disconnected", () => {
    setStatus("已断开", "error");
    setConnected(false);
    addSystem("对方已断开");
    // 复位两端按钮，允许重新连接/重启服务
    $("btn-stop").textContent = "中断";
    $("btn-stop-client").textContent = "中断";
    resetServerUI();
    resetClientUI();
  });

  await listen("text-received", (e) => {
    addTextMessage(e.payload.text, false, Date.now());
  });

  await listen("file-received", (e) => {
    const p = e.payload;
    // 接收完成：补一个文件消息卡片（进度已 100%）
    addFileMessage(p.name, p.size, false, Date.now(), p.fileId, p.transferId);
    // 如果有登记的进度条（接收过程中已创建），标记完成
    if (transferBars[p.transferId]) {
      updateProgress({
        transferId: p.transferId,
        transferred: p.size,
        total: p.size,
        done: true,
      });
    }
  });

  await listen("transfer-progress", (e) => {
    updateProgress(e.payload);
  });
})();
