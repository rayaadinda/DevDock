# DevDock

A lightweight, native Windows 11 desktop service monitor and live taskbar strip written in **Rust** and **GPUI Kit** — zero Electron, zero WebView2.

## Features

- **Native Windows 11 Live Taskbar Strip:** Renders pinned service/group indicators directly on the Windows 11 taskbar beside the notification tray via Direct2D/DirectWrite (`Segoe UI Variable`), auto-adapting to Light/Dark taskbar themes and hiding during fullscreen apps.
- **Taskbar Widget Coexistence:** Hold `Alt` and drag the pills horizontally along the taskbar (or tune the offset in Settings) to sit cleanly beside tools such as Wireless Device Battery Monitor.
- **3 Switchable Taskbar Presets:**
  - **Preset 1 (Default):** `● API 15/15  ● Metro :8081  ● Tunnel 23ms`
  - **Preset 2 (Compact):** `● A 15/15  ● M :8081  ● T 23ms`
  - **Preset 3 (Summary):** `● 17/17 · 1.2G`
- **Universal & Stack-Agnostic Service Modes:**
  - **Managed:** Spawns any command directly inside a Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, `CREATE_NO_WINDOW`) with live stdout/stderr streaming and zero orphaned child processes.
  - **Bundle:** Wraps an existing `.bat`/`.ps1` launcher script, aggregates memory/ports across `watched_ports`, and tails appended `.log` / `.txt` files from an external log directory.
  - **Monitor only:** Tracks already-running databases, IDE debuggers, or Docker services via Win32 TCP listener tables (`GetExtendedTcpTable`).
- **Discover Running Services:** Scan active listening TCP ports on Windows and adopt processes in 2 clicks as `MonitorOnly` or pre-filled `Managed` services.
- **Dependency-Ordered Launch & Health Probes:** Kahn topological startup (`depends_on`), HTTP/TCP/stdout-regex health probes, Ngrok `:4040` / stdout-regex URL extraction with 1-click copy, and custom `QuickAction` buttons (stdin reload `r`, shell helpers, open URL).
- **Compact Taskbar Flyout + Full Control Center:** Left-clicking any taskbar pill opens an anchored flyout above the strip; closing the dashboard hides cleanly to the system tray until explicit `Quit`.

## Keyboard Shortcuts

| Shortcut | Scope | Action |
| --- | --- | --- |
| `Alt+Shift+D` | Global (Windows) | Toggle DevDock dashboard visibility |
| `Ctrl+N` | Dashboard | Add service… |
| `Ctrl+Shift+D` | Dashboard | Discover running… |
| `Ctrl+Shift+S` | Dashboard | Start all services |
| `Ctrl+Shift+X` | Dashboard | Stop all services |
| `Ctrl+L` | Dashboard | Focus service/log filter |
| `Ctrl+Shift+T` | Dashboard | Cycle System / Light / Dark theme |
| `Ctrl+W` | Dashboard | Hide dashboard to tray/taskbar |
| `Ctrl+Q` | Global (in app) | Stop services cleanly and quit |

## Workspace TOML & Starter Examples

DevDock saves its active workspace to `%APPDATA%\DevDock\workspace.toml` and multi-workspace profiles under `%APPDATA%\DevDock\workspaces\`.

See [`examples/`](examples/) for starter configurations:

- [`examples/web-fullstack.toml`](examples/web-fullstack.toml) — Monitor-only PostgreSQL + .NET API + React Native Metro + ngrok tunnel
- [`examples/dotnet-microservices.toml`](examples/dotnet-microservices.toml) — Multi-service gRPC group (`Pin group as API N/N`) + HTTP gateway
- [`examples/mobile-rn-tunnel.toml`](examples/mobile-rn-tunnel.toml) — Metro bundler (`r` / `d` quick actions) + ngrok tunnel latency pill
- [`examples/python-fastapi.toml`](examples/python-fastapi.toml) — Monitor-only Redis + Uvicorn FastAPI service

## Build & Verification (Windows 11)

Prerequisites:
- Rust stable (`x86_64-pc-windows-msvc`)
- Visual Studio C++ Build Tools + Windows 11 SDK

```powershell
cargo fmt --all
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release -p devdock
```

### Packaging & Windows Installer

To build both the portable archive (`DevDock-v<version>-windows-x64-portable.zip`) and the Inno Setup installer (`DevDock-v<version>-windows-x64-setup.exe`) into `dist/` locally:

```powershell
# Optional: install Inno Setup 6 for .exe installer generation
winget install JRSoftware.InnoSetup

pwsh -File scripts/build-installer.ps1
```

Pushing a version tag (for example `git tag v0.1.1 && git push origin v0.1.1`) triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) to run CI checks, build both Windows x64 assets + `SHA256SUMS.txt`, and publish them to a GitHub Release.

## License

MIT — see [LICENSE](LICENSE).
