# DeepFilterNet (`heavy`) on desktop

DeepFilterNet3 is the best noise reduction the client offers. It is not in the
installer - the library is 12-17 MB - so it is installed on demand, on the
machine that uses it.

## 30 seconds

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/Novyse/packages/main/audio-sdk/scripts/install-dfn.sh | sh
```

Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/Novyse/packages/main/audio-sdk/scripts/install-dfn.ps1 -OutFile "$env:TEMP\install-dfn.ps1"
powershell -ExecutionPolicy Bypass -File "$env:TEMP\install-dfn.ps1"
```

Restart Novyse and select DeepFilterNet.

## Requirements

Linux x86_64/arm64, macOS arm64/x86_64 or Windows x86_64. 24 MB of disk.

On Linux the prebuilt library needs glibc 2.28 or newer (Ubuntu 20.04+,
Debian 10+, Fedora 29+). On musl or an older distribution use `--build`, which needs Rust (and, on Windows, the Visual Studio Build Tools).

## What the script does

It downloads the prebuilt `libdf` for your platform (13 MB, pinned version and checksum), extracts it with the DFN3 model and the licences, and installs them in the directory below. `--build` / `-Build` compiles libdf from the pinned upstream sources instead.

## Where the files go

| OS | Directory |
|---|---|
| Linux | `~/.local/share/novyse/audio/dfn/` (honours `$XDG_DATA_HOME`) |
| macOS | `~/Library/Application Support/novyse/audio/dfn/` |
| Windows | `%LOCALAPPDATA%\Novyse\audio\dfn\` |

`libdf.so` / `libdf.dylib` / `df.dll`, `DeepFilterNet3_onnx.tar.gz`,
`provenance.json`, licences.

## Remove

```sh
rm -rf ~/.local/share/novyse/audio/dfn                   # Linux
rm -rf ~/Library/Application\ Support/novyse/audio/dfn   # macOS
```

Windows, PowerShell:

```powershell
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\Novyse\audio\dfn"
```

Windows, Command Prompt:

```bat
rmdir /s /q "%LOCALAPPDATA%\Novyse\audio\dfn"
```

Upstream DeepFilterNet and its model weights are MIT OR Apache-2.0.
