import sqlite3
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

from history_import_check import create_places


def open_fixture_descriptors(path):
    return [fd.name for fd in Path("/proc/self/fd").iterdir() if fd.resolve() == path]


class PlacesFixtureTest(unittest.TestCase):
    def test_closes_the_places_file_on_success_and_schema_error(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "places.sqlite"
            create_places(path)
            self.assertEqual(open_fixture_descriptors(path), [])
            with closing(sqlite3.connect(path)) as db:
                self.assertEqual(
                    db.execute("SELECT count(*) FROM moz_historyvisits").fetchone(),
                    (4,),
                )
            with self.assertRaisesRegex(sqlite3.OperationalError, "already exists"):
                create_places(path)
            self.assertEqual(open_fixture_descriptors(path), [])
