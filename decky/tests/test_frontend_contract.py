"""Contract and Node-behavioral tests for the Game Mode Decky frontend (Issue ``#439``, X4b).

Executed by ``step_decky_py`` in ``tools/check.sh`` (``cd decky && python3 -m unittest discover``).
Locks:
1. ``decky/src/types.ts`` schema parity with ``crates/engine/src/api.rs`` via ``gen_types.py --check``.
2. ``decky/src/collection.ts`` (and all ``decky/src/*.{ts,tsx}``) obtaining the Steam collection
   name from the Rust engine with zero hard-coded ``"3D Ready"`` literals in code.
3. ``decky/src/engine.ts`` and ``decky/src/launch.ts`` omitting duplicate ``"--json"`` arguments
   (since ``decky/main.py`` appends ``"--json"`` once).
4. ``decky/src/panel.tsx`` top-to-bottom layout (glasses state -> errors -> ``works-now`` switches
   with switched-off games retained + empty-state ``Field``) and removal of pre-X1 Quest/link/health/
   tether/Auto-3D/toast/checkSetup UI clutter across ``decky/src/`` and ``decky/plugin.json``.
5. Runtime behavioral execution of ``engine.ts``, ``collection.ts``, and ``launch.ts`` under Node.js
   against fake Decky RPC and Steam ``window`` stores.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

DECKY_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = DECKY_DIR.parent
SRC_DIR = DECKY_DIR / "src"


def strip_ts_comments(source: str) -> str:
    """Strip ``//`` and ``/* ... */`` comments from TypeScript/TSX while preserving string literals."""
    out: list[str] = []
    i = 0
    n = len(source)
    while i < n:
        ch = source[i]
        nxt = source[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            i += 2
            while i < n and source[i] != "\n":
                i += 1
            continue
        if ch == "/" and nxt == "*":
            i += 2
            while i < n and not (source[i] == "*" and i + 1 < n and source[i + 1] == "/"):
                if source[i] == "\n":
                    out.append("\n")
                i += 1
            i += 2
            continue
        if ch in ('"', "'", "`"):
            quote = ch
            out.append(ch)
            i += 1
            while i < n:
                c = source[i]
                out.append(c)
                i += 1
                if c == "\\" and i < n:
                    out.append(source[i])
                    i += 1
                elif c == quote:
                    break
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def transpile_ts_module_to_cjs(source: str) -> str:
    """Lightweight type-erasure for ``engine.ts``, ``collection.ts``, and ``launch.ts`` in Node tests."""
    code = strip_ts_comments(source)
    code = re.sub(
        r"^\s*import\s+type\s+\{[\s\S]*?\}\s+from\s+['\"][^'\"]+['\"];?\s*$",
        "",
        code,
        flags=re.M,
    )
    code = re.sub(r"^\s*export\s+type\s+\{[^}]*\};?\s*$", "", code, flags=re.M)
    code = re.sub(
        r"^\s*export\s+type\s+[A-Za-z0-9_]+(?:<[^>]+>)?\s*=[\s\S]*?;\s*$",
        "",
        code,
        flags=re.M,
    )
    code = re.sub(r",\s*type\s+[A-Za-z0-9_]+", "", code)
    code = re.sub(
        r"^\s*import\s*\{([^}]+)\}\s*from\s*['\"]([^'\"]+)['\"];?",
        lambda m: f"const {{{m.group(1)}}} = __require({m.group(2)!r});",
        code,
        flags=re.M,
    )
    code = re.sub(
        r"export\s+async\s+function\s+engine<T>\(\.\.\.args:\s*string\[\]\)\s*:\s*Promise<Envelope<T>>",
        "async function engine(...args)",
        code,
    )
    code = re.sub(
        r"export\s+function\s+([A-Za-z0-9_]+)\s*\(([^)]*)\)\s*:\s*Promise<[^>{]+>",
        lambda m: f"function {m.group(1)}({_strip_param_types(m.group(2))})",
        code,
    )
    code = re.sub(
        r"async\s+function\s+([A-Za-z0-9_]+)\s*\(([\s\S]*?)\)\s*:\s*Promise<[^>{]+>",
        lambda m: f"async function {m.group(1)}({_strip_param_types(m.group(2))})",
        code,
    )
    code = re.sub(r"\bcallable\s*<[\s\S]*?>\s*\(", "callable(", code)
    code = re.sub(r"\bengine\s*<[^>]+>\s*\(", "engine(", code)
    code = re.sub(r"\bas\s+Envelope<[^>]+>", "", code)
    code = re.sub(
        r"undefined\s+as\s+unknown\s+as\s+Parameters<[\s\S]*?>\[1\]",
        "undefined",
        code,
    )
    code = re.sub(r"\(o\)\s*:\s*o\s+is\s+NonNullable<typeof\s+o>\s*=>", "(o) =>", code)
    code = re.sub(
        r"\b(let|const)\s+([A-Za-z0-9_]+)\s*:\s*(?:\{[^}]*\}|[^=;])+=",
        r"\1 \2 =",
        code,
    )
    exported: list[str] = ["engine"] if "async function engine(" in code else []
    for fn_name in re.findall(r"function\s+(syncCollection|syncLaunchOptions)\s*\(", code):
        exported.append(fn_name)
    for const_name in re.findall(r"^\s*export\s+const\s+([A-Za-z0-9_]+)\s*=", code, flags=re.M):
        exported.append(const_name)
    code = re.sub(
        r"^\s*export\s+const\s+([A-Za-z0-9_]+)\s*=\s*\(([^)]*)\)\s*=>",
        lambda m: f"const {m.group(1)} = ({_strip_param_types(m.group(2))}) =>",
        code,
        flags=re.M,
    )
    code = re.sub(r"\((ids):\s*number\[\]\)\s*=>", r"(\1) =>", code)
    code += "\nmodule.exports = { " + ", ".join(dict.fromkeys(exported)) + " };\n"
    return code


def _strip_param_types(params: str) -> str:
    items = []
    for raw in params.split(","):
        part = raw.strip()
        if not part:
            continue
        name = part.split(":", 1)[0].strip().rstrip("?")
        items.append(name)
    return ", ".join(items)


class DeckyFrontendContractTest(unittest.TestCase):
    """Verifies X4b (`#439`) contracts across `decky/plugin.json` and `decky/src/*.{ts,tsx}`."""

    def ts_files(self) -> list[Path]:
        files = sorted([*SRC_DIR.glob("*.ts"), *SRC_DIR.glob("*.tsx")])
        self.assertGreaterEqual(len(files), 6)
        return files

    def test_types_ts_matches_gen_types_check(self) -> None:
        proc = subprocess.run(
            [sys.executable, str(REPO_ROOT / "tools/decky/gen_types.py"), "--check"],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr or proc.stdout)

    def test_no_hardcoded_3d_ready_in_typescript_code(self) -> None:
        for path in self.ts_files():
            code = strip_ts_comments(path.read_text(encoding="utf-8"))
            self.assertNotIn(
                "3D Ready",
                code,
                f"{path.relative_to(REPO_ROOT)} must obtain the collection name from the engine",
            )

        collection_code = strip_ts_comments(
            (SRC_DIR / "collection.ts").read_text(encoding="utf-8")
        )
        self.assertIn("await collection()", collection_code)
        self.assertIn("initial.data.name", collection_code)
        self.assertIn("await collection(currentIds)", collection_code)
        self.assertIn("GetCollectionIDByUserTag", collection_code)
        self.assertIn("AddApps", collection_code)
        self.assertIn("RemoveApps", collection_code)
        self.assertIn("await c.Save()", collection_code)

    def test_no_duplicate_json_flag_in_typescript_code(self) -> None:
        for path in self.ts_files():
            code = strip_ts_comments(path.read_text(encoding="utf-8"))
            self.assertNotIn(
                '"--json"',
                code,
                f"{path.relative_to(REPO_ROOT)} must not pass --json (decky/main.py owns --json)",
            )
            self.assertNotIn(
                "'--json'",
                code,
                f"{path.relative_to(REPO_ROOT)} must not pass --json (decky/main.py owns --json)",
            )

        engine_code = strip_ts_comments((SRC_DIR / "engine.ts").read_text(encoding="utf-8"))
        self.assertIn(
            'engine<LaunchText>("launch", verb, "--appid", String(appid), "--options", options)',
            engine_code,
        )
        launch_code = strip_ts_comments((SRC_DIR / "launch.ts").read_text(encoding="utf-8"))
        self.assertIn("await launch(verb, id, cur)", launch_code)
        self.assertIn("SetAppLaunchOptions(id, r.data.options)", launch_code)

    def test_plugin_json_reflects_glasses_and_switches_contract(self) -> None:
        manifest_path = DECKY_DIR / "plugin.json"
        raw = manifest_path.read_text(encoding="utf-8")
        manifest = json.loads(raw)

        self.assertEqual(manifest["name"], "Dimensions")
        self.assertEqual(manifest["api_version"], 1)
        self.assertEqual(manifest["publish"]["tags"], ["3d", "sbs", "stereo"])
        desc = manifest["publish"]["description"]
        self.assertIn("glasses", desc.lower())
        self.assertIn("switches", desc.lower())

        lowered = raw.lower()
        for stale in ("vr", "quest", "link", "headset", "battery", "temperature", "tether"):
            self.assertNotIn(stale, lowered, f"stale token {stale!r} in decky/plugin.json")

    def test_panel_renders_glasses_state_errors_and_works_now_switches_in_order(self) -> None:
        panel_code = strip_ts_comments((SRC_DIR / "panel.tsx").read_text(encoding="utf-8"))

        for state in ('"not-connected"', "normal", '"3d"'):
            self.assertIn(state, panel_code)
        self.assertIn("glassesStatus.message", panel_code)
        self.assertIn('rows("all")', panel_code)
        self.assertIn('row.status === "works-now"', panel_code)
        self.assertIn('row.status === "build" && row.switch_on', panel_code)
        self.assertIn("checked={unifiedChecked}", panel_code)
        self.assertIn("description={row.flat_reason ?? row.status_label}", panel_code)
        self.assertIn("No supported 3D games installed.", panel_code)

        # Ensure switched-off `works-now` games are never filtered out of the toggle list.
        self.assertNotRegex(panel_code, r'row\.status === "works-now" && row\.switch_on')

        # Verify top-to-bottom JSX order: glasses state -> errors -> game ToggleField switches.
        return_idx = panel_code.index("return (")
        jsx = panel_code[return_idx:]
        glasses_pos = jsx.index("glassesStatus.message")
        errors_pos = jsx.index("[...pollErrors, ...errors]")
        switches_pos = jsx.index("<ToggleField")
        self.assertLess(glasses_pos, errors_pos)
        self.assertLess(errors_pos, switches_pos)

    def test_zero_legacy_quest_link_health_tether_auto3d_or_toast_clutter(self) -> None:
        self.assertFalse((SRC_DIR / "toasts.ts").exists())
        self.assertFalse((SRC_DIR / "toastpoll.ts").exists())

        forbidden_patterns = (
            r"\bquest\b",
            r"\bwivrn\b",
            r"\badb\b",
            r"\bgnirehtet\b",
            r"\btether\b",
            r"\bauto[_-]?3d\b",
            r"Auto 3D",
            r"\bbattery\b",
            r"\btemperature\b",
            r"\bheadset\b",
            r"\bstart3d\b",
            r"\bstop3d\b",
            r"Start 3D",
            r"Stop 3D",
            r"\btoasts?\b",
            r"\btoastpoll\b",
            r"\btoaster\b",
            r"\bToastBatch\b",
            r"\bTOAST_TITLE\b",
            r"\bLinkView\b",
            r"\bLinkSnapshot\b",
            r"\bLinkEvent\b",
            r"\bLinkReport\b",
            r"\bHealthView\b",
            r"\bcheckSetup\b",
            r"Check setup",
        )
        for path in self.ts_files():
            code = strip_ts_comments(path.read_text(encoding="utf-8"))
            scrubbed = code.replace('"link-not-ready"', '""')
            self.assertIsNone(
                re.search(r"\blink\b", scrubbed, re.IGNORECASE),
                f"stale `link` token in {path.relative_to(REPO_ROOT)}",
            )
            for pattern in forbidden_patterns:
                self.assertIsNone(
                    re.search(pattern, code, re.IGNORECASE),
                    f"forbidden token /{pattern}/ in {path.relative_to(REPO_ROOT)}",
                )

    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_runtime_behavior_of_engine_collection_and_launch_modules(self) -> None:
        engine_js = transpile_ts_module_to_cjs((SRC_DIR / "engine.ts").read_text(encoding="utf-8"))
        collection_js = transpile_ts_module_to_cjs(
            (SRC_DIR / "collection.ts").read_text(encoding="utf-8")
        )
        launch_js = transpile_ts_module_to_cjs((SRC_DIR / "launch.ts").read_text(encoding="utf-8"))

        harness = """
const assert = require("node:assert/strict");
const vm = require("node:vm");

const plain = (v) => JSON.parse(JSON.stringify(v));
const sources = JSON.parse(process.argv[1]);
const calls = [];
let rpcImpl = async (args) => ({ ok: true, command: args[0], data: null });

const modules = {
  "@decky/api": {
    callable: (method) => {
      assert.equal(method, "engine");
      return (args) => {
        calls.push(plain(args));
        return rpcImpl(plain(args));
      };
    },
  },
};

const savedApps = new Map([[999, true]]);
const addedBatches = [];
const removedBatches = [];
let saveCount = 0;
let lookedUpTags = [];
let createdNames = [];
const setLaunchCalls = [];
const launchOptionsByApp = new Map([
  [101, "MANGOHUD=1 %command%"],
  [202, "/home/deck/.local/bin/flat3d-run %command%"],
  [999, "/home/deck/.local/bin/flat3d-run %command% -novid"],
]);

const windowObj = {
  collectionStore: {
    GetCollectionIDByUserTag: (tag) => {
      lookedUpTags.push(tag);
      return tag === "Engine Custom Collection" ? "uc-1" : null;
    },
    GetCollection: (id) => (id === "uc-1" ? {
      apps: savedApps,
      AddApps: (ov) => addedBatches.push(plain(ov)),
      RemoveApps: (ov) => removedBatches.push(plain(ov)),
      Save: async () => { saveCount += 1; },
    } : null),
    NewUnsavedCollection: (name) => {
      createdNames.push(name);
      return {
        apps: new Map(),
        AddApps: (ov) => addedBatches.push(plain(ov)),
        RemoveApps: (ov) => removedBatches.push(plain(ov)),
        Save: async () => { saveCount += 1; },
      };
    },
  },
  appStore: {
    GetAppOverviewByAppID: (id) => (id === 404 ? undefined : { appid: id }),
  },
  appDetailsStore: {
    RequestAppDetails: async () => {},
    GetAppDetails: (id) => ({ strLaunchOptions: launchOptionsByApp.get(id) ?? "" }),
  },
  SteamClient: {
    Apps: {
      SetAppLaunchOptions: (id, opts) => setLaunchCalls.push([id, opts]),
    },
  },
};

function loadModule(name, code) {
  if (modules[name]) return modules[name];
  const mod = { exports: {} };
  const ctx = vm.createContext({
    module: mod,
    exports: mod.exports,
    window: windowObj,
    String,
    Array,
    Promise,
    __require: (spec) => loadModule(spec, sources[spec]),
  });
  vm.runInContext(code, ctx, { filename: name });
  modules[name] = mod.exports;
  return mod.exports;
}

(async () => {
  const engineMod = loadModule("./engine", sources["./engine"]);
  const collectionMod = loadModule("./collection", sources["./collection"]);
  const launchMod = loadModule("./launch", sources["./launch"]);

  // 1. Verify RPC wrapper arg lists (no duplicate --json, optional rows filter).
  await engineMod.rows();
  await engineMod.rows("works-now");
  await engineMod.launch("add", 101, "%command%");
  await engineMod.setSwitch(101, false);
  assert.deepEqual(calls, [
    ["rows"],
    ["rows", "--filter", "works-now"],
    ["launch", "add", "--appid", "101", "--options", "%command%"],
    ["switch", "set", "101", "off"],
  ]);

  // 2. Verify collection.ts fetches authoritative name from engine first, coalesces concurrent
  //    syncs, and applies AddApps/RemoveApps/Save only when diff is non-empty.
  calls.length = 0;
  rpcImpl = async (args) => {
    if (args.length === 1 && args[0] === "collection") {
      return {
        ok: true,
        command: "collection",
        data: { name: "Engine Custom Collection", wanted: [101, 202, 404], add: [101, 202, 404], remove: [] },
      };
    }
    assert.deepEqual(args, ["collection", "--current", "999"]);
    return {
      ok: true,
      command: "collection",
      data: { name: "Engine Custom Collection", wanted: [101, 202], add: [101, 404], remove: [999] },
    };
  };

  const [planA, planB] = await Promise.all([
    collectionMod.syncCollection(),
    collectionMod.syncCollection(),
  ]);
  assert.equal(planA, planB);
  assert.deepEqual(lookedUpTags, ["Engine Custom Collection"]);
  assert.deepEqual(createdNames, []);
  assert.deepEqual(calls, [["collection"], ["collection", "--current", "999"]]);
  assert.deepEqual(addedBatches, [[{ appid: 101 }]]);
  assert.deepEqual(removedBatches, [[{ appid: 999 }]]);
  assert.equal(saveCount, 1);

  // Second pass uses cached name directly without re-calling bare `collection()` and skips Save() on empty diff.
  calls.length = 0;
  rpcImpl = async () => ({
    ok: true,
    command: "collection",
    data: { name: "Engine Custom Collection", wanted: [101, 202], add: [], remove: [] },
  });
  await collectionMod.syncCollection();
  assert.deepEqual(calls, [["collection", "--current", "999"]]);
  assert.equal(saveCount, 1);

  // 3. Verify launch.ts deduplicates on identical CollectionPlan reference and only mutates changed options.
  calls.length = 0;
  rpcImpl = async (args) => {
    const verb = args[1];
    const appid = Number(args[3]);
    const cur = args[5];
    if (verb === "add" && appid === 101) {
      return { ok: true, command: "launch", data: { options: "MANGOHUD=1 /home/deck/.local/bin/flat3d-run %command%" } };
    }
    if (verb === "add" && appid === 202) {
      return { ok: true, command: "launch", data: { options: cur } };
    }
    if (verb === "remove" && appid === 999) {
      return { ok: true, command: "launch", data: { options: "%command% -novid" } };
    }
    throw new Error("unexpected launch call: " + JSON.stringify(args));
  };

  const [errs1, errs2] = await Promise.all([
    launchMod.syncLaunchOptions(planA),
    launchMod.syncLaunchOptions(planA),
  ]);
  assert.deepEqual(plain(errs1), []);
  assert.equal(errs1, errs2);
  assert.equal(calls.length, 3);
  assert.deepEqual(setLaunchCalls, [
    [101, "MANGOHUD=1 /home/deck/.local/bin/flat3d-run %command%"],
    [999, "%command% -novid"],
  ]);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
"""
        payload = json.dumps(
            {
                "./engine": engine_js,
                "./collection": collection_js,
                "./launch": launch_js,
            }
        )
        proc = subprocess.run(
            ["node", "-e", harness, payload],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr or proc.stdout)


if __name__ == "__main__":
    unittest.main()
