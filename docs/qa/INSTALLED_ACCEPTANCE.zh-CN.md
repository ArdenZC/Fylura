# Fylura 安装版验收

记录系统版本、设备型号、安装包文件名、来源提交、校验值和测试时间。A 为基础稳定化版，B 增加搜索与组织，C 增加存储与重复文件。只验收当前安装包包含的功能，缺包记 BLOCKED。每次只使用本次创建的测试目录，拒绝覆盖已有文件。不要对真实资料执行清理或改权限。

## Windows

1. 将安装包和同次构建的校验清单放在单独的空目录。在此目录用 PowerShell 执行以下命令，逐一核对文件名和 SHA-256，记录签名状态。校验失败停止安装。未签名或系统阻止时保留结果，不关闭系统防护。

   ```powershell
   Get-FileHash -Algorithm SHA256 -Path .\*.exe
   Get-Content .\installers-windows.sha256
   Get-AuthenticodeSignature .\*.exe | Select-Object Path,Status
   ```

2. 安装后用普通账户打开 PowerShell，创建两个独立副本和一万个文件。保留终端以便复核。

   ```powershell
   $root = Join-Path $env:LOCALAPPDATA ("Fylura-QA-" + [guid]::NewGuid())
   New-Item -ItemType Directory -Path $root | Out-Null
   foreach ($name in 'A','B','Many') { New-Item -ItemType Directory -Path (Join-Path $root $name) | Out-Null }
   Set-Content -LiteralPath "$root\A\重庆-Lab[7].txt" -Value $root -Encoding UTF8
   Copy-Item -LiteralPath "$root\A\重庆-Lab[7].txt" -Destination "$root\B\copy.txt"
   1..10000 | ForEach-Object { [IO.File]::WriteAllText("$root\Many\item-$_.txt", "$_") }
   Get-FileHash -LiteralPath "$root\A\重庆-Lab[7].txt","$root\B\copy.txt"
   Get-Service FyluraGlobalIndex
   explorer.exe $root
   ```

3. 在资源管理器和 Fylura 之间分别复制、剪切、拖拽新建的测试副本，检查路径、内容、失败反馈、系统右键菜单的属性与取消。通过资源管理器增删改名后检查刷新、前进和后退。原始 A、B 两个文件留给恢复测试。
4. **仅安全专项**使用已有的两个普通测试账户和可恢复的测试系统。先用旧版建立测试索引，保存系统快照，再用新版覆盖安装。确认服务和客户端同时升级、旧目录重建、实际清单与授权文件一一对应。用独立共享测试目录中的唯一文件名验证授权前、授权后及撤销后两账户的搜索、旧结果打开、定位、诊断与计数。撤权后任何旧入口仍能读出内容或元数据均记失败。不要更改系统目录权限。
5. 同一测试系统中，用测试移动盘安全弹出、重挂并更换同盘符介质。检查旧结果失效。并行搜索、退出客户端后重开，确认服务恢复。版本不匹配时必须明确提示且不返回旧数据。用系统快照复原旧版本后核对文件，再重新升级。没有独立测试系统时跳过升级中断和回滚，登记缺口。
6. 完成下方通用步骤。用任务管理器“详细信息”记录 PID、提交大小、工作集、句柄数、线程、CPU 和 I/O。可用以下命令补充同一进程的原始字节，切勿把重启后的进程接到旧曲线上。

   ```powershell
   $appId = Read-Host '输入任务管理器中的 Fylura 主进程 PID'
   Get-Process -Id $appId | Select-Object Id,StartTime,PrivateMemorySize64,WorkingSet64,Handles,CPU,@{Name='Threads';Expression={$_.Threads.Count}}
   ```

## macOS

1. 在 Apple Silicon、macOS 13 或更高版本上，将 DMG 和本次校验清单放在同一空目录。终端切换至该目录执行以下命令。校验失败停止安装。按系统提示安装，不绕过安全策略。若被阻止，保存提示。安装后分别记录签名、系统评估和公证票据结果。

   ```sh
   shasum -a 256 -c installers-macos.sha256
   hdiutil verify ./*.dmg
   ```

   ```sh
   codesign --verify --deep --strict --verbose=2 /Applications/Fylura.app
   spctl --assess --type execute --verbose=4 /Applications/Fylura.app
   xcrun stapler validate /Applications/Fylura.app
   ```

2. 在终端创建测试目录。保留终端用于恢复后复核。

   ```sh
   root=$(mktemp -d "$HOME/Fylura-QA.XXXXXXXX") || exit 1
   mkdir "$root/A" "$root/B" "$root/Many"
   printf '%s\n' "$root" > "$root/A/重庆-Lab[7].txt"
   cp "$root/A/重庆-Lab[7].txt" "$root/B/copy.txt"
   for i in {1..10000}; do printf '%s\n' "$i" > "$root/Many/item-$i.txt"; done
   shasum -a 256 "$root/A/重庆-Lab[7].txt" "$root/B/copy.txt"
   open "$root"
   ```

3. 用新增测试副本在 Finder 和 Fylura 之间双向粘贴、拖拽。进入文件夹后返回，再粘贴，检查是否误把文件作为目录或出现 ENOTDIR。用 Quick Look 连续切换和关闭，检查预览目标、关闭后改名与弹出。
4. 在同一 APFS 卷、第二个卷、真实外接盘各复制一份测试目录。比较文件数、内容哈希、资源分叉和历史记录。只凭应用诊断中的实际复制路径认定 Clone 或失败后回退。跨卷流式复制单列。没有强制回退证据时标为 UNVERIFIED。
5. 完成下方通用步骤。用活动监视器记录 CPU、内存、打开的文件和端口、磁盘读写。测试登录后后台启动、菜单栏唤回、关窗驻留及彻底退出，记录意外退出时的系统崩溃报告。

## 两个平台均执行

- **浏览及预览**。打开 Many，记录首屏时间、排序、滚动、双至四窗格独立导航、切目录取消及刷新是否重行。后台索引运行时用测试图片、PDF、文本和目录快速切换预览。预热后做五轮，每轮切换并关闭 20 次，关窗再打开，静置相同时长后采样。继续驻留 30 分钟再采样。检查锁定、错图、卡顿和资源趋势。GUI 采样与自动化五轮硬门禁分开记录。
- **搜索与组织**。检查字面标点、.txt、快速改词、翻页、最后一页和准确总数。B 版再检查混合来源、中文全拼与首字母、保存最近 7 天及 30 天条件、旧视图、批量标签、星标及备注。保存多窗格工作区，完全退出、重启设备，断开再接回测试盘，检查布局、离线提示和旧操作票据失效。不要以路径相同推断替换文件继承标记。
- **存储与恢复**。C 版选择本次测试目录，取消一次扫描，再完成分析。下钻和返回，核对排行、权限提示、逻辑大小、预览及定位。检测重复文件，明确保留 A，先取消审核并确认两份仍在。重新审核，仅将 B 的 copy.txt 移入安全回收站。在历史记录中恢复到原位置。再次运行本平台上面的哈希命令，核对两份内容、位置与历史结果。人工复核、冲突或权限不足均不得记为恢复成功。
- 每项记录 PASS、FAIL、BLOCKED 或 UNVERIFIED，附步骤、期望、实际结果及脱敏截图。仅清理自己创建且路径核对无误的临时副本。不得将托管用例折算为历史 Windows 647 项安装版通过数。
