"""Test Release Manager deployment without running a build or submitting a job."""

import hashlib
import json
import runpy
import stat
import subprocess
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import ANY, Mock, call, patch

REVISION = "ab" * 20
CHANGES = "Build the Browser release"
CLIENT = "/opt/release-manager/bin/release-manager"
MANIFEST = b'{"revision":"fixture"}\n'
DIGEST = "sha256:" + hashlib.sha256(MANIFEST).hexdigest()
HOSTS = {"desktop": "aso", "agent": "agent-server"}
COMMON = {
    "bin/browser": 0o755,
    "bin/browser-security-key": 0o755,
    "bin/osso-engine": 0o755,
    "browser-tls/libgiognutls.so": 0o644,
}
HALCYON = {
    "halcyon/lib/libWPEWebKit-2.0.so.1": 0o644,
    "halcyon/lib/libwpe_webgpu_native.so": 0o644,
    "halcyon/lib/librice-io.so.0": 0o644,
    "halcyon/lib/librice-proto.so.0": 0o644,
    "halcyon/lib/wpe-webkit-2.0/injected-bundle/libWPEInjectedBundle.so": 0o644,
    "halcyon/libexec/wpe-webkit-2.0/WPEWebProcess": 0o755,
    "halcyon/libexec/wpe-webkit-2.0/WPENetworkProcess": 0o755,
    "halcyon/libexec/wpe-webkit-2.0/WPEGPUProcess": 0o755,
    "halcyon/share/wpe-webkit-2.0/inspector.gresource": 0o644,
}
FILES = {"desktop": COMMON | HALCYON, "agent": COMMON}


def git(*args):
    return {"status": "", "rev-parse": REVISION, "log": CHANGES}[args[0]]


def write_fixture(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def job_reply(job_id, **status):
    return {
        "id": job_id,
        "state": "succeeded",
        "output": {
            "ok": True,
            "output": {
                "health": "healthy",
                "installed": DIGEST,
                "running": DIGEST,
                "requested": DIGEST,
                "diagnostic": None,
            }
            | status,
        },
    }


def job_line(reply):
    return json.dumps(reply, separators=(",", ":")) + "\n"


def job_process(run_call, reply=None, *, returncode=0, stderr=""):
    stdout = "" if reply is None else job_line(reply)
    return subprocess.CompletedProcess(run_call.args[0], returncode, stdout, stderr)


def job_call(variant, action, digest=None):
    argv = [
        CLIENT,
        "client",
        "run",
        f"action=app.{action}",
        f"hostId={HOSTS[variant]}",
        f"appId=browser-{variant}",
    ]
    if digest is not None:
        argv.append(f"releaseDigest={digest}")
    return call.run(argv, env=ANY, capture_output=True, text=True, check=False)


class DeployTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        self.stdout = self.enterContext(redirect_stdout(StringIO()))
        self.enterContext(
            patch.dict(
                "os.environ",
                HOME=str(self.root),
                XDG_CONFIG_HOME=str(self.root / "config"),
            )
        )
        self.processes = Mock()
        for mock in (self.processes.run, self.processes.output, self.processes.Popen):
            mock.side_effect = AssertionError("Unexpected subprocess call")
        self.enterContext(
            patch.multiple(
                subprocess,
                run=self.processes.run,
                check_output=self.processes.output,
                Popen=self.processes.Popen,
            )
        )
        script = Path(__file__).resolve().parents[1] / "deploy.sh"
        self.main = runpy.run_path(str(script))["main"]
        self.enterContext(patch.dict(
                self.main.__globals__,
                ROOT=self.root,
                git=git,
                OSSO_ENGINE_SHA256=hashlib.sha256(b"bin/osso-engine").hexdigest(),
            )
        )

    def tree(self, variant, revision=REVISION):
        return self.root / "target/rm" / f"browser-{variant}-{revision}"

    def target(self, variant):
        target = self.root / "target"
        return target / "agent" if variant == "agent" else target

    def build_commands(self, variant):
        target = self.target(variant)
        cargo = ["cargo", "build", "--release", "--locked", "--bins"]
        if variant == "agent":
            cargo.append("--no-default-features")
        return [
            [*cargo, "--target-dir", target],
            ["python3", "scripts/build_browser_tls.py", "--target-dir", target],
        ]

    def populate_build_outputs(self, variant):
        target = self.target(variant)
        for name in ("browser", "browser-security-key"):
            write_fixture(target / "release" / name, f"bin/{name}".encode())
        write_fixture(self.root / "target/osso-engine", b"bin/osso-engine")
        tls = "browser-tls/libgiognutls.so"
        write_fixture(target / tls, tls.encode())
        if variant == "desktop":
            image = target / "halcyon-engine/image/home/osso/.local/libexec/browser"
            for name in HALCYON:
                write_fixture(image / name, name.encode())
            webkit = image / "halcyon/lib/libWPEWebKit-2.0.so.1"
            webkit.rename(webkit.with_suffix(".1.2.3"))
            webkit.symlink_to(webkit.name + ".2.3")

    def make_release(self, variant, revision=REVISION):
        tree = self.tree(variant, revision)
        for name, mode in FILES[variant].items():
            path = tree / name
            write_fixture(path, name.encode())
            path.chmod(mode)
            for parent in Path(name).parents:
                (tree / parent).chmod(0o755)
        return tree

    def assert_release(self, variant):
        tree = self.tree(variant)
        expected = {}
        for name, mode in FILES[variant].items():
            expected[Path(name)] = stat.S_IFREG | mode
            for parent in Path(name).parents:
                expected[parent] = stat.S_IFDIR | 0o755
        self.assertEqual(
            {
                path.relative_to(tree): path.lstat().st_mode
                for path in [tree, *tree.rglob("*")]
            },
            expected,
        )
        for name in FILES[variant]:
            self.assertEqual((tree / name).read_bytes(), name.encode(), name)

    def test_build_refuses_another_osso_engine(self):
        self.populate_build_outputs("agent")
        write_fixture(self.root / "target/osso-engine", b"another program")
        with self.assertRaisesRegex(SystemExit, "Not the recorded osso-engine"):
            self.main(["build", "agent"])
        self.assertFalse(self.tree("agent").exists())

    def test_build_creates_exact_release_trees(self):
        for variant in HOSTS:
            with self.subTest(variant=variant):
                commands = self.build_commands(variant)
                self.processes.reset_mock()
                self.processes.run.side_effect = [
                    subprocess.CompletedProcess(argv, 0) for argv in commands
                ]
                self.populate_build_outputs(variant)

                self.main(["build", variant])

                self.assert_release(variant)
                self.assertEqual(
                    self.processes.mock_calls,
                    [call.run(argv, cwd=self.root, check=True) for argv in commands],
                )

    def test_build_failure_does_not_create_release(self):
        commands = self.build_commands("agent")
        self.populate_build_outputs("agent")
        for index, failing_command in enumerate(commands):
            with self.subTest(command=failing_command[0]):
                self.processes.reset_mock()
                self.processes.run.side_effect = [
                    *(
                        subprocess.CompletedProcess(argv, 0)
                        for argv in commands[:index]
                    ),
                    subprocess.CalledProcessError(42, failing_command),
                ]

                with self.assertRaises(subprocess.CalledProcessError):
                    self.main(["build", "agent"])

                self.assertFalse(self.tree("agent").exists())
                self.assertEqual(
                    self.processes.mock_calls,
                    [
                        call.run(argv, cwd=self.root, check=True)
                        for argv in commands[: index + 1]
                    ],
                )

    def test_stage_manifests_publishes_and_stages_only(self):
        for variant, host in HOSTS.items():
            with self.subTest(variant=variant):
                tree = self.make_release(variant)
                self.processes.reset_mock()
                self.processes.output.side_effect = [MANIFEST, f"{DIGEST}\n".encode()]
                stage = job_call(variant, "stage", DIGEST)
                reply = job_reply("stage-job")
                self.processes.run.side_effect = [job_process(stage, reply)]

                self.main(["stage", variant])

                metadata = [tree, REVISION, "1", CHANGES]
                self.assertEqual(
                    self.processes.mock_calls,
                    [
                        call.output([CLIENT, "client", "manifest", *metadata], env=ANY),
                        call.output(
                            [
                                CLIENT,
                                "client",
                                "publish",
                                host,
                                f"browser-{variant}",
                                *metadata,
                            ],
                            env=ANY,
                        ),
                        stage,
                    ],
                )
                manifest, publish = self.processes.output.call_args_list
                self.assertNotIn("RM_EXPECT_DIGEST", manifest.kwargs["env"])
                self.assertEqual(publish.kwargs["env"]["RM_EXPECT_DIGEST"], DIGEST)
                self.assertNotIn(
                    "RM_EXPECT_DIGEST", self.processes.run.call_args.kwargs["env"]
                )
                self.assertEqual(
                    self.stdout.getvalue().splitlines(keepends=True)[-1],
                    job_line(reply),
                )

    def test_deploy_stages_activates_and_verifies_until_the_first_failure(self):
        steps = [
            job_call("agent", "stage", DIGEST),
            job_call("agent", "activate", DIGEST),
            job_call("agent", "status"),
        ]
        self.make_release("agent")
        for failed in (None, 0, 1):
            with self.subTest(failed=failed):
                self.processes.reset_mock()
                self.processes.output.side_effect = [MANIFEST, f"{DIGEST}\n".encode()]
                self.processes.run.side_effect = [
                    job_process(step, job_reply("job"), returncode=int(number == failed))
                    for number, step in enumerate(steps)
                ]
                if failed is None:
                    self.main(["deploy", "agent"])
                else:
                    with self.assertRaises(SystemExit):
                        self.main(["deploy", "agent"])
                expected = steps if failed is None else steps[: failed + 1]
                self.assertEqual(self.processes.run.mock_calls, [
                    call(*step.args, **step.kwargs) for step in expected
                ])

    def test_stage_requires_a_release_for_current_head(self):
        self.make_release("agent", "cd" * 20)
        with self.assertRaises(SystemExit):
            self.main(["stage", "agent"])
        self.assertEqual(self.processes.mock_calls, [])

    def test_stage_rejects_extra_files_before_client(self):
        (self.make_release("agent") / "extra").write_bytes(b"not registered")
        with self.assertRaises(SystemExit):
            self.main(["stage", "agent"])
        self.assertEqual(self.processes.mock_calls, [])

    def test_stage_rejects_wrong_modes_before_client(self):
        (self.make_release("desktop") / "bin/browser-security-key").chmod(0o644)
        with self.assertRaises(SystemExit):
            self.main(["stage", "desktop"])
        self.assertEqual(self.processes.mock_calls, [])

    def test_activate_and_rollback_verify_status(self):
        for action, variant in (("activate", "desktop"), ("rollback", "agent")):
            with self.subTest(action=action, variant=variant):
                self.processes.reset_mock()
                output_start = self.stdout.tell()
                selection = job_call(variant, action, DIGEST)
                status = job_call(variant, "status")
                selection_reply = job_reply(f"{action}-job")
                status_reply = job_reply("status-job")
                self.processes.run.side_effect = [
                    job_process(selection, selection_reply),
                    job_process(status, status_reply),
                ]

                self.main([action, variant, DIGEST])

                self.assertEqual(self.processes.mock_calls, [selection, status])
                self.assertEqual(
                    self.stdout.getvalue()[output_start:],
                    job_line(selection_reply) + job_line(status_reply),
                )

    def test_selection_rejects_unhealthy_or_mismatched_status(self):
        for changes in ({"health": "unhealthy"}, {"running": "sha256:" + "0" * 64}):
            with self.subTest(changes=changes):
                self.processes.reset_mock()
                selection = job_call("desktop", "activate", DIGEST)
                status = job_call("desktop", "status")
                self.processes.run.side_effect = [
                    job_process(selection, job_reply("activate-job")),
                    job_process(status, job_reply("status-job", **changes)),
                ]

                with self.assertRaises(SystemExit):
                    self.main(["activate", "desktop", DIGEST])
                self.assertEqual(self.processes.mock_calls, [selection, status])

    def test_status_runs_without_digest(self):
        status = job_call("agent", "status")
        reply = job_reply("status-job")
        self.processes.run.side_effect = [job_process(status, reply)]

        self.main(["status", "agent"])

        self.assertEqual(self.processes.mock_calls, [status])
        self.assertEqual(self.stdout.getvalue(), job_line(reply))

    def test_failed_signed_job_emits_terminal_json_without_retry_or_status(self):
        selection = job_call("desktop", "activate", DIGEST)
        reply = {
            "id": "failed-job",
            "state": "failed",
            "output": {"ok": False, "error": "activation refused"},
        }
        stderr = "Error: job failed-job failed\n"
        self.processes.run.side_effect = [
            job_process(selection, reply, returncode=1, stderr=stderr)
        ]

        with self.assertRaises(SystemExit) as error:
            self.main(["activate", "desktop", DIGEST])

        self.assertEqual(self.processes.mock_calls, [selection])
        self.assertEqual(self.stdout.getvalue(), job_line(reply))
        self.assertEqual(
            str(error.exception),
            stderr
            + "activate failed; check controller history before any further action",
        )

    def test_submit_or_poll_failure_preserves_stderr_without_retry_or_status(self):
        selection = job_call("desktop", "rollback", DIGEST)
        for stderr in (
            "Error: submit operation\n",
            "Error: poll job submitted-job\n\nCaused by:\n    connection reset\n",
        ):
            with self.subTest(stderr=stderr):
                self.processes.reset_mock()
                self.processes.run.side_effect = [
                    job_process(selection, returncode=1, stderr=stderr)
                ]

                with self.assertRaises(SystemExit) as error:
                    self.main(["rollback", "desktop", DIGEST])

                self.assertEqual(self.processes.mock_calls, [selection])
                self.assertEqual(self.stdout.getvalue(), "")
                self.assertEqual(
                    str(error.exception),
                    stderr
                    + "rollback failed; check controller history before any further action",
                )


if __name__ == "__main__":
    unittest.main()
