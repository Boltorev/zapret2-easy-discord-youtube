# Zapret2 Easy для macOS

Порт Zapret2 Easy на macOS с тем же телефонным интерфейсом, что и в мобильном
приложении ZapretByeDPI (портрельное окно, светлая Material-тема, нижние вкладки,
экран списков доменов). В основе — кроссплатформенный Rust-движок `dpi-core`
(тот же, что используется в мобильном приложении) и `hev-socks5-tunnel` для TUN.

## Что внутри

- `src/` — интерфейс и логика (eframe/egui), движок, TUN, настройки.
- `vendor/dpi-core/` — встроенный движок dpi-core (SOCKS5 + first-flight desync).
- `assets/` — шрифты Roboto, иконка, стандартные списки доменов.
- `scripts/fetch-runtime.sh` — загрузка `hev-socks5-tunnel`.
- `tgws/` — наш собственный headless-хелпер Telegram WS-прокси (`ZapretTgWsProxy`),
  собранный из исходников `scripts/build-tgws.sh`; готовый бинарник Flowseal не используется.
- `scripts/build-tgws.sh` — сборка своего `ZapretTgWsProxy` через PyInstaller.
- `scripts/build-macos-app.sh` — сборка `Zapret2 Easy.app` и zip-архива.

## Пресеты

В приложении доступны родные пресеты мобильного приложения (`PER_HOST_YT`,
`SPLIT1`, `TLSREC`, `FAKE`, `MULTIDISORDER`, ...) и пресеты из репозитория
Zapret2 Easy (`AUTO`, `ALT1`–`ALT14`, `EXP`, `FAKE-TLS-AUTO`, `SIMPLE-FAKE`,
`general`, `YOUTUBE-WS`, `YOUTUBE-WS2`). Пресеты Zapret2 Easy читаются из
`presets/*.txt` (в бандле — `Contents/Resources/data/presets`) и отображаются
на примитивы dpi-core: `oob`/`oob_fixed`, `split`, `disorder`, `fake`.

`AUTO` использует рабочий профиль: относительный OOB SNI+6 для обычных хостов,
абсолютный OOB pos=4 для `googlevideo.com`, pos=3 для хостов X/Twimg.

Движок zapret2 (`winws2.exe`/Lua) и WinDivert под macOS недоступны, поэтому
Lua-десинки транслируются в эквивалентные стратегии dpi-core; это не побайтовый
запуск Lua-пресетов.

## Сборка на macOS

```sh
cd macos
sh ./scripts/build-tgws.sh
sh ./scripts/fetch-runtime.sh
cargo build --release
sh ./scripts/build-macos-app.sh
```

Готовый бандл и архив: `dist/Zapret2-Easy-arm64/Zapret2 Easy.app` и
`dist/Zapret2-Easy-macOS-arm64.zip` (для Intel — `x86_64`; универсальная
сборка обоих архитектур делается в GitHub Actions workflow `.github/workflows/macos.yml`).

TUN-режим требует прав root: запускайте приложение из терминала через
`sudo` либо переключитесь в режим «только SOCKS5-прокси» (127.0.0.1:1080),
который работает без root. Для TUN рядом с бинарником должен лежать
`hev-socks5-tunnel`.

## Проверка

```sh
cargo test
cargo check --target aarch64-apple-darwin
cargo check --target x86_64-apple-darwin
```
