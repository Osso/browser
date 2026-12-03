import json
import sys
import tempfile
import threading
import tracemalloc
import unittest
from unittest.mock import patch
from pathlib import Path
from types import SimpleNamespace

from history_check import (
    appended_title_update,
    history_path,
    iter_records,
    log_offset,
    read_log,
    tab_for_url,
    main,
    read_visit_titles,
    read_visits,
)
from recent_check import count_title


class HistoryFixtureLifecycleTest(unittest.TestCase):
    def test_profile_setup_failure_leaves_no_server_worker(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "evidence"
            out.write_bytes(b"keep")
            before = set(threading.enumerate())
            with patch.object(sys, "argv", ["history_check.py", str(out)]):
                with self.assertRaises(NotADirectoryError):
                    main()
            self.assertEqual(out.read_bytes(), b"keep")
            self.assertEqual(set(threading.enumerate()) - before, set())


class BrowserLogTest(unittest.TestCase):
    def test_only_events_after_the_byte_offset_are_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            seat = SimpleNamespace(out=Path(tmp))
            path = seat.out / "app.log"
            url = "https://notes.test/café"
            path.write_bytes(
                b"old\xff\r\n" + f'Uri {{ tab: 9, uri: "{url}" }}\r\n'.encode()
            )
            offset = log_offset(seat)
            self.assertIsNone(tab_for_url(seat, url, offset))
            suffix = f'Uri {{ tab: 12, uri: "{url}" }}\r\n'
            with path.open("ab") as log:
                log.write(suffix.encode())
            self.assertEqual(read_log(seat, offset), suffix.replace("\r\n", "\n"))
            self.assertEqual(tab_for_url(seat, url, offset), "12")


class HistoryTitleEvidenceTest(unittest.TestCase):
    def test_unicode_separators_in_titles_do_not_split_visit_records(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            titles = ["First\u0085line", "Second\u2028line", "Third\u2029line"]
            rows = [
                {"t": i, "url": f"https://notes.test/{i}", "title": title}
                for i, title in enumerate(titles)
            ]
            path.write_text(
                "\n".join(json.dumps(row, ensure_ascii=False) for row in rows),
                encoding="utf-8",
            )
            visits, latest = read_visit_titles(out)
            self.assertEqual(visits, rows)
            self.assertEqual(latest, {row["url"]: row["title"] for row in rows})

    def test_rename_requires_a_new_title_record_for_the_existing_visit(self):
        visit = {"t": 10, "url": "https://notes.test/", "title": "New Tab"}
        draft = {**visit, "title": "Alpine Draft", "kind": "title"}
        final = {**draft, "title": "Alpine Final"}
        for before, after, expected in (
            ([visit, draft], [visit, draft, final], True),
            ([visit, draft, final], [visit, draft, final], False),
            ([visit, draft], [visit, final], False),
            ([visit, draft], [visit, draft, {**final, "kind": "visit"}], False),
            ([visit, draft], [visit, draft, {**final, "t": 11}], False),
        ):
            with self.subTest(before=before, after=after):
                self.assertEqual(
                    appended_title_update(before, after, visit["url"]), expected
                )

    def test_recent_history_counts_visits_not_intermediate_titles(self):
        with tempfile.TemporaryDirectory() as directory:
            seat = SimpleNamespace(out=Path(directory))
            path = history_path(seat.out)
            path.parent.mkdir(parents=True)
            visit = {"t": 1, "url": "https://notes.test/", "title": "Draft"}
            rows = [
                visit,
                {**visit, "kind": "title", "title": "Review"},
                {**visit, "kind": "title", "title": "Final"},
                {**visit, "t": 2, "title": "Final"},
            ]
            path.write_text("\n".join(map(json.dumps, rows)))
            for title, expected in (("Draft", 0), ("Review", 0), ("Final", 2)):
                ok, detail = count_title(seat, title, expected)(None)
                self.assertTrue(ok, (title, detail))

    def test_replay_does_not_retain_intermediate_title_updates(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            visit = {"t": 1, "url": "https://notes.test/", "title": "Draft"}
            with path.open("w", encoding="utf-8") as file:
                print(json.dumps(visit), file=file)
                for i in range(5000):
                    print(
                        json.dumps(
                            {**visit, "kind": "title", "title": f"Revision {i}"}
                        ),
                        file=file,
                    )
            tracemalloc.start()
            try:
                visits, latest = read_visits(out)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
            final = {**visit, "title": "Revision 4999"}
            self.assertEqual((visits, latest), ([final], {visit["url"]: final}))
            self.assertLess(peak, 1024 * 1024)

    def test_bad_utf8_does_not_hide_an_earlier_valid_record(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            first = {"t": 1, "url": "https://notes.test/", "title": "Café"}
            prefix = '{"title":"café'.encode("utf-8")
            path.write_bytes(
                json.dumps(first, ensure_ascii=False).encode("utf-8")
                + b"\r\n"
                + prefix
                + b'\xff"}'
            )
            rows = iter_records(out)
            self.assertEqual(next(rows), first)
            with self.assertRaises(ValueError) as error:
                next(rows)
            self.assertEqual(
                str(error.exception),
                f"{path}:2: invalid UTF-8 at byte {len(prefix) + 1}",
            )

    def test_malformed_record_reports_its_file_line_and_column(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            record = {"t": 1, "url": "https://notes.test/", "title": "Two\u2028parts"}
            row = json.dumps(record, ensure_ascii=False)
            path.write_text(f"{row}\n{row}\n{{broken\n", encoding="utf-8")
            with self.assertRaises(ValueError) as error:
                read_visits(out)
            self.assertIn(f"{path}:3:2:", str(error.exception))
            self.assertIn("property name", str(error.exception))

    def test_timestamps_match_native_signed_integer_fields(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            visit = {"t": 1, "url": "https://notes.test/", "title": "Notes"}
            limits = [-(2**63), 2**63 - 1]
            valid = [
                visit,
                {**visit, "t_us": None},
                *({**visit, "t": n, "t_us": n} for n in limits),
            ]
            path.write_text("\n".join(map(json.dumps, valid)))
            self.assertEqual(read_visits(out)[0], valid)
            for field in ("t", "t_us"):
                for value in (True, 1.0, "1", limits[0] - 1, limits[1] + 1):
                    with self.subTest(field=field, value=value):
                        update = {**visit, "kind": "title", field: value}
                        path.write_text(json.dumps(visit) + "\n" + json.dumps(update))
                        with self.assertRaises(ValueError) as error:
                            read_visits(out)
                        self.assertIn(
                            f"{path}:2: {field} must be", str(error.exception)
                        )

    def test_visit_and_title_update_require_url_and_title_strings(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            visit = {"t": 1, "url": "https://notes.test/café", "title": ""}
            update = {**visit, "title": "Résumé", "kind": "title"}
            path.write_text("\n".join(map(json.dumps, (visit, update))))
            self.assertEqual(read_visit_titles(out)[1], {visit["url"]: "Résumé"})
            for field in ("url", "title"):
                for row in (visit, update):
                    missing = {k: v for k, v in row.items() if k != field}
                    for invalid in (
                        missing,
                        {**row, field: False},
                        {**row, field: None},
                    ):
                        with self.subTest(record=invalid):
                            path.write_text(
                                "\n".join(map(json.dumps, (visit, invalid)))
                            )
                            with self.assertRaises(ValueError) as caught:
                                read_visits(out)
                            self.assertEqual(
                                str(caught.exception),
                                f"{path}:2: {field} must be a string",
                            )

    def test_invalid_records_are_not_accepted_as_visit_evidence(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            visit = {
                "t": 1,
                "url": "https://known.test/",
                "title": "Known",
                "kind": "visit",
            }
            for kind, message in (
                ("other", "unknown history record kind"),
                ("title", "no visit"),
            ):
                with self.subTest(kind=kind):
                    invalid = {
                        "t": 2,
                        "url": "https://other.test/",
                        "title": "Other",
                        "kind": kind,
                    }
                    path.write_text(json.dumps(visit) + "\n" + json.dumps(invalid))
                    with self.assertRaises(ValueError) as error:
                        read_visits(out)
                    self.assertIn(f"{path}:2:", str(error.exception))
                    self.assertIn(message, str(error.exception))

    def test_title_changes_follow_visit_time_not_file_order(self):
        url = "https://clock.test/"
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            path = history_path(out)
            path.parent.mkdir(parents=True)
            rows = [
                {"t": 200000, "url": url, "title": "First"},
                {"t": 100000, "url": url, "title": "Older", "kind": "visit"},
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
            _, latest_visits = read_visits(out)
            self.assertEqual(latest_visits[url]["t"], 200000)
