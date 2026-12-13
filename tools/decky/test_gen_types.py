"""Unit and integration tests for ``tools/decky/gen_types.py`` (Issue ``#439``, X4b)."""

from __future__ import annotations

import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gen_types  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parents[2]


class GenTypesTest(unittest.TestCase):
    """Verifies Rust-to-TypeScript type mapping, serde attributes, re-exports, and CLI drift gate."""

    def test_primitive_and_container_rust_type_mappings(self) -> None:
        known = {"DoctorCheck", "GlassesState"}
        cases = {
            "u32": "number",
            "usize": "number",
            "u64": "number",
            "i32": "number",
            "f64": "number",
            "bool": "boolean",
            "String": "string",
            "&str": "string",
            "&'static str": "string",
            "Vec<String>": "string[]",
            "Vec<u32>": "number[]",
            "Vec<DoctorCheck>": "DoctorCheck[]",
            "Option<String>": "string | null",
            "Option<usize>": "number | null",
            "Option<Vec<u32>>": "number[] | null",
            "Vec<Option<String>>": "(string | null)[]",
            "GlassesState": "GlassesState",
        }
        for rust_ty, expected_ts in cases.items():
            with self.subTest(rust_ty=rust_ty):
                self.assertEqual(gen_types.rust_type_to_ts(rust_ty, known), expected_ts)

        with self.assertRaises(ValueError):
            gen_types.rust_type_to_ts("UnknownStruct", known)
        with self.assertRaises(ValueError):
            gen_types.rust_type_to_ts("BTreeMap<String, u32>", known)

    def test_serde_kebab_case_and_variant_rename_enums(self) -> None:
        rust_src = """
        use serde::{Deserialize, Serialize};

        pub const ERROR_CODES: [&str; 2] = ["usage", "io"];

        /// Mode enum with kebab-case and explicit digit-prefixed override.
        #[derive(Debug, Clone, Copy, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum DisplayMode {
            NotConnected,
            WorksNow,
            Normal,
            #[serde(rename = "3d")]
            ThreeD,
        }

        #[derive(Debug, Clone, Serialize, Deserialize)]
        pub struct SampleRow {
            pub count: usize,
            pub active: bool,
            pub label: String,
            pub tags: Vec<u32>,
            pub note: Option<String>,
        }

        #[derive(Debug, Clone, Serialize, Deserialize)]
        pub struct Envelope<T> {
            pub ok: bool,
            pub data: Option<T>,
        }

        pub struct InternalOnly {
            pub secret: u32,
        }
        """
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            api_rs = root / "crates/engine/src/api.rs"
            api_rs.parent.mkdir(parents=True)
            api_rs.write_text(rust_src, encoding="utf-8")

            rendered = gen_types.generate_from_api_file(
                api_rs, repo_root=root, field_overrides={}
            )

        self.assertIn('export type ErrorCode = "usage" | "io";', rendered)
        self.assertIn(
            'export type DisplayMode = "not-connected" | "works-now" | "normal" | "3d";',
            rendered,
        )
        self.assertIn(
            "export interface SampleRow {\n"
            "  count: number;\n"
            "  active: boolean;\n"
            "  label: string;\n"
            "  tags: number[];\n"
            "  note: string | null;\n"
            "}",
            rendered,
        )
        self.assertNotIn("export interface Envelope", rendered)
        self.assertNotIn("InternalOnly", rendered)

    def test_pub_use_reexport_resolution_and_write_check_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src_dir = root / "crates/engine/src"
            (src_dir / "face").mkdir(parents=True)
            (src_dir / "face/rows.rs").write_text(
                "#[derive(serde::Serialize, serde::Deserialize)]\n"
                "pub struct ExtraRow { pub appid: u32, pub reason: Option<String> }\n",
                encoding="utf-8",
            )
            api_rs = src_dir / "api.rs"
            api_rs.write_text(
                'use serde::Serialize;\n'
                'pub const ERROR_CODES: [&str; 1] = ["io"];\n'
                '#[derive(Serialize)]\n'
                'pub struct Ping { pub ok: bool }\n'
                'pub use crate::face::rows::ExtraRow;\n',
                encoding="utf-8",
            )
            out_ts = root / "decky/src/types.ts"

            # Missing file fails `--check` with exit 1 and actionable fix hint.
            err = io.StringIO()
            with contextlib.redirect_stderr(err):
                code = gen_types.main(["--check", "--root", str(root)])
            self.assertEqual(code, 1)
            self.assertIn("python3 tools/decky/gen_types.py", err.getvalue())

            # `--write` creates `types.ts` and subsequent `--check` exits 0.
            self.assertEqual(gen_types.main(["--write", "--root", str(root)]), 0)
            self.assertTrue(out_ts.is_file())
            self.assertIn("export interface ExtraRow {", out_ts.read_text(encoding="utf-8"))
            self.assertEqual(gen_types.main(["--check", "--root", str(root)]), 0)

            # Drift fails `--check` with exit 1 and a unified diff.
            out_ts.write_text(
                out_ts.read_text(encoding="utf-8") + "\nexport interface Drift { x: number; }\n",
                encoding="utf-8",
            )
            drift_err = io.StringIO()
            with contextlib.redirect_stderr(drift_err):
                drift_code = gen_types.main(["--check", "--root", str(root)])
            self.assertEqual(drift_code, 1)
            self.assertIn("out of sync with crates/engine/src/api.rs", drift_err.getvalue())
            self.assertIn("python3 tools/decky/gen_types.py", drift_err.getvalue())

    def test_repo_types_ts_matches_api_rs_and_contains_all_wire_contracts(self) -> None:
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            rc = gen_types.main(["--check", "--root", str(REPO_ROOT)])
        self.assertEqual(rc, 0, err.getvalue())

        types_text = (REPO_ROOT / "decky/src/types.ts").read_text(encoding="utf-8")
        self.assertIn("export type ErrorCode =", types_text)
        self.assertIn('export type GlassesState = "not-connected" | "normal" | "3d";', types_text)
        expected_interfaces = (
            "StatusReport",
            "Game",
            "Recipe",
            "GameRow",
            "InjectResult",
            "UndoResult",
            "SwitchState",
            "LaunchText",
            "CollectionPlan",
            "LogLines",
            "InstallReport",
            "SetupReport",
            "DoctorCheck",
            "DoctorReport",
            "ApiError",
        )
        for iface in expected_interfaces:
            with self.subTest(interface=iface):
                self.assertIn(f"export interface {iface} {{", types_text)


if __name__ == "__main__":
    unittest.main()
