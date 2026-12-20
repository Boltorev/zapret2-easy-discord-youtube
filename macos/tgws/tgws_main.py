#!/usr/bin/env python3
"""Zapret2 Easy — headless own TG WS proxy helper.

A small standalone bridge process for Telegram Desktop: accepts MTProto proxy
connections on 127.0.0.1 and forwards them through Telegram WebSocket
connections (direct or Cloudflare fallback). It is built from our own
modified proxy core and is controlled by the Zapret2 Easy desktop app.

The MTProto/WebSocket bridge implementation in ./proxy is based on the MIT
licensed Flowseal/tg-ws-proxy project (see LICENSE-flowseal-tg-ws-proxy.txt),
adapted here into a headless helper with a local JSON config and no tray/UI,
no updater and no remote domain-list fetching.
"""
from __future__ import annotations

import asyncio
import json
import logging
import logging.handlers
import os
import sys
from pathlib import Path

APP_NAME = "Zapret2EasyTGWS"
PORTABLE_DIR_NAME = "ZapretTgWsProxy_data"
CONFIG_NAME = "config.json"
LOG_NAME = "proxy.log"


def _base_dir() -> Path:
    if getattr(sys, "frozen", False):
        return Path(sys.executable).resolve().parent
    return Path(__file__).resolve().parent


def _portable_dir(base: Path, force: bool) -> Path:
    portable = base / PORTABLE_DIR_NAME
    if force or portable.is_dir():
        portable.mkdir(parents=True, exist_ok=True)
        return portable
    portable.mkdir(parents=True, exist_ok=True)
    return portable


def _random_secret() -> str:
    return os.urandom(16).hex()


def _default_config() -> dict:
    return {
        "host": "127.0.0.1",
        "port": 1443,
        "secret": _random_secret(),
        "dc_ip": ["2:149.154.167.220", "4:149.154.167.220"],
        "verbose": False,
        "buf_kb": 256,
        "pool_size": 4,
        "cfproxy": True,
        "h2": True,
        "cfproxy_user_domain_enabled": False,
        "cfproxy_user_domain": [],
        "cfproxy_worker_enabled": False,
        "cfproxy_worker_domain": [],
        "force_test_dc": False,
        "no_secure": False,
        "log_max_mb": 5,
    }


def load_config(portable_dir: Path) -> dict:
    cfg = _default_config()
    path = portable_dir / CONFIG_NAME
    if path.is_file():
        try:
            data = json.loads(path.read_text(encoding="utf-8-sig"))
            if isinstance(data, dict):
                for key, value in data.items():
                    cfg[key] = value
        except Exception as exc:
            print(f"{APP_NAME}: failed to read {path}: {exc}", file=sys.stderr)
    else:
        try:
            path.write_text(json.dumps(cfg, indent=2), encoding="utf-8")
        except OSError:
            pass
    return cfg


def coerce_list(value) -> list[str]:
    if isinstance(value, str):
        return [x.strip() for x in value.replace(",", " ").replace(";", " ").split() if x.strip()]
    if isinstance(value, (list, tuple)):
        out = []
        for item in value:
            if isinstance(item, str) and item.strip():
                out.append(item.strip())
        return out
    return []


def setup_logging(portable_dir: Path, verbose: bool, log_max_mb: float) -> None:
    from proxy.utils import DomainCensorFilter

    root = logging.getLogger()
    root.setLevel(logging.DEBUG if verbose else logging.INFO)
    fmt = logging.Formatter("%(asctime)s  %(levelname)-5s  %(message)s", datefmt="%H:%M:%S")

    try:
        max_bytes = max(32 * 1024, int(float(log_max_mb) * 1024 * 1024))
        fh = logging.handlers.RotatingFileHandler(
            portable_dir / LOG_NAME,
            maxBytes=max_bytes,
            backupCount=1,
            encoding="utf-8",
        )
        fh.setFormatter(fmt)
        fh.addFilter(DomainCensorFilter())
        root.addHandler(fh)
    except Exception:
        pass

    if not getattr(sys, "frozen", False):
        ch = logging.StreamHandler(sys.stdout)
        ch.setFormatter(fmt)
        ch.addFilter(DomainCensorFilter())
        root.addHandler(ch)

    for noisy in ("asyncio", "httpx", "httpcore", "h2"):
        logging.getLogger(noisy).setLevel(logging.WARNING)


def apply_config(cfg: dict) -> str:
    from proxy.config import coerce_domain_list, parse_dc_ip_list, proxy_config

    try:
        port = int(cfg.get("port", 1443))
    except (TypeError, ValueError):
        port = 1443
    port = max(1024, min(65535, port))

    secret = str(cfg.get("secret", "")).strip().lower()
    if len(secret) != 32:
        secret = _random_secret()
    try:
        bytes.fromhex(secret)
    except ValueError:
        secret = _random_secret()

    dc_entries = coerce_list(cfg.get("dc_ip"))
    if not dc_entries:
        dc_entries = ["2:149.154.167.220", "4:149.154.167.220"]
    try:
        dc_redirects = parse_dc_ip_list(dc_entries)
    except ValueError:
        dc_redirects = {2: "149.154.167.220", 4: "149.154.167.220"}

    proxy_config.host = str(cfg.get("host") or "127.0.0.1")
    proxy_config.port = port
    proxy_config.secret = secret
    proxy_config.dc_redirects = dc_redirects
    try:
        buf_kb = int(cfg.get("buf_kb", 256))
    except (TypeError, ValueError):
        buf_kb = 256
    proxy_config.buffer_size = max(4, buf_kb) * 1024
    try:
        pool_size = int(cfg.get("pool_size", 4))
    except (TypeError, ValueError):
        pool_size = 4
    proxy_config.pool_size = max(0, pool_size)
    proxy_config.fallback_cfproxy = bool(cfg.get("cfproxy", True))
    proxy_config.cfproxy_h2_media = bool(cfg.get("h2", True))
    proxy_config.disable_secure = bool(cfg.get("no_secure", False))
    proxy_config.force_test_dc = bool(cfg.get("force_test_dc", False))
    proxy_config.proxy_protocol = False
    proxy_config.fake_tls_domain = str(cfg.get("fake_tls_domain") or "").strip()

    user_domains = []
    if cfg.get("cfproxy_user_domain_enabled", False):
        user_domains = coerce_list(cfg.get("cfproxy_user_domain"))
    proxy_config.cfproxy_user_domains = coerce_domain_list(user_domains)
    worker_domains = []
    if cfg.get("cfproxy_worker_enabled", False):
        worker_domains = coerce_list(cfg.get("cfproxy_worker_domain"))
    proxy_config.cfproxy_worker_domains = coerce_domain_list(worker_domains)
    return secret


def main() -> int:
    portable = "--portable" in sys.argv
    base = _base_dir()
    portable_dir = _portable_dir(base, portable)
    cfg = load_config(portable_dir)

    if str(base) not in sys.path:
        sys.path.insert(0, str(base))

    setup_logging(
        portable_dir,
        bool(cfg.get("verbose", False)),
        float(cfg.get("log_max_mb", 5) or 5),
    )
    log = logging.getLogger("zapret-tgws")
    try:
        secret = apply_config(cfg)
        from proxy.tg_ws_proxy import _run
        from proxy.config import proxy_config
    except Exception as exc:
        log.exception("initialization failed: %s", exc)
        return 2

    log.info(
        "%s starting: %s:%d, secret=%s, cfproxy=%s, h2=%s",
        APP_NAME,
        proxy_config.host,
        proxy_config.port,
        secret,
        proxy_config.fallback_cfproxy,
        proxy_config.h2_enabled,
    )
    try:
        asyncio.run(_run())
    except KeyboardInterrupt:
        log.info("shutting down")
    except Exception as exc:
        log.exception("proxy stopped with error: %s", exc)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
