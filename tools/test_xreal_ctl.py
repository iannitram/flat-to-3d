#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Unit tests for tools/xreal-ctl.py (#512)."""

from __future__ import annotations

import asyncio
import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parent.parent
_XREAL_DIR = _REPO_ROOT / "third_party" / "xreal"
if str(_XREAL_DIR) not in sys.path:
    sys.path.insert(0, str(_XREAL_DIR))

import xreal_one_protocol as xp  # noqa: E402

_SPEC = importlib.util.spec_from_file_location("xreal_ctl", _REPO_ROOT / "tools" / "xreal-ctl.py")
assert _SPEC and _SPEC.loader
xreal_ctl = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(xreal_ctl)


class FakeXrealOne:
    def __init__(self, wear: bool = True, sleep: int = 2, edid: int = 5) -> None:
        self.wear = wear
        self.sleep = sleep
        self.edid = edid
        self.requests: list[tuple[int, bytes]] = []

    async def get_wear_detection(self) -> bool:
        return self.wear

    async def set_wear_detection(self, on: bool) -> None:
        self.wear = on

    async def get_sleep_level(self) -> int:
        return self.sleep

    async def set_sleep_level(self, level: int) -> None:
        self.sleep = level

    async def _request(self, op: int, body: bytes) -> dict[int, int]:
        self.requests.append((int(op), body))
        if int(op) == int(xreal_ctl.ExtOp.GET_EDID):
            return {1: 0, 2: self.edid}
        if int(op) == int(xreal_ctl.ExtOp.SET_EDID):
            return {1: 0}
        if int(op) == int(xreal_ctl.ExtOp.SET_INPUT_MODE):
            return {1: 0}
        return {1: 0}


class TestXrealCtl(unittest.TestCase):
    def test_keep_awake_saves_and_restores_idempotently(self) -> None:
        async def run() -> None:
            client = FakeXrealOne(wear=True, sleep=3)
            with tempfile.TemporaryDirectory() as tmp:
                state_file = Path(tmp) / "state.json"

                on1 = await xreal_ctl.cmd_keep_awake(client, True, state_file)
                self.assertEqual(on1["keep_awake"], "on")
                self.assertFalse(client.wear)
                self.assertEqual(client.sleep, 5)
                self.assertTrue(state_file.exists())

                # Second "on" must not overwrite saved original state (wear=True, sleep=3)
                on2 = await xreal_ctl.cmd_keep_awake(client, True, state_file)
                self.assertEqual(on2["keep_awake"], "on")

                off = await xreal_ctl.cmd_keep_awake(client, False, state_file)
                self.assertEqual(off["keep_awake"], "off")
                self.assertTrue(client.wear)
                self.assertEqual(client.sleep, 3)
                self.assertFalse(state_file.exists())

        asyncio.run(run())

    def test_mode_and_edid_opcodes_and_bodies(self) -> None:
        async def run() -> None:
            client = FakeXrealOne(edid=9)
            res_2d = await xreal_ctl.cmd_mode(client, "2d")
            self.assertEqual(res_2d["value"], 0)
            res_sbs = await xreal_ctl.cmd_mode(client, "sbs")
            self.assertEqual(res_sbs["value"], 1)
            res_edid = await xreal_ctl.cmd_edid(client, "get", None)
            self.assertEqual(res_edid["edid"], 9)

            self.assertEqual(
                client.requests,
                [
                    (0x2822, xp.set_int_body(0)),
                    (0x2822, xp.set_int_body(1)),
                    (0x275E, xp.GET_BODY),
                ],
            )

        asyncio.run(run())


if __name__ == "__main__":
    unittest.main()
