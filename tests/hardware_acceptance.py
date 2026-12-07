#!/usr/bin/env python3
"""Run a destructive, readback-based BS2 Pro acceptance matrix over Unix IPC.

The test intentionally uses only public newline-delimited JSON requests. It never
writes HID frames itself. Run only with a connected cooler and the explicit
--confirm-hardware flag.
"""
from __future__ import annotations

import argparse
import json
import os
import socket
import sys
import time
from pathlib import Path
from typing import Any


class HarnessError(RuntimeError):
    pass


class Harness:
    def __init__(self, socket_path: Path, settle_seconds: float, samples: int) -> None:
        self.socket_path = socket_path
        self.settle_seconds = settle_seconds
        self.samples = samples
        self.events: list[dict[str, Any]] = []

    def request(self, payload: dict[str, Any]) -> dict[str, Any]:
        raw = (json.dumps(payload, separators=(",", ":")) + "\n").encode()
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
            stream.settimeout(5)
            stream.connect(str(self.socket_path))
            stream.sendall(raw)
            response = bytearray()
            while not response.endswith(b"\n"):
                chunk = stream.recv(16384)
                if not chunk:
                    raise HarnessError("socket closed before a JSON response")
                response.extend(chunk)
        value = json.loads(response)
        if not isinstance(value, dict):
            raise HarnessError(f"invalid response for {payload['request']}: {value!r}")
        event = {"request": payload, "response": value}
        self.events.append(event)
        return value

    def require_ok(self, payload: dict[str, Any]) -> dict[str, Any]:
        response = self.request(payload)
        if response.get("reply") != "ok":
            raise HarnessError(f"{payload['request']} failed: {response}")
        if response.get("readback_confirmed") is not True:
            raise HarnessError(f"{payload['request']} lacks confirmed readback: {response}")
        return response

    def status(self) -> dict[str, Any]:
        response = self.request({"request": "status"})
        if response.get("connected") is not True:
            raise HarnessError(f"device is not connected: {response}")
        return response

    def sample(self, label: str) -> list[dict[str, Any]]:
        samples = []
        for _ in range(self.samples):
            time.sleep(self.settle_seconds)
            status = self.status()
            sample = {
                "label": label,
                "current_rpm": status.get("current_rpm"),
                "target_rpm": status.get("target_rpm"),
                "smart_mode": status.get("smart_mode"),
                "fixed_gear": status.get("fixed_gear"),
                "transport": status.get("transport"),
            }
            samples.append(sample)
        return samples

    def fixed(self, gear: str, rpm: int) -> dict[str, Any]:
        response = self.require_ok({"request": "set_gear", "gear": gear, "rpm": rpm})
        status = response.get("status", {})
        if status.get("fixed_gear") is not True or status.get("smart_mode") is not False:
            raise HarnessError(f"fixed mode readback mismatch: {response}")
        samples = self.sample(f"fixed:{gear}")
        if not any(abs(int(s["current_rpm"]) - rpm) <= 600 for s in samples):
            raise HarnessError(f"{gear} did not converge near {rpm}: {samples}")
        return {"command": response, "samples": samples}

    def auto(self, preset: str) -> dict[str, Any]:
        curve = self.require_ok({"request": "set_curve_preset", "preset": preset})
        auto = self.require_ok({"request": "set_automatic"})
        samples = self.sample(f"auto:{preset}")
        if not all(s["smart_mode"] is True and s["fixed_gear"] is False for s in samples):
            raise HarnessError(f"Auto mode readback mismatch: {samples}")
        if not any(
            isinstance(s["current_rpm"], int)
            and isinstance(s["target_rpm"], int)
            and abs(s["current_rpm"] - s["target_rpm"]) <= 700
            for s in samples
        ):
            raise HarnessError(f"Auto did not converge near a target: {samples}")
        return {"curve": curve, "command": auto, "samples": samples}


def default_socket() -> Path:
    return Path(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")) / "flydigi-bs2pro-linux.sock"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--confirm-hardware", action="store_true", help="allow commands that change cooler state")
    parser.add_argument("--socket", type=Path, default=default_socket())
    parser.add_argument("--settle-seconds", type=float, default=1.0)
    parser.add_argument("--samples", type=int, default=8)
    args = parser.parse_args()
    if not args.confirm_hardware:
        parser.error("refusing hardware mutations without --confirm-hardware")
    if args.samples < 2 or args.settle_seconds <= 0:
        parser.error("--samples must be >= 2 and --settle-seconds must be positive")

    harness = Harness(args.socket, args.settle_seconds, args.samples)
    report: dict[str, Any] = {"socket": str(args.socket), "checks": [], "passed": False}
    try:
        harness.status()
        report["checks"].append({"name": "fixed standard", **harness.fixed("standard", 2400)})
        report["checks"].append({"name": "auto quiet", **harness.auto("quiet")})
        report["checks"].append({"name": "fixed quiet", **harness.fixed("quiet", 1300)})
        report["checks"].append({"name": "auto performance", **harness.auto("performance")})
        report["checks"].append({"name": "fixed standard recovery", **harness.fixed("standard", 2400)})
        report["passed"] = True
    except (OSError, TypeError, ValueError, HarnessError) as error:
        report["error"] = str(error)
    report["events"] = harness.events
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
