# 蓝亚互传 (Lanya)

两台电脑之间**离线**互发文本消息和任意类型文件，基于 **蓝牙局域网（Bluetooth PAN）+ TCP**。
不联网、不依赖云服务、点对点直连。跨平台（macOS / Windows）。

![icon](src-tauri/icons/icon.png)

## 工作原理

软件本身不直接实现蓝牙协议，而是复用操作系统提供的「蓝牙 PAN」网络：

```
两台电脑 ──蓝牙配对并启用 PAN──> 各自获得一个 169.254.x.x 的虚拟局域网 IP
                                      │
                          软件 = 在这个网络上跑 TCP
                                      │
              ┌─────────── 一台当服务端监听端口 ───────────┐
              └──── 另一台当客户端连过去，双向收发 ────────┘
```

这样做的优点：
- **稳定**：TCP 保证有序、可靠，大文件也能传完整
- **快**：蓝牙 PAN 理论带宽 ~1–3 MB/s
- **省心**：不用碰各平台蓝牙原生 API 的差异（那是个大坑）
- **真离线**：不经过任何 Wi-Fi / 互联网

## 一次性设置：建立蓝牙 PAN 网络

这是唯一需要在系统层面手动做的事，配一次以后都能用。

### macOS（两台 Mac 之间）
1. 两台都打开「系统设置 → 蓝牙」，互相配对
2. 「系统设置 → 网络」点 `+` 添加接口，选「蓝牙 PAN」
3. 配对后两端会自动获得 `169.254.x.x` 地址
4. 在终端 `ifconfig | grep 169.254` 查看本机地址

### macOS ↔ Windows
跨系统 PAN 比较折腾，建议优先用同系统组合。若必须跨系统：
- Windows 端：「设置 → 蓝牙和设备」配对后，在「控制面板 → 网络和共享中心」查看蓝牙网络连接
- macOS 端：如上添加蓝牙 PAN 接口

### 退路：直接用局域网 IP
如果 PAN 配不通，只要两台机器在同一个 Wi-Fi/局域网里，软件照常工作——直接输入对方局域网 IP 即可。蓝牙不是必须的，软件只是把蓝牙当成"另一个网卡"。

## 开发

### 环境要求
- Rust（已配置 USTC 镜像加速）
- Node.js 18+（推荐用 nvm 管理）
- macOS: Xcode Command Line Tools
- Windows: MSVC 工具链 + WebView2

### 运行（开发模式）
```bash
npm install
npm run tauri dev
```

### 打包：本机直接出包（推荐，最快最稳）

在一台机器上就能出**当前平台**的安装包，不依赖 CI：

```bash
npm install
npm run tauri build
```

产物在 `src-tauri/target/release/bundle/` 下：
- **macOS** → `bundle/dmg/Lanya_<ver>_x64.dmg`（或 `_aarch64.dmg`）+ `bundle/macos/Lanya.app`
- **Windows** → `bundle/nsis/*.exe`（NSIS 安装器）+ `bundle/msi/*.msi`

#### macOS 本机出包详解

```bash
# 1. 装 Rust（国内用 USTC 镜像）
curl --proto '=https' --tlsv1.2 -sSf https://mirrors.ustc.edu.cn/rust-static/rustup/dist/x86_64-apple-darwin/rustup-init -o /tmp/rustup-init
chmod +x /tmp/rustup-init
RUSTUP_DIST_SERVER="https://mirrors.ustc.edu.cn/rust-static" /tmp/rustup-init -y --profile minimal
source "$HOME/.cargo/env"

# 2. 配 crates.io USTC 镜像（首次）
mkdir -p ~/.cargo
cat > ~/.cargo/config.toml <<'EOF'
[source.crates-io]
replace-with = "ustc"
[source.ustc]
registry = "sparse+https://mirrors.ustc.edu.cn/crates.io-index/"
[net]
git-fetch-with-cli = true
EOF

# 3. 装 Node（用 nvm）
curl -o- https://raw.githubusercontent.com/nvm-sh/nvm/v0.39.7/install.sh | bash
source ~/.nvm/nvm.sh
nvm install 18 && nvm use 18

# 4. 出包
cd lanya-file
npm install
npm run tauri build
```

> **架构说明**：本机只能出当前 CPU 架构的包。
> - Intel Mac → `x64.dmg`（arm Mac 通过 Rosetta 也能运行）
> - Apple Silicon Mac（M 系列）→ `aarch64.dmg`
> - 要同时出 arm + intel 两版，需要分别在两种机器上跑，或用 CI。

#### Windows 本机出包
```powershell
# 装 Rust: https://www.rust-lang.org/tools/install （选 x86_64-pc-windows-msvc）
# 装 Node: https://nodejs.org (LTS)
# 装 WebView2: Windows 11 自带；Windows 10 需手动装
npm install
npm run tauri build
```

### 打包：用 GitHub Actions 跨平台出包

把仓库推到 GitHub 后，打 tag 触发自动构建：

```bash
git tag v0.1.x
git push origin v0.1.x
```

Actions 会在 macOS(arm/intel) + Windows 上并行构建，并自动发布到 Release（见 `.github/workflows/release.yml`）。

> ⚠️ GitHub 免费额度下 macOS runner 经常排队/被取消。如果 CI 跑不出 mac 包，**直接用上面的本机出包方法**，几分钟就出，更可靠。

### 上传产物到 Release（本机出包后补传）

如果本机出了包想挂到已有 Release：
```bash
# 用 gh CLI（推荐）
gh release upload v0.1.x src-tauri/target/release/bundle/dmg/*.dmg

# 或用 curl + token
curl -X POST -H "Authorization: token <PAT>" \
  -H "Content-Type: application/octet-stream" \
  --upload-file Lanya_xxx.dmg \
  "https://uploads.github.com/repos/<owner>/<repo>/releases/<release_id>/assets?name=Lanya_xxx.dmg"
```

### 网络代理（国内推送 GitHub）

如果终端 `git push` 连不上 github.com，但浏览器能开 GitHub，说明浏览器走了代理而终端没有。
给当前仓库配上代理即可（Clash 默认端口 7897）：
```bash
git config http.proxy http://127.0.0.1:7897
git config https.proxy http://127.0.0.1:7897
```

## 使用

1. **服务端**：选「作为服务端」，点「启动服务」，记下显示的本机 IP
2. **客户端**：选「作为客户端」，输入对方 IP，点「连接」
3. 连上后即可互发文本 / 文件。文件接收后自动保存到 app 数据目录的 `downloads/` 下，点击「下载」按钮可看到保存路径。

## 协议

自定义轻量帧格式：
- 文本：`[0x01][4字节长度][文本字节]`
- 文件：`[0x02][4字节文件名长度][文件名][8字节文件大小][原始字节流]`

文件数据紧跟头部、按原始流传输，接收端边读边写盘，不占大内存。
