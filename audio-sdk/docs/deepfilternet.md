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

The client probes the pack once when it starts (~200 ms, off the audio thread):
when it loads, DeepFilterNet becomes selectable in Settings → Comms → Voice;
when it does not, the entry stays disabled with a link to this guide.

## Requirements

Linux x86_64/arm64, macOS arm64/x86_64 or Windows x86_64. 24 MB of disk.

On Linux the prebuilt library needs glibc 2.28 or newer (Ubuntu 20.04+,
Debian 10+, Fedora 29+). On musl or an older distribution use `--build`, which needs Rust (and, on Windows, the Visual Studio Build Tools).

## What the script does

It downloads the prebuilt `libdf` for your platform (13 MB, pinned version and checksum), extracts it with the DFN3 model and the licences, and installs them in the directory below. `--build` / `-Build` compiles libdf from the pinned upstream sources instead.

## Where the files go

The pack sits inside the app's own data directory, next to the database and the
plugin cache, so uninstalling the app removes it too:

| OS | Production | Development (`--dev` / `-Dev`) |
|---|---|---|
| Linux | `~/.local/share/com.novyse.novyse/audio/dfn/` | `~/.local/share/com.novyse.dev.novyse/audio/dfn/` |
| macOS | `~/Library/Application Support/com.novyse/audio/dfn/` | `~/Library/Application Support/com.novyse.dev/audio/dfn/` |
| Windows | `%APPDATA%\Novyse\Novyse\audio\dfn\` | `%APPDATA%\Novyse\Novyse.dev\audio\dfn\` |

(`~/.local/share` honours `$XDG_DATA_HOME`.) `libdf.so` / `libdf.dylib` /
`df.dll`, `DeepFilterNet3_onnx.tar.gz`, `provenance.json`, licences.

The script defaults to the production build; pass `--dev` (PowerShell: `-Dev`)
when you install for a development build, which keeps its own folder.

## Remove

Delete the `audio/dfn` folder inside the app data directory above, or just
uninstall the app: the pack lives there, so both remove it.

```sh
rm -rf ~/.local/share/com.novyse.novyse/audio/dfn             # Linux, production
rm -rf ~/.local/share/com.novyse.dev.novyse/audio/dfn         # Linux, development
rm -rf ~/Library/Application\ Support/com.novyse/audio/dfn    # macOS, production
rm -rf ~/Library/Application\ Support/com.novyse.dev/audio/dfn # macOS, development
```

Windows, PowerShell:

```powershell
Remove-Item -Recurse -Force "$env:APPDATA\Novyse\Novyse\audio\dfn"
Remove-Item -Recurse -Force "$env:APPDATA\Novyse\Novyse.dev\audio\dfn"   # development
```

Windows, Command Prompt:

```bat
rmdir /s /q "%APPDATA%\Novyse\Novyse\audio\dfn"
```

Upstream DeepFilterNet and its model weights are MIT OR Apache-2.0.
