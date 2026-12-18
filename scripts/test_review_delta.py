"""Regression tests for the scheduled review. No live data is opened."""
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import patch

import review_delta as review


class ReviewTests(unittest.TestCase):
    def setUp(self):
        self.state = {"last": "2026-12-18T04:00:00.000Z", "events": []}
        self.row = dict(agent="codex", key="review-stage", title="设备验收", status="todo",
                        day="2026-12-17", next="等待实测", evidence="已打包")
        self.history = {"as_of": "2026-12-17", "items": [self.row],
                        "receipts": {"hint:1234567812345678": "原型已完成"}}
        self.update = dict(through=self.state["last"], items=[
            dict(self.row, status="done", day="2026-12-18", evidence="真机验收通过", next="已验收")
        ])

    def test_protected_and_invalid(self):
        with self.assertRaises(ValueError):
            review.merge(self.history, self.update, self.state, {review.task_id(self.row)})
        for invalid in [dict(day="2026-12-19"), dict(agent="中"*60), dict(session=None),
                        dict(day="20261218"), dict(files=[{}]), dict(evidence="密码 123")]:
            with self.assertRaises(ValueError):
                review.merge(self.history, dict(self.update, items=[dict(self.row, **invalid)]),
                             self.state, set())

    def test_atomic_checkpoint_and_stale_patch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            db = sqlite3.connect(root / "desk.db")
            db.executescript("CREATE TABLE review_checkpoint(id,body); CREATE TABLE classification(id);"
                             "CREATE TABLE pauses(id);")
            db.execute("INSERT INTO review_checkpoint VALUES(1,?)", (json.dumps(self.state),))
            db.commit()
            db.close()
            history = root / "history-review.json"
            history.write_text(json.dumps(self.history), encoding="utf8")
            delta = root / "patch.json"
            self.update["revision"] = review.revision(history.read_bytes())
            delta.write_text(json.dumps(self.update), encoding="utf8")
            with patch.multiple(review, ROOT=root, HISTORY=history), patch.object(
                sys, "argv", ["review_delta.py", "--apply", str(delta)]
            ):
                review.main()
                raw = history.read_bytes()
                result = json.loads(raw)
                self.assertEqual(result["checked_through"], self.state["last"])
                self.assertEqual(result["items"][0]["status"], "done")
                self.assertEqual(list(result["receipt_dates"].values()), ["2026-12-17"])
                with self.assertRaises(ValueError):
                    review.main()
                self.assertEqual(history.read_bytes(), raw)
                delta.write_text(json.dumps(dict(through=self.state["last"],
                                                  revision=review.revision(raw))), encoding="utf8")
                review.main()
                self.assertEqual(history.read_bytes(), raw)


if __name__ == "__main__":
    unittest.main()
