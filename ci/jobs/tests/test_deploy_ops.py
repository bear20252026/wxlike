"""M-42/M-43 deployment invariants that do not need a Docker daemon."""

from __future__ import annotations

import json
import os
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
BACKUP = ROOT / "deploy" / "production" / "backup.sh"
CHECK_IMAGE = ROOT / "deploy" / "production" / "check-image-ref.sh"
UP = ROOT / "deploy" / "production" / "up.sh"
PROD_COMPOSE = ROOT / "containers" / "server" / "compose.prod.yml"
DEV_COMPOSE = ROOT / "docker-compose.yml"
RTC_CHECK = ROOT / "deploy" / "rtc" / "check-prod-rtc.sh"
PG_TOPOLOGY_CHECK = ROOT / "deploy" / "production" / "check-pg-topology.sh"
PG_TOPOLOGY_EXAMPLE = ROOT / "deploy" / "production" / "pg-topology.example.json"
DIGEST = "a" * 64


def run(*argv: str, cwd: Path = ROOT) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        list(argv), cwd=cwd, capture_output=True, text=True, check=False
    )


class ComposeInvariantTest(unittest.TestCase):
    def test_prod_services_have_explicit_cpu_and_memory_limits(self):
        compose = yaml.safe_load(PROD_COMPOSE.read_text(encoding="utf-8"))
        # #683：独立 adminx 服务已退场，admin 嵌入 server；只剩 server/redis。
        for name in ("server", "redis"):
            service = compose["services"][name]
            self.assertIn("cpus", service, f"{name} has no CPU limit")
            self.assertIn("mem_limit", service, f"{name} has no memory limit")

    def test_prod_images_are_env_digest_refs_and_redis_is_pinned(self):
        compose = yaml.safe_load(PROD_COMPOSE.read_text(encoding="utf-8"))
        self.assertIn("WXLIKE_IMAGE", compose["services"]["server"]["image"])
        self.assertIn("@sha256:", compose["services"]["redis"]["image"])
        self.assertTrue(CHECK_IMAGE.is_file())
        self.assertIn("check-image-ref.sh", UP.read_text(encoding="utf-8"))

    def test_prod_admin_is_embedded_loopback_and_has_no_standalone_service(self):
        # #683 PR2：独立 adminx 容器/镜像退场；admin 嵌入 server，仅回环、不发布端口。
        compose = yaml.safe_load(PROD_COMPOSE.read_text(encoding="utf-8"))
        self.assertNotIn("adminx", compose["services"], "独立 adminx 服务必须移除")
        self.assertNotIn("WXLIKE_ADMIN_IMAGE", PROD_COMPOSE.read_text(encoding="utf-8"))
        server = compose["services"]["server"]
        env = server.get("environment", {})
        self.assertEqual(env.get("WXLIKE_ADMIN_HTTP"), "127.0.0.1:8090")
        # 8090 不得作为主机端口发布（嵌入式监听器只在容器回环内可达）。
        published = [p for p in server.get("ports", []) if "8090" in str(p)]
        self.assertEqual(published, [], f"admin 回环端口不得发布到主机: {published}")
        # 旧的对外绑定变量不得再出现在生产 compose。
        self.assertNotIn("WXLIKE_ADMIN_BIND", PROD_COMPOSE.read_text(encoding="utf-8"))

    def test_dev_compose_embeds_admin_loopback_without_publishing_8090(self):
        compose = yaml.safe_load(DEV_COMPOSE.read_text(encoding="utf-8"))
        self.assertNotIn("adminx", compose["services"], "dev compose 不再有独立 adminx 服务")
        server = compose["services"]["server"]
        env = server.get("environment", {})
        self.assertEqual(env.get("WXLIKE_ADMIN_HTTP"), "127.0.0.1:8090")
        self.assertIn("WXLIKE_ADMIN_TOKEN", env)
        published = [p for p in server.get("ports", []) if "8090" in str(p)]
        self.assertEqual(published, [], f"dev admin 回环端口不得发布: {published}")
        self.assertNotIn("WXLIKE_ADMIN_BIND", DEV_COMPOSE.read_text(encoding="utf-8"))

    def test_dev_nats_jetstream_has_a_persistent_store(self):
        compose = yaml.safe_load(DEV_COMPOSE.read_text(encoding="utf-8"))
        nats = compose["services"]["nats"]
        self.assertIn("nats-data:/data", nats["volumes"])
        self.assertIn("nats-data", compose["volumes"])
        command = nats["command"]
        self.assertIn("-sd", command)
        self.assertIn("/data", command)

    def test_ops_docs_do_not_claim_a_srv_data_path(self):
        for rel in (
            "deploy/README.md",
            "deploy/runbooks/backup-restore.md",
            "deploy/production/backup.sh",
        ):
            text = (ROOT / rel).read_text(encoding="utf-8")
            self.assertNotIn("/srv/wxlike", text, f"{rel} still points at a made-up path")


class ImageRefTest(unittest.TestCase):
    def test_digest_is_accepted_and_floating_tags_are_rejected(self):
        good = f"ghcr.io/bear20252026/wxlike-server@sha256:{DIGEST}"
        self.assertEqual(run("bash", str(CHECK_IMAGE), good).returncode, 0)

        bad = [
            "ghcr.io/bear20252026/wxlike-server:latest",
            "ghcr.io/bear20252026/wxlike-server",
            f"ghcr.io/bear20252026/wxlike-server@sha256:{DIGEST.upper()}",
            "ghcr.io/bear20252026/wxlike-server@sha256:CHANGE_ME",
            f"ghcr.io/bear20252026/wxlike-server@sha256:{DIGEST[:63]}",
        ]
        for ref in bad:
            result = run("bash", str(CHECK_IMAGE), ref)
            self.assertNotEqual(result.returncode, 0, ref)
            self.assertIn("image reference rejected", result.stderr)

    def test_up_wrapper_rejects_before_docker_is_called(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            env_file = tmp_path / "wxlike.env"
            # #683：独立 admin env 文件已退场，up.sh 只加载 wxlike.env。
            env_file.write_text(
                "WXLIKE_IMAGE=ghcr.io/bear20252026/wxlike-server:latest\n",
                encoding="utf-8",
            )
            env = os.environ.copy()
            env.update({"WXLIKE_ENV_FILE": str(env_file)})
            result = subprocess.run(
                ["bash", str(UP)],
                cwd=ROOT,
                capture_output=True,
                text=True,
                check=False,
                env=env,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("image reference rejected", result.stderr)
            self.assertNotIn("docker: not found", result.stderr)

    def test_up_wrapper_requires_the_single_env_file(self):
        # 缺 env 文件时必须在调用 docker 之前 fail-fast（不放宽预检）。
        with tempfile.TemporaryDirectory() as tmp:
            env = os.environ.copy()
            env.update({"WXLIKE_ENV_FILE": str(Path(tmp) / "missing.env")})
            result = subprocess.run(
                ["bash", str(UP)],
                cwd=ROOT,
                capture_output=True,
                text=True,
                check=False,
                env=env,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing or unreadable env file", result.stderr)
            self.assertNotIn("docker: not found", result.stderr)


class BackupTest(unittest.TestCase):
    def test_missing_media_directory_fails_even_before_sqlite_is_needed(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            db = tmp_path / "wxlike.db"
            db.write_bytes(b"not opened; the media check must run first")
            result = run(
                "bash",
                str(BACKUP),
                "--db",
                str(db),
                "--media",
                str(tmp_path / "missing-media"),
                "--out",
                str(tmp_path / "backups"),
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("media directory not found", result.stderr)

    @unittest.skipUnless(shutil.which("sqlite3"), "sqlite3 CLI not installed")
    def test_database_only_backup_manifest_is_explicit(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            db = tmp_path / "wxlike.db"
            subprocess.run(
                ["sqlite3", str(db), "CREATE TABLE users(id TEXT);"],
                check=True,
                capture_output=True,
                text=True,
            )
            result = run(
                "bash",
                str(BACKUP),
                "--db",
                str(db),
                "--out",
                str(tmp_path / "backups"),
                "--label",
                "dbonly",
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            dest = next((tmp_path / "backups").glob("dbonly-*"))
            manifest = json.loads((dest / "manifest.json").read_text(encoding="utf-8"))
            self.assertFalse(manifest["media"]["included"])
            self.assertIsNone(manifest["media"]["path"])

    @unittest.skipUnless(shutil.which("sqlite3"), "sqlite3 CLI not installed")
    def test_backup_output_is_private_and_manifest_records_media(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            db = tmp_path / "wxlike.db"
            subprocess.run(
                [
                    "sqlite3",
                    str(db),
                    "PRAGMA user_version=7;"
                    "CREATE TABLE users(id TEXT);"
                    "CREATE TABLE messages(id TEXT);"
                    "INSERT INTO users VALUES ('u1');"
                    "INSERT INTO messages VALUES ('m1');",
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            media = tmp_path / "media"
            media.mkdir()
            (media / "blob.bin").write_bytes(b"media")

            result = run(
                "bash",
                str(BACKUP),
                "--db",
                str(db),
                "--media",
                str(media),
                "--out",
                str(tmp_path / "backups"),
                "--label",
                "unit",
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

            dest = next((tmp_path / "backups").glob("unit-*"))
            self.assertEqual(stat.S_IMODE(dest.stat().st_mode), 0o700)
            for name in ("wxlike.db", "manifest.json", "media.tar.gz"):
                self.assertEqual(
                    stat.S_IMODE((dest / name).stat().st_mode),
                    0o600,
                    f"{name} is not private",
                )

            manifest = json.loads((dest / "manifest.json").read_text(encoding="utf-8"))
            self.assertTrue(manifest["media"]["included"])
            self.assertEqual(manifest["media"]["path"], "media.tar.gz")
            self.assertEqual(len(manifest["media"]["sha256"]), 64)
            self.assertEqual(manifest["counts"], {"users": 1, "messages": 1})


class ProductionTopologyPreflightTest(unittest.TestCase):
    def test_rtc_prod_config_and_compose_wiring(self):
        compose_text = PROD_COMPOSE.read_text(encoding="utf-8")
        self.assertIn("WXLIKE_LIVEKIT_CONFIG", compose_text)
        self.assertIn("WXLIKE_TURN_CERT_DIR", compose_text)
        self.assertIn("--tls-listening-port=5349", compose_text)
        livekit_prod = (ROOT / "deploy" / "rtc" / "livekit.prod.yaml").read_text(
            encoding="utf-8"
        )
        self.assertRegex(livekit_prod, r"use_external_ip:\s*true")
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            cert_dir = tmp_path / "certs"
            cert_dir.mkdir()
            (cert_dir / "turn.crt").write_text("-----BEGIN CERTIFICATE-----\n", encoding="utf-8")
            (cert_dir / "turn.key").write_text("-----BEGIN PRIVATE KEY-----\n", encoding="utf-8")
            env = os.environ.copy()
            env.update(
                {
                    "WXLIKE_LIVEKIT_CONFIG": str(ROOT / "deploy" / "rtc" / "livekit.prod.yaml"),
                    "WXLIKE_TURN_CERT_DIR": str(cert_dir),
                    "WXLIKE_LIVEKIT_URL": "wss://rtc.example.test",
                    "WXLIKE_LIVEKIT_API_KEY": "prodkey",
                    "WXLIKE_LIVEKIT_API_SECRET": "x" * 32,
                    "WXLIKE_TURN_URL": "turns:rtc.example.test:5349",
                    "WXLIKE_TURN_SECRET": "turn-secret",
                    "WXLIKE_TURN_EXTERNAL_IP": "203.0.113.10",
                }
            )
            result = subprocess.run(
                ["bash", str(RTC_CHECK)],
                cwd=ROOT,
                capture_output=True,
                text=True,
                check=False,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("configuration-only check", result.stdout)
            os.remove(cert_dir / "turn.key")
            result = subprocess.run(
                ["bash", str(RTC_CHECK)],
                cwd=ROOT,
                capture_output=True,
                text=True,
                check=False,
                env=env,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing readable key", result.stderr)

    def test_pg_topology_preflight_requires_real_values_and_never_claims_signoff(self):
        result = run("bash", str(PG_TOPOLOGY_CHECK), "--manifest", str(PG_TOPOLOGY_EXAMPLE))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("CHANGE_ME", result.stderr)
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            manifest = tmp_path / "pg-topology.json"
            manifest.write_text(
                json.dumps(
                    {
                        "schema_version": 1,
                        "topology": "single-primary",
                        "primary": {"host": "pg-primary.example.test", "port": 5432, "database": "wxlike"},
                        "max_connections": 200,
                        "pool": {"max_connections": 40, "min_connections": 4, "acquire_timeout_s": 5},
                        "backup": {
                            "window_utc": "02:00-03:00",
                            "base_backup_cron": "0 2 * * *",
                            "wal_archive_dir": "/var/lib/postgresql/wal-archive",
                            "offsite_bucket": "s3://wxlike-backups-prod",
                            "retention_days": 14,
                            "encryption": "kms:wxlike-backups",
                            "rpo_minutes": 5,
                            "rto_minutes": 30,
                        },
                        "owners": {"ops": "oncall-ops", "dba": "dba-oncall"},
                        "signoff": {"date": "2026-12-30", "ticket": "OPS-1234"},
                    }
                ),
                encoding="utf-8",
            )
            out = tmp_path / "evidence.json"
            result = run(
                "bash",
                str(PG_TOPOLOGY_CHECK),
                "--manifest",
                str(manifest),
                "--json-out",
                str(out),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            evidence = json.loads(out.read_text(encoding="utf-8"))
            self.assertFalse(evidence["live_checks"])
            self.assertFalse(evidence["production_signoff"])
            self.assertEqual(evidence["topology"], "single-primary")
            self.assertIn("preflight ok", result.stdout)


if __name__ == "__main__":
    unittest.main()
