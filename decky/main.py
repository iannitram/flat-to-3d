"""Decky Loader Python backend shim for the Flat to 3D engine.

Architectural role
------------------
In SteamOS Game Mode, Decky Loader runs this module inside its plugin Python host and exposes
``Plugin.engine(args)`` to the TypeScript Quick Access Menu UI (``decky/src/``). All catalog,
recipe, display-state, switch, launch-option, and ``doctor`` logic stays in the Rust binary
``bin/flat3d-inject``: this shim's sole responsibility is to execute ``flat3d-inject <args> --json``
asynchronously with clean environment variables, permission repair after zip extraction, process-group
timeout cleanup, and guaranteed ``Response`` JSON envelope recovery.
"""
import asyncio
import json
import logging
import os
import signal

try:
    import decky
except ImportError:
    decky = None


# Bundled Rust CLI binary packaged at ``<plugin-root>/bin/flat3d-inject`` by ``packaging/build-decky.sh``.
ENGINE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bin", "flat3d-inject")
_MODES_FIXED = False


def _failure(command: str, code: str, message: str) -> dict:
    """Construct a synthetic ``ok: False`` contract envelope matching ``crates/engine/src/api.rs``."""
    return {"ok": False, "command": command, "error": {"code": code, "message": message}}


def _env() -> dict:
    """Build the subprocess environment for ``flat3d-inject`` under Decky's service context.

    Decky Loader runs plugins under a systemd service whose environment can omit per-user session
    variables. Populating ``XDG_RUNTIME_DIR``, ``DBUS_SESSION_BUS_ADDRESS``, and ``FLAT3D_SRC_DIR``
    ensures the engine finds runtime state under ``/run/user/<uid>`` and bundled ``recipes/``,
    ``displays/``, and ``systems/`` next to ``bin/``.
    """
    env = os.environ.copy()
    engine_dir = os.path.dirname(ENGINE)
    env.setdefault("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
    env.setdefault("DBUS_SESSION_BUS_ADDRESS", f"unix:path=/run/user/{os.getuid()}/bus")
    env.setdefault("FLAT3D_SRC_DIR", engine_dir)
    return env


def _fix_modes() -> None:
    """Ensure ``flat3d-inject`` and ``flat3d-run`` carry ``0755`` permissions once per plugin load.

    Decky's zip installer can strip executable bits when unpacking plugin archives into
    ``~/homebrew/plugins/flat-to-3d/``. Running ``chmod(0o755)`` idempotently prevents ``EACCES``
    both when Decky invokes ``flat3d-inject`` and when Steam invokes ``flat3d-run %command%``.
    """
    global _MODES_FIXED
    if _MODES_FIXED:
        return
    engine_dir = os.path.dirname(ENGINE)
    paths = (
        ENGINE,
        os.path.join(engine_dir, "flat3d-run"),
    )
    for path in paths:
        try:
            os.chmod(path, 0o755)
        except OSError:
            pass
    _MODES_FIXED = True


async def run_engine(*args: str, timeout: float = 30.0) -> dict:
    """Invoke ``flat3d-inject <args> --json`` in its own session and return one JSON envelope dict.

    Invariants:
    - Never raises to the frontend except on ``asyncio.CancelledError`` (after killing the child
      process group); missing binaries map to ``io`` and timeouts or non-JSON crashes map to
      ``command-failed``.
    - Preserves structured ``{"ok": ...}`` envelopes verbatim even on non-zero exit codes (such as
      exit ``1`` for refused commands or red ``doctor`` reports, and exit ``2`` for usage errors).
    """
    command = args[0] if args else ""
    _fix_modes()
    try:
        proc = await asyncio.create_subprocess_exec(
            ENGINE, *args, "--json", stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE, env=_env(), start_new_session=True,
        )
    except OSError as e:
        return _failure(command, "io", f"cannot run the engine: {e}")

    communication = asyncio.create_task(proc.communicate())
    try:
        stdout, _stderr = await asyncio.wait_for(asyncio.shield(communication), timeout)
    except asyncio.TimeoutError:
        await _stop_engine(proc, communication)
        return _failure(command, "command-failed", f"timed out after {timeout:g}s")
    except asyncio.CancelledError:
        await _stop_engine(proc, communication)
        raise

    detail = stdout.decode(errors="replace").strip()
    try:
        result = json.loads(detail)
    except (json.JSONDecodeError, TypeError):
        result = None
    if isinstance(result, dict) and isinstance(result.get("ok"), bool):
        return result
    return _failure(
        command, "command-failed",
        f"engine printed invalid JSON (exit code {proc.returncode}): {detail[:200]}",
    )


async def _stop_engine(proc, communication) -> None:
    """Kill the engine's entire process group (``start_new_session=True``) and drain pipes cleanly."""
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    await communication


class Plugin:
    """Decky Loader plugin lifecycle and RPC entrypoint exposed to ``@decky/api`` ``callable``."""

    def __init__(self) -> None:
        self.log = decky.logger if decky is not None else logging.getLogger("flat3d")

    async def engine(self, args: list) -> dict:
        """Single generic RPC method forwarding stringified CLI tokens to :func:`run_engine`."""
        return await run_engine(*[str(a) for a in args])

    async def _main(self) -> None:
        """Decky startup hook: repair bundled binary permissions before the first launch."""
        _fix_modes()

    async def _unload(self) -> None:
        """Decky teardown hook: stateless backend holds no background daemons or open handles."""
        return None
