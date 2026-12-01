from __future__ import annotations

import os
import stat
import tempfile
import unittest
from pathlib import Path

from wximport.pg import Psql, PsqlError, parse_dsn


class DsnTest(unittest.TestCase):
    def test_url_dsn_is_parsed_without_exposing_it_in_argv(self) -> None:
        entries = parse_dsn("postgresql://user:p%40ss@db.example:5433/wx?sslmode=require")
        self.assertEqual(entries["host"], "db.example")
        self.assertEqual(entries["port"], "5433")
        self.assertEqual(entries["user"], "user")
        self.assertEqual(entries["password"], "p@ss")
        self.assertEqual(entries["dbname"], "wx")
        self.assertEqual(entries["sslmode"], "require")

    def test_key_value_dsn_and_quoted_password(self) -> None:
        entries = parse_dsn("host=127.0.0.1 port=5432 user=u password='a b' dbname=db")
        self.assertEqual(entries["password"], "a b")
        self.assertEqual(entries["dbname"], "db")

    def test_recursive_service_is_rejected(self) -> None:
        with self.assertRaises(PsqlError):
            parse_dsn("dbname=postgres service=other")
        with self.assertRaises(PsqlError):
            parse_dsn("dbname=postgres servicefile=/tmp/x")

    def test_invalid_dsn_does_not_echo_password(self) -> None:
        with self.assertRaises(PsqlError) as caught:
            parse_dsn("password=secret no-equals")
        self.assertNotIn("secret", str(caught.exception))
        with self.assertRaises(PsqlError) as caught:
            parse_dsn("postgresql://user:secret@[broken")
        self.assertNotIn("secret", str(caught.exception))

    @unittest.skipIf(os.name == "nt", "the fake psql shim is POSIX-only")
    def test_psql_gets_service_file_and_no_dsn_on_command_line(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            args_file = root / "args.txt"
            service_file = root / "seen-service.conf"
            script = root / "psql"
            script.write_text(
                "#!/bin/sh\n"
                'printf "%s\\n" "$@" > "$CAPTURE_ARGS"\n'
                'cp "$PGSERVICEFILE" "$CAPTURE_SERVICE"\n',
                encoding="utf-8",
            )
            script.chmod(0o755)
            env = {
                "CAPTURE_ARGS": str(args_file),
                "CAPTURE_SERVICE": str(service_file),
            }
            old = {key: os.environ.get(key) for key in env}
            os.environ.update(env)
            try:
                client = Psql(
                    "postgresql://user:p%40ss@db.example:5433/wx?sslmode=require",
                    binary=str(script),
                )
                try:
                    client.run("SELECT 1")
                    args = args_file.read_text(encoding="utf-8")
                    self.assertIn("-c", args)
                    self.assertIn("SELECT 1", args)
                    self.assertNotIn("-d", args)
                    self.assertNotIn("postgresql://", args)
                    self.assertNotIn("db.example", args)
                    self.assertEqual(client.env["PGSERVICE"], "wxlike_import")
                    config = Path(client.env["PGSERVICEFILE"])
                    self.assertEqual(stat.S_IMODE(config.stat().st_mode), 0o600)
                    text = config.read_text(encoding="utf-8")
                    self.assertIn("[wxlike_import]", text)
                    self.assertIn("host=db.example", text)
                    self.assertIn("password=p@ss", text)
                    self.assertIn("dbname=wx", text)
                    self.assertEqual(
                        service_file.read_text(encoding="utf-8"),
                        text,
                    )
                finally:
                    client._service_dir.cleanup()
            finally:
                for key, value in old.items():
                    if value is None:
                        os.environ.pop(key, None)
                    else:
                        os.environ[key] = value


if __name__ == "__main__":
    unittest.main()
