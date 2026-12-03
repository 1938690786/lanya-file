// 蓝亚互传 - 前端逻辑
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const { open } = window.__TAURI__.dialog;

const $ = (id) => document.getElementById(id);

let connectionActive = false;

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

function addFileMessage(name, size, fromMe, ts, fileId) {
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

  if (!fromMe && fileId) {
    const btn = document.createElement("button");
    btn.className = "download-btn";
    btn.textContent = "下载";
    btn.onclick = async () => {
      btn.disabled = true;
      btn.textContent = "下载中…";
      try {
        const saved = await invoke("download_file", { fileId });
        btn.textContent = "已保存: " + saved;
      } catch (e) {
        btn.textContent = "失败";
        btn.disabled = false;
        console.error(e);
      }
    };
    card.appendChild(btn);
  } else if (fromMe) {
    const note = document.createElement("div");
    note.className = "file-size";
    note.textContent = "已发送";
    card.appendChild(note);
  }

  div.appendChild(card);

  const meta = document.createElement("span");
  meta.className = "meta";
  meta.textContent = fmtTime(ts);
  div.appendChild(meta);

  $("messages").appendChild(div);
  scrollBottom();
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
    addSystem("服务已启动，监听 " + ip + ":" + port);
    addSystem("提示：请先在两台机器的系统蓝牙设置里配对并启用蓝牙网络（PAN），再用客户端输入对方 IP 连接。");
  } catch (e) {
    setStatus("启动失败", "error");
    addSystem("启动失败: " + e);
  }
});

// ===== 客户端连接 =====
$("btn-connect").addEventListener("click", async () => {
  const ip = $("peer-ip").value.trim();
  const port = parseInt($("peer-port").value, 10);
  if (!ip) return;
  setStatus("连接中…", "connecting");
  try {
    await invoke("connect_peer", { ip, port });
    $("btn-connect").disabled = true;
  } catch (e) {
    setStatus("连接失败", "error");
    addSystem("连接失败: " + e);
  }
});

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
    addSystem("正在发送文件…");
    const info = await invoke("send_file", { path: selected });
    addFileMessage(info.name, info.size, true, Date.now(), null);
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
  });

  await listen("peer-disconnected", () => {
    setStatus("已断开", "error");
    setConnected(false);
    addSystem("对方已断开");
  });

  await listen("text-received", (e) => {
    addTextMessage(e.payload.text, false, Date.now());
  });

  await listen("file-received", (e) => {
    const p = e.payload;
    addFileMessage(p.name, p.size, false, Date.now(), p.fileId);
  });

  await listen("transfer-progress", (e) => {
    console.log("transfer", e.payload);
  });
})();
