# Zapret2 Easy TG WS Proxy (own headless helper)

This folder contains the app's own Telegram MTProto → WebSocket bridge process,
`ZapretTgWsProxy`. It is a standalone CLI binary built from the source here and
controlled by the Zapret2 Easy desktop app (`macos/src/tgws.rs`): the app writes
`ZapretTgWsProxy_data/config.json` and starts the binary with `--portable`; the
helper listens on `127.0.0.1` and logs to `ZapretTgWsProxy_data/proxy.log`.

Differences from a tray distribution:

- headless; no tray, GUI or updater, so no extra window appears;
- reads the app-written JSON config directly;
- does not download a remote Cloudflare domain list at runtime;
- binary name `ZapretTgWsProxy`, portable data folder `ZapretTgWsProxy_data`.

The proxy core in `proxy/` is based on the MIT-licensed
[Flowseal/tg-ws-proxy](https://github.com/Flowseal/tg-ws-proxy) source
(commit `22e3bb111c68856f873bd1514be59afadc07e605`); see
`LICENSE-flowseal-tg-ws-proxy.txt`. It was adapted into this headless helper
with our own entry point, configuration handling, logging and build pipeline.

## Build

```sh
python3 -m pip install -r requirements.txt
python3 -m PyInstaller --noconfirm --clean --onefile \
  --name ZapretTgWsProxy \
  --collect-all certifi \
  tgws_main.py
```

The macOS GitHub Actions workflow builds a native binary for both `arm64` and
`x86_64` and bundles both inside `Zapret2 Easy.app/Contents/MacOS/runtime/`.
