#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Host-side control CLI for XREAL One / One Pro glasses (#512).

Uses the TCP 169.254.2.1:52999 protobuf control channel imported in
`third_party/xreal/xreal_one_protocol.py` (MIT, btolfa/xreal-deck) plus
extended display/EDID opcodes documented by `MarkPronkin/unbound-protocol` (MIT).
"""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import sys
from enum import IntEnum
from pathlib import Path
from typing import Any

_REPO_ROOT = Path(__file__).resolve().parent.parent
_XREAL_DIR = _REPO_ROOT / "third_party" / "xreal"
if str(_XREAL_DIR) not in sys.path:
    sys.path.insert(0, str(_XREAL_DIR))

import xreal_one_protocol as xp  # noqa: E402


class ExtOp(IntEnum):
    """Additional XREAL One opcodes from MarkPronkin/unbound-protocol (MIT)."""

    GET_EDID = 0x275E
    SET_EDID = 0x275F
    SET_INPUT_MODE = 0x2822


SLEEP_NEVER = 5
DEFAULT_WEAR_DETECTION = True
DEFAULT_SLEEP_LEVEL = 2


def default_state_path() -> Path:
    xdg = os.environ.get("XDG_STATE_HOME")
    base = Path(xdg) if xdg else Path.home() / ".local" / "state"
    return base / "flat-to-3d" / "xreal-awake-state.json"


async def _safe_query(coro: Any) -> Any:
    try:
        return await coro
    except xp.XrealError as exc:
        return f"error: {exc}"


async def cmd_status(client: xp.XrealOne) -> dict[str, Any]:
    edid_val: Any
    try:
        resp = await client._request(ExtOp.GET_EDID, xp.GET_BODY)
        edid_val = resp.get(2, 0)
    except xp.XrealError as exc:
        edid_val = f"error: {exc}"

    return {
        "version": await _safe_query(client.get_version()),
        "wear_detection": await _safe_query(client.get_wear_detection()),
        "sleep_level": await _safe_query(client.get_sleep_level()),
        "spatial_mode": await _safe_query(client.get_spatial_mode()),
        "ultrawide": await _safe_query(client.get_ultrawide()),
        "edid": edid_val,
    }


async def cmd_keep_awake(client: xp.XrealOne, enable: bool, state_path: Path) -> dict[str, Any]:
    if enable:
        if not state_path.exists():
            saved = {
                "wear_detection": await client.get_wear_detection(),
                "sleep_level": await client.get_sleep_level(),
            }
            state_path.parent.mkdir(parents=True, exist_ok=True)
            state_path.write_text(json.dumps(saved, indent=2) + "\n", encoding="utf-8")
        await client.set_wear_detection(False)
        await client.set_sleep_level(SLEEP_NEVER)
        return {
            "keep_awake": "on",
            "wear_detection": await client.get_wear_detection(),
            "sleep_level": await client.get_sleep_level(),
            "state_file": str(state_path),
        }

    wear = DEFAULT_WEAR_DETECTION
    sleep = DEFAULT_SLEEP_LEVEL
    if state_path.exists():
        data = json.loads(state_path.read_text(encoding="utf-8"))
        wear = bool(data.get("wear_detection", DEFAULT_WEAR_DETECTION))
        sleep = int(data.get("sleep_level", DEFAULT_SLEEP_LEVEL))
        state_path.unlink()
    await client.set_wear_detection(wear)
    await client.set_sleep_level(sleep)
    return {
        "keep_awake": "off",
        "wear_detection": await client.get_wear_detection(),
        "sleep_level": await client.get_sleep_level(),
    }


async def cmd_mode(client: xp.XrealOne, mode: str) -> dict[str, Any]:
    val = 1 if mode == "sbs" else 0
    resp = await client._request(ExtOp.SET_INPUT_MODE, xp.set_int_body(val))
    return {"mode": mode, "value": val, "response": resp}


async def cmd_edid(client: xp.XrealOne, action: str, value: int | None) -> dict[str, Any]:
    if action == "get":
        resp = await client._request(ExtOp.GET_EDID, xp.GET_BODY)
        return {"edid": resp.get(2, 0), "response": resp}
    if value is None:
        raise ValueError("edid set requires an integer selector")
    resp = await client._request(ExtOp.SET_EDID, xp.set_int_body(value))
    return {"edid_set": value, "response": resp}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Control XREAL One / One Pro glasses (#512)")
    parser.add_argument("--host", default=xp.HOST, help=f"Control host (default {xp.HOST})")
    parser.add_argument("--port", type=int, default=xp.PORT, help=f"Control port (default {xp.PORT})")
    parser.add_argument("--timeout", type=float, default=xp.TIMEOUT, help="TCP timeout seconds")
    parser.add_argument("--state-file", type=Path, default=default_state_path(), help="Keep-awake state file")

    sub = parser.add_subparsers(dest="cmd", required=True)
    sub.add_parser("status", help="Query firmware, wear-detection, sleep-level, spatial-mode, EDID")

    ka = sub.add_parser("keep-awake", help="Toggle desk-testing keep-awake (wear-detection + sleep)")
    ka.add_argument("state", choices=("on", "off"))

    md = sub.add_parser("mode", help="Send SET_INPUT_MODE (0x2822): 2d (0) or sbs (1)")
    md.add_argument("target", choices=("2d", "sbs"))

    ed = sub.add_parser("edid", help="Get or set EDID selector (0x275E / 0x275F)")
    ed.add_argument("action", choices=("get", "set"))
    ed.add_argument("value", nargs="?", type=int)

    sub.add_parser("recenter", help="Recenter virtual screen")
    return parser


async def run_cli(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    client = await xp.XrealOne.connect(args.host, args.port, timeout_s=args.timeout)
    try:
        if args.cmd == "status":
            out = await cmd_status(client)
        elif args.cmd == "keep-awake":
            out = await cmd_keep_awake(client, args.state == "on", args.state_file)
        elif args.cmd == "mode":
            out = await cmd_mode(client, args.target)
        elif args.cmd == "edid":
            out = await cmd_edid(client, args.action, args.value)
        elif args.cmd == "recenter":
            await client.recenter()
            out = {"recenter": "ok"}
        else:
            raise ValueError(f"unknown command: {args.cmd}")
        print(json.dumps(out, indent=2, default=str))
        return 0
    finally:
        await client.close()


def main() -> int:
    try:
        return asyncio.run(run_cli())
    except xp.XrealError as exc:
        print(f"xreal-ctl: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
