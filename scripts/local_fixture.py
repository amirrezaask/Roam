"""Run a bundled Roam test in an isolated data directory with resource limits."""
import os
import signal
import subprocess
import tempfile
import time


def launch(exe, root, url, *args, marker="Roam local fixture"):
    env = dict(os.environ, ROAM_CHECK_M5_URL=url, ROAM_DATA_DIR=str(root), ROAM_CONFIG_DIR=str(root))
    with tempfile.TemporaryFile(mode="w+") as log:
        proc = subprocess.Popen([exe, *args], env=env, stdout=log, stderr=log, start_new_session=True)
        started = time.monotonic()
        try:
            while proc.poll() is None:
                rows = subprocess.check_output(["ps", "-axo", "pgid=,rss="], text=True)
                rss = sum(int(kb) for pg, kb in map(str.split, rows.splitlines()) if int(pg) == proc.pid)
                if rss > 6 * 1024**2 or time.monotonic() - started > 20:
                    tail = os.pread(log.fileno(), 1800, max(0, os.fstat(log.fileno()).st_size - 1800))
                    raise RuntimeError(f"Local data check exceeded time or memory limit\n{tail.decode(errors='replace')}")
                time.sleep(0.15)
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()
        log.seek(0)
        data = log.read()
        if proc.returncode or marker not in data or "CEF shutdown complete" not in data:
            # Keep repeated Chromium network warnings from burying AppKit failures.
            lines = [line for line in data.splitlines() if "ssl_client_socket_impl.cc" not in line]
            detail = "\n".join(lines) or data
            raise RuntimeError(f"Roam exited with {proc.returncode}\n{detail[:4000]}")
