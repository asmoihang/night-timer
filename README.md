<p align="center">
  <img src="assets/moon.png" width="72" alt="">
</p>

<h1 align="center">Night Timer · 定时关机</h1>

<p align="center">给 Windows 电脑定个关机时间。单文件运行，无需安装。</p>
<p align="center">
  <a href="https://github.com/asmoihang/night-timer/releases/latest/download/NightTimer-windows-x64.exe"><b>下载 Windows x64 版</b></a> ·
  <a href="https://github.com/asmoihang/night-timer/releases">版本记录</a> ·
  <a href="LICENSE">MIT License</a>
</p>

<p align="center">
  <img src="docs/start.png" width="42%" alt="设置一小时倒计时"> &nbsp;
  <img src="docs/run.png" width="42%" alt="倒计时和预计关机时间">
</p>

## 快速使用

从旧版升级时，请先从系统托盘退出旧版，再运行新版。退出会取消当前计划。

1. 在 Windows 10 或 11 的 x64 电脑上双击 `NightTimer-windows-x64.exe`。打开程序不会自动关机。
2. 选 **倒计时** 或 **指定时间**。可点选预设，用滚轮、箭头或键盘调整数字。核对底部显示的日期和时间，再启动计划。
3. 最小化后，程序会在系统托盘中继续计时。单击托盘图标恢复窗口，右键可延后 10 分钟、取消计划或退出。

默认在关机前 1 分钟弹出置顶提醒。**退出程序会取消计划**。如需后台运行，请使用最小化按钮。

<details>
<summary>查看跨午夜设置和关机提醒</summary>
<p align="center">
  <img src="docs/fixed.png" width="42%" alt="明天凌晨 00:15 关机"> &nbsp;
  <img src="docs/alert.png" width="42%" alt="提醒保存文件，可延后或取消">
</p>
</details>

## 锁屏后也要关机

Windows 可能在锁屏时拒绝普通关机请求，并返回[错误 1271](https://learn.microsoft.com/en-us/windows/win32/debug/system-error-codes--1000-1299-#ERROR_MACHINE_LOCKED)。

- **默认关闭**。遇到 1271 时，解锁后可以选择是否立即重试普通关机。仅解锁不会触发重试。
- **需要锁屏关机时**，先确认所有用户都已保存文件，再打开「锁屏时允许强制关机」并确认，最后启动计划。**强制关机会关闭应用，未保存的内容可能丢失。**
- 这个选项仅对本次计划有效。延后 10 分钟会保留设置，重新创建计划需要再次开启。

<details>
<summary>查看锁屏关机设置和倒计时提示</summary>
<p align="center">
  <img src="docs/locked.png" width="42%" alt="开启锁屏时允许强制关机"> &nbsp;
  <img src="docs/locked-run.png" width="42%" alt="倒计时底部提示锁屏时可强制关机">
</p>
</details>

## 计时和关机行为

- 倒计时可设置 1 分钟到 99 小时 59 分钟，按实际经过的时间计算。指定时间采用 24 小时制，选择下一次到达该时刻的时间。
- 计时期间，程序会请求 Windows 暂停自动睡眠，屏幕仍可关闭。程序不会主动唤醒手动休眠的电脑。若恢复时已经错过关机时间，计划会取消。
- 到点先调用系统目录下的 `shutdown.exe /s /t 0 /d p:0:0`。只有本次已开启锁屏强制关机、命令返回 1271 且系统再次确认当前会话仍处于活动且锁屏的状态，才会加上 `/f` 重试一次。无法确认锁屏时，程序会询问是否重试普通关机。其他错误不会触发强制重试。详见 [Microsoft 的 shutdown 命令说明](https://learn.microsoft.com/zh-cn/windows-server/administration/windows-commands/shutdown)。
- 运行时无需联网，不创建开机启动项或计划任务。取消计划只影响 Night Timer 自己的计时。

## 校验下载

在下载目录打开 PowerShell，运行以下命令，将输出与同一版本发布页的 `SHA256SUMS.txt` 比对。

```powershell
Get-FileHash .\NightTimer-windows-x64.exe -Algorithm SHA256
```

## 从源码构建

使用 Windows x64、PowerShell 和 Rust。首次构建需要下载 Cargo 依赖。项目已包含全部界面资源。

本版在 Rust 1.101.0 的 GNU 工具链下验证。使用 rustup 时，可在仓库根目录运行以下命令。

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal --component llvm-tools-preview
rustup override set stable-x86_64-pc-windows-gnu
.\build.ps1
```

构建脚本会运行测试，编译 Release 版本，再把图标、应用清单和许可声明嵌入 `target/release/定时关机.exe`。脚本也支持配有 Visual Studio C++ 构建工具和 Windows SDK 的 MSVC 环境。本版仅验证了 GNU 构建。

在可交互的 Windows 桌面上运行 `.\build.ps1 -DesktopTest` 可额外测试原生窗口和系统托盘。测试程序记录关机参数并模拟系统返回值，不会执行关机命令。

## 许可

项目使用 [MIT 许可证](LICENSE)。第三方依赖的许可文件见 [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt)。
