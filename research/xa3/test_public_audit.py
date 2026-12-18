"""Firmware-free self-tests for the X-A3 research handoff capsule.

These tests need no camera, firmware file or network. They check that the
published source tree passes its own audit, that the structured data parses,
and that the offline preview references its TypeScript module instead of an
inline executable script.
"""

import importlib.util
import json
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load_audit_module():
    spec = importlib.util.spec_from_file_location("xa3_audit_public", HERE / "audit-public.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class PublicationAuditTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.audit = load_audit_module()

    def test_source_tree_passes_audit(self):
        files = self.audit.inspect()
        self.assertIn("audit-public.py", files)
        self.assertIn("scripts/xa3-menu-preview.ts", files)
        self.assertTrue(all(entry["sha256"] for entry in files.values()))

    def test_no_binary_or_oversized_files(self):
        for path in self.audit.source_files():
            raw = path.read_bytes()
            self.assertNotIn(b"\0", raw, path.name)
            self.assertLessEqual(len(raw), 1048576, path.name)


class StructuredDataTest(unittest.TestCase):
    def test_validation_schema(self):
        data = json.loads((HERE / "data/validation.json").read_text(encoding="utf-8"))
        self.assertEqual(data["schema"], 1)
        self.assertIn("sha256", data["source"])
        self.assertIn("upstream_catalog_base", data["source"])
        self.assertEqual(len(data["container"]["sections"]), 5)
        self.assertFalse(data["physical_hardware_qualified"])
        self.assertFalse(data["installable_dat_produced"])

    def test_findings_evidence_vocabulary(self):
        data = json.loads((HERE / "data/findings.json").read_text(encoding="utf-8"))
        allowed = {"measured", "located", "inferred", "stand-in"}
        self.assertTrue(data["findings"])
        for finding in data["findings"]:
            self.assertIn(finding["kind"], allowed, finding["id"])


class PreviewTemplateTest(unittest.TestCase):
    def test_module_reference_not_inline_script(self):
        template = (HERE / "scripts/xa3-menu-preview.template.html").read_text(
            encoding="utf-8"
        )
        self.assertIn('type="module" src="./xa3-menu-preview.ts"', template)
        self.assertIn('type="application/json" id="menu-data"', template)
        self.assertNotIn("<script>\n", template)


if __name__ == "__main__":
    unittest.main()
