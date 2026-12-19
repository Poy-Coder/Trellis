"""Guard the standalone feed helper against drift from desktop source IDs."""
import json
import unittest
from pathlib import Path

if __package__:
    from .trellis_feed import RESERVED, valid_agent
else:
    from trellis_feed import RESERVED, valid_agent


class SourceIds(unittest.TestCase):
    def test_reserved_clients_match_desktop(self):
        registry = Path(__file__).resolve().parents[1] / "crates/local/clients.json"
        ids = {c["id"] for c in json.loads(registry.read_text(encoding="utf-8"))}
        self.assertEqual(RESERVED, ids | {"all", "local", "__proto__", "constructor"})
        for agent in ids:
            self.assertFalse(valid_agent(agent))

    def test_only_generated_ids_are_reserved_within_their_prefixes(self):
        for agent in ["mcp-" + "a" * 32, "mapped-" + "9" * 16, "aux", "com1"]:
            self.assertFalse(valid_agent(agent))
        for agent in ["mapped-personal", "mcp-local", "writer"]:
            self.assertTrue(valid_agent(agent))


if __name__ == "__main__":
    unittest.main()
