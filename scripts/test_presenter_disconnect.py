import unittest

from presenter_failure_check import check_disconnect


class DisconnectDiagnosticTest(unittest.TestCase):
    def test_incomplete_duplicate_is_not_ignored(self):
        complete = (
            "browser: shared Wayland display failed: Broken pipe (os error 32); errno=Some(32) "
            "sampled_client_id_high_water=87 open_fds=Some(64) "
            "vm_rss_kib=Some(163992) uptime_ms=Some(1342)\n"
        )
        self.assertTrue(check_disconnect(1, "unrelated log entry\n" + complete))
        self.assertFalse(
            check_disconnect(
                1, complete + "browser: shared Wayland display failed: Broken pipe\n"
            )
        )
