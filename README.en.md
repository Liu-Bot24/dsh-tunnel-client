<div align="center">

# DSH Tunnel

[简体中文](README.md) | [English](README.en.md)

![Stars](https://img.shields.io/github/stars/Liu-Bot24/dsh-tunnel-client?style=flat&label=Stars) ![Forks](https://img.shields.io/github/forks/Liu-Bot24/dsh-tunnel-client?style=flat&label=Forks) ![Views 14d](https://github-stats.liu-qi.cn/api/badge/Liu-Bot24/dsh-tunnel-client/views14d.svg?v=4) ![Clones 14d](https://github-stats.liu-qi.cn/api/badge/Liu-Bot24/dsh-tunnel-client/clones14d.svg?v=4) ![Version](https://img.shields.io/badge/version-1.0.2-68ded5) ![macOS](https://img.shields.io/badge/macOS-Apple%20Silicon-173746?logo=apple&logoColor=white) ![Windows](https://img.shields.io/badge/Windows-x64-1554d1?logo=windows11&logoColor=white) ![License](https://img.shields.io/badge/license-MIT-b54b3b)

A desktop utility for launching DeepSeek Harness (DSH) locally and securely connecting to remote DSH instances through the system OpenSSH client.

</div>

![DSH Tunnel](docs/images/hero.jpg)

## Interface Preview

<table>
  <tr>
    <td align="center"><strong>Theme Selector</strong><br><img src="docs/images/themes/theme-selector.jpg" alt="Theme selector" width="100%"></td>
    <td align="center"><strong>Deep-Sea Whale Song</strong><br><img src="docs/images/themes/whale-song.jpg" alt="Deep-Sea Whale Song theme" width="100%"></td>
  </tr>
  <tr>
    <td align="center"><strong>Nautical Chart</strong><br><img src="docs/images/themes/nautical-chart.jpg" alt="Nautical Chart theme" width="100%"></td>
    <td align="center"><strong>Phosphor Terminal</strong><br><img src="docs/images/themes/phosphor.jpg" alt="Phosphor Terminal theme" width="100%"></td>
  </tr>
  <tr>
    <td align="center"><strong>Bauhaus Signal</strong><br><img src="docs/images/themes/bauhaus-signal.jpg" alt="Bauhaus Signal theme" width="100%"></td>
    <td align="center"><strong>Soft Porcelain</strong><br><img src="docs/images/themes/soft-porcelain.jpg" alt="Soft Porcelain theme" width="100%"></td>
  </tr>
</table>

DSH Tunnel can launch a local DSH instance, create local SSH tunnels to remote DSH instances, and open the corresponding WebUI in your default browser.

## Features

- Launch, stop, and open a local DSH instance
- Save and manage multiple remote DSH hosts
- Securely access remote WebUIs through SSH local port forwarding
- Connect to multiple DSH instances at the same time using independent local ports
- Open the default browser automatically when a connection is ready
- Access common actions from the macOS menu bar or Windows system tray
- Choose from five themes: Deep-Sea Whale Song, Nautical Chart, Phosphor Terminal, Bauhaus Signal, and Soft Porcelain
- Use the system SSH configuration, keys, and SSH Agent, with in-app host verification and a dedicated key for first-time pairing

## Supported Platforms

- Apple Silicon Mac running macOS 12.0 or later
- Windows x64

## Installation

Quit the old app from the menu bar or system tray before upgrading. Version 1.0.2 reuses your hosts, theme, launch command and application SSH key. The Windows installer attempts to remove the previous per-user installation while keeping your data. When using the portable edition, quit the old app yourself.

### macOS

1. Download `DSH.Tunnel-<version>-macos-arm64.dmg`.
2. Open the DMG and drag `DSH Tunnel.app` into Applications.
3. Launch DSH Tunnel from Applications.

The current macOS package uses an ad-hoc signature and is not notarized by Apple. On first launch, macOS may require confirmation under **System Settings → Privacy & Security**.

A matching `.sha256` file is provided for integrity verification:

```bash
shasum -a 256 -c DSH.Tunnel-<version>-macos-arm64.dmg.sha256
```

### Windows

1. Download `DSH-Tunnel-Setup-<version>-x64.exe`, run it, and complete the setup wizard.
2. Alternatively, download `DSH-Tunnel-Portable-<version>-x64.exe` and run it without installation.
3. Launch DSH Tunnel from the Start menu, desktop shortcut, or portable executable.

The portable edition extracts its launch tools to `%LOCALAPPDATA%\DSH Tunnel\runtime` on first launch. WebView2 also stores runtime data in `%LOCALAPPDATA%\app.dshtunnel.client`.

The current Windows package is not signed with a trusted code-signing certificate, so Windows may display an **Unknown publisher** warning.

## Remote Artifact Preview Plugin

Client 1.0.2 includes plugin 0.1.15. If Settings reports an incomplete plugin configuration after you move or upgrade the app, stop local DSH and choose **Reinstall**. The package is kept in `~/.dsh-tunnel/packages/`.

Supported DSH Web versions are `0.2.1-rc.2`, `0.2.2-rc.5`, `0.3.0-rc.4`, `0.3.0-rc.5` and `0.4.0-rc.1`. For these 0.3 and 0.4 releases use Node.js `^24.22.3 || >=26.13.1`. Update the preview plugin on each Web host. Upgrading the launcher alone does not update plugins on remote machines.

DSH Artifact Preview is a companion plugin for DSH Tunnel, not a standalone application. DSH Tunnel creates the SSH tunnel and marks the remote WebUI, while the plugin runs on the device that actually hosts DSH and safely reads generated HTML, HTM, SVG, PNG, JPG, JPEG, WebP, GIF, and AVIF artifacts. Clicking a file in the remote session's Produced row, or the same artifact name when DSH recognizes it in the closing response, opens the preview in the browser on the device you are currently using.

The plugin does not change local DSH pages or intercept ordinary URLs, arbitrary text, or file mentions that DSH has not recognized as artifacts. Unsupported formats keep the native DSH behavior. Text previews are limited to 5 MiB and image previews to 20 MiB; image signatures are verified, and only regular files inside the session workspace can be read. Preview content cannot access external networks, submit forms, open popups, navigate the top-level page, or trigger downloads.

### Where to Install It

Install the plugin on the device running the target DSH instance, not only on the device from which you are browsing. For example:

- Mac using DSH Tunnel to reach DSH on Windows: install the plugin on Windows.
- Windows using DSH Tunnel to reach DSH on Mac: install the plugin on Mac.
- Local DSH only: the plugin is not required for artifact preview, and local pages keep the native DSH behavior.

### Installation

The client shows the local installation state under **Settings → Remote Artifact Preview Plugin**. After stopping local DSH, click **Install Plugin** or **Update Plugin**. This changes only the current device's DSH `web` profile and never silently modifies a remote device.

To install it on another device, preferably open DSH Tunnel on that device and click **Install Plugin**. You can also install it manually:

1. Download the plugin `.tgz` from the matching [GitHub Release](https://github.com/Liu-Bot24/dsh-tunnel-client/releases/latest) and keep it in a dedicated directory.
2. On the target device, use the downloaded filename, for example:

```bash
dsh plugin --profile web add ./dsh-plugin-artifact-preview-0.1.15.tgz
```

3. Restart DSH on that device.

To remove the plugin:

```bash
dsh plugin --profile web remove dsh-plugin-artifact-preview
```

The plugin source is maintained with the main project under [`plugins/artifact-preview`](plugins/artifact-preview).

## Requirements

- Windows requires the [Microsoft Edge WebView2 Evergreen Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). Setup downloads it if missing. Install it before running the portable edition.
- A working OpenSSH client installed on the system
- Node.js with `npx` for the default launch command; a custom command must be runnable on the current device
- SSH enabled on remote hosts, with either an existing key or the account password available for first-time pairing
- The remote DSH WebUI reachable from its own host at `127.0.0.1:<port>`

On first connection, DSH Tunnel displays the target device's SSH host-key fingerprint. Verify it through a trusted channel; after confirmation, you can enter the target account's login password once so the client can generate a dedicated key and install its public key. DSH Tunnel checks that it can log in with the new key. For Windows administrator accounts, check the server’s `administrators_authorized_keys` configuration if verification fails. If a jump host prevents a direct scan, the app tries system SSH with strict host-key checks.

## Launching Local DSH

The local DSH entry is always the first item in the host list.

1. Select **Local DSH**.
2. Click **Launch and Open**.
3. DSH Tunnel starts DSH and opens the WebUI when the service is ready.

The default port is `3080`. Use **Edit** to change the display name or launch port; a new port takes effect the next time DSH starts. The client stops only DSH processes that it launched itself and does not terminate externally managed instances.

**Settings → Local DSH Launch Command** defaults to `npx --yes @deepseek-ai/dsh`. The client appends `web`, the local port, and `--no-open` when the selected DSH version supports it. You may replace the command body with `dsh`, a versioned NPX command, or an absolute executable path; stop local DSH before changing it. The command is stored only on the current device and must not contain passwords or tokens.

## Connecting to Remote DSH

Click **Add Host** and enter:

- **Display name**: Used only in the host list
- **SSH address**: An IP address, hostname, or `Host` alias from SSH config
- **SSH user**: Optional; leave blank to use SSH config
- **SSH port**: Optional; leave blank to use SSH config or port `22`
- **DSH port**: The DSH listening port on the remote host; default `3080`
- **Local port**: The port used by the local browser to access this DSH instance

Save the host and click **Connect and Open**. If an existing SSH key already works, the client connects immediately. Otherwise, the first-time pairing dialog asks you to verify the host fingerprint and enter the target account's login password once. Future connections use the dedicated app key without asking for the password again.

DSH `0.1.2-rc.1` and newer mint a process-level startup token for the WebUI. If the remote DSH was also launched by DSH Tunnel on that host, the two clients complete the initial authentication automatically over the existing SSH connection. The startup URL exists only in a current-user, process-lifetime handoff file, is removed when DSH stops, and is never written to host settings or logs. If another terminal or service launched the remote DSH, DSH Tunnel cannot obtain or forge its token: for the first visit, replace the port in the URL printed by that DSH with the local forwarding port and open it once in the browser; later **Open** actions can reuse the browser session.

For example, if the local port is `13080`, the browser opens:

```text
http://127.0.0.1:13080/
```

Each host must use a different local port. Local DSH and multiple remote DSH connections can run simultaneously as long as their ports do not conflict.

## Menu Bar and System Tray

On macOS, closing the main window keeps DSH Tunnel running in the menu bar. The menu can restore the window, open a WebUI, connect or disconnect remote hosts, and quit the application.

On Windows, the system tray remains available while the window is minimized. Closing the main window exits the application. On exit, DSH Tunnel stops the DSH process and SSH tunnels that it launched. If a process cannot be stopped safely, the client preserves its state and offers a retry.

## Configuration and Privacy

DSH Tunnel stores connection settings such as display names, SSH addresses, SSH users, and ports. A dedicated SSH key generated during first-time pairing is stored in the `ssh/` subdirectory of the platform application-data directory; only its public key is installed on the target device.

DSH Tunnel does not store:

- SSH passwords
- SSH Agent credentials
- DSH account credentials

Configuration files are stored in the platform application-data directory:

- macOS: `~/Library/Application Support/DSH Tunnel/`
- Windows: `%APPDATA%\DSH Tunnel\`

If the host configuration is corrupted, the client backs up the original file before restoring defaults. If it cannot back up or write the file safely, it runs in read-only mode without overwriting the original data.

## Running from Source

Install Node.js 22.19 or later, npm, stable Rust and Tauri CLI 2. On macOS, install the Xcode Command Line Tools. Windows requires the MSVC Rust toolchain, the Desktop development with C++ workload in Visual Studio Build Tools, and WebView2.

Run these commands at the repository root. Skip the first line if Tauri CLI 2 is already installed.

```bash
cargo install tauri-cli --locked --version "^2"
npm ci
npm start
```

Run the tests and syntax checks:

```bash
npm test
npm run check
```

## Building Installers

After installing the dependencies, run the first command on Apple Silicon macOS or the second on Windows x64.

```bash
npm run package:mac
npm run package:win
```

macOS outputs:

```text
dist/mac/DSH.Tunnel-<version>-macos-arm64.dmg
dist/mac/DSH.Tunnel-<version>-macos-arm64.dmg.sha256
```

Windows x64 outputs:

```text
dist/DSH-Tunnel-Setup-<version>-x64.exe
dist/DSH-Tunnel-Portable-<version>-x64.exe
```

Public distribution should use Apple Developer ID signing and notarization for macOS, and trusted code signing for Windows.

## License

DSH Tunnel is available under the MIT License.

## Friends

- [LINUX DO](https://linux.do/) — A community of idealists
