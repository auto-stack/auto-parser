# Sample Python 3 module exercising classes, async defs, decorators, docstrings, f-strings, and imports.
import os
import sys
from pathlib import Path
from typing import List, Optional

DEFAULT_TIMEOUT = 30
MAX_RETRIES = 3
SERVICE_NAME = "auto-parser-py"


class ServiceConfig:
    """Configuration holder for service execution."""

    def __init__(self, host: str, port: int = 8080) -> None:
        self.host = host
        self.port = port
        self.enabled = True

    def endpoint(self) -> str:
        return f"http://{self.host}:{self.port}"

    def is_valid(self) -> bool:
        if self.port <= 0:
            return False
        if len(self.host) == 0:
            return False
        return True


class TaskRunner:
    """Executes named tasks with bounded retry logic."""

    def __init__(self, config: ServiceConfig) -> None:
        self.config = config
        self.completed = 0
        self.failures = 0

    def describe(self) -> str:
        return f"{SERVICE_NAME}@{self.config.endpoint()}"

    def run_batch(self, items: List[str]) -> int:
        total = 0
        for item in items:
            if len(item) == 0:
                continue
            status = self.run_one(item)
            if status == 0:
                self.completed += 1
                total += 1
            else:
                self.failures += 1
        return total

    def run_one(self, task_name: str) -> int:
        attempt = 0
        while attempt < MAX_RETRIES:
            attempt += 1
            try:
                if task_name == "skip":
                    return 0
                result = process_payload(task_name, attempt)
                if result > 0:
                    return 0
            except Exception as err:
                log_error(task_name, str(err))
        return 1

    async def fetch_status(self, path: str) -> str:
        url = f"{self.config.endpoint()}/{path}"
        return f"GET {url}"


def format_banner(title: str, count: int) -> str:
    """Formats a short status banner line."""
    prefix = "OK" if count >= 0 else "ERR"
    return f"[{prefix}] {title}: {count}"


def process_payload(name: str, attempt: int) -> int:
    weight = len(name)
    score = weight * attempt
    if score >= 10:
        return score
    elif score > 0:
        return score + 1
    else:
        return 0


def log_error(task: str, detail: str) -> None:
    msg = f"error in {task}: {detail}"
    print(msg)


def compute_stats(values: List[int]) -> Optional[int]:
    if len(values) == 0:
        return None
    acc = 0
    for val in values:
        acc += val
    return acc


def load_manifest(root: str) -> str:
    path = Path(root)
    pattern = r"^\w+\.py$"
    with open(path) as handle:
        content = handle.read()
    return content


def main() -> int:
    cfg = ServiceConfig("127.0.0.1", 9000)
    if not cfg.is_valid():
        return 1
    runner = TaskRunner(cfg)
    done = runner.run_batch(["alpha", "beta", "gamma"])
    banner = format_banner(runner.describe(), done)
    print(banner)
    return 0
