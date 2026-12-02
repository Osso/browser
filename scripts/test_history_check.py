import json
import tempfile
import unittest
from pathlib import Path

from history_check import history_path, read_visit_titles


class HistoryTitleEvidenceTest(unittest.TestCase):
    def test_title_changes_follow_visit_time_not_file_order(self):
        url = "https://clock.test/"
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            rows = [
                {"t": 200000, "url": url, "title": "First"},
                {"t": 100000, "url": url, "title": "Older"},
                {"t": 200000, "url": url, "title": "Updated first", "kind": "title"},
                {"t": 200000, "url": url, "title": "Same time"},
                {"t": 200000, "url": url, "title": "Updated second", "kind": "title"},
                {"t": 50000, "url": url, "title": "Oldest"},
            ]
            path.write_text("".join(json.dumps(row) + "\n" for row in rows))
            visits, latest = read_visit_titles(out)
            self.assertEqual(
                [v["title"] for v in visits],
                ["Updated first", "Older", "Updated second", "Oldest"],
            )
            self.assertEqual(latest, {url: "Updated second"})
