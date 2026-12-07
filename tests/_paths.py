"""Shared path resolution for the python test tiers.

The cargo target directory is NOT always <repo>/target: an untracked
.cargo/config.toml may redirect it (build.target-dir), as it does on the
primary dev machine. Ask cargo instead of hardcoding.
"""

import json
import os
import subprocess

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def target_dir() -> str:
    try:
        meta = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--no-deps"],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
            check=True,
        )
        return json.loads(meta.stdout)["target_directory"]
    except (subprocess.CalledProcessError, FileNotFoundError, KeyError, json.JSONDecodeError):
        return os.path.join(REPO_ROOT, "target")


def server_binary(profile: str = "debug") -> str:
    return os.path.join(target_dir(), profile, "ivaldi-server")
