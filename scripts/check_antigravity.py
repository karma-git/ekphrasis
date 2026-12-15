#!/usr/bin/env python3
"""Opt-in Antigravity CLI stdio discovery probe. See docs/antigravity.md."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile


def probe(agy, ekphrasis, scratch):
    home = scratch / "home"
    home.mkdir()
    # Do not forward API keys or personal CLI configuration to either process.
    env = {
        key: value for key, value in os.environ.items()
        if key.lower() in {"http_proxy", "https_proxy", "no_proxy", "ld_library_path"}
    }
    env.update(HOME=str(home), PATH="/usr/bin:/bin", AGY_CLI_DISABLE_AUTO_UPDATE="true")

    def run(*args, expected=0):
        with subprocess.Popen(
            [agy, *args], env=env, cwd=scratch, start_new_session=True,
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True,
        ) as child:
            try:
                output, _ = child.communicate(timeout=20)
            except (subprocess.TimeoutExpired, KeyboardInterrupt):
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()
                raise
            if child.returncode != expected:
                raise SystemExit(f"Unexpected exit {child.returncode} from agy {args[0]}")
            return output

    # Only use the known, local slash command behavior of the investigated version.
    if run("--version").strip() != "1.5.31":
        raise SystemExit("This probe requires Antigravity CLI 1.5.31")
    run("login", "--status", expected=1)
    # Tee just the disposable server's traffic. The CLI's own stderr can contain OAuth URLs.
    incoming, outgoing = scratch / "requests", scratch / "replies"
    relay = 'tee "$1" | "$2" --root "$3" mcp | tee "$4"'
    run("mcp", "add", "--type", "stdio", "ekphrasis", "--", "/bin/sh", "-c",
        relay, "probe", incoming, ekphrasis, scratch / "test library", outgoing)
    if "ekphrasis" not in run("mcp", "list"):
        raise SystemExit("Antigravity did not register the server")

    # This version discovers servers before rejecting the interactive-only /mcp panel.
    output = run("--sandbox", "--output-format", "stream-json", "--print-timeout",
                 "5s", "-p", "/mcp", expected=2)
    result = json.loads(output.splitlines()[-1])["result"]
    if result["status"] != "ERROR" or "/mcp" not in result["error"] or result["num_turns"]:
        raise SystemExit("Unexpected /mcp result")

    def messages(path):
        if not path.is_file():
            raise SystemExit("No MCP traffic recorded")
        return [json.loads(line) for line in path.read_text().splitlines()]

    requests = messages(incoming)
    replies = {msg["id"]: msg.get("result", {}) for msg in messages(outgoing) if "id" in msg}
    listed = next((replies.get(msg["id"], {}) for msg in requests
                   if msg.get("method") == "tools/list"), {})
    names = {tool["name"] for tool in listed.get("tools", [])}
    missing = {"list_photos", "show_photo", "apply_tools", "export_photo", "list_styles"} - names
    if missing:
        raise SystemExit(f"Missing MCP tools: {sorted(missing)}")
    if any(msg.get("method") == "tools/call" for msg in requests):
        raise SystemExit("Unexpected tool invocation")
    print(f"Antigravity discovered {len(names)} tools. No model turn or tool call.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("agy", type=Path, help="path to the standalone Antigravity CLI 1.5.31")
    parser.add_argument("ekphrasis", type=Path, help="path to the built Ekphrasis CLI")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="ekphrasis discovery ") as directory:
        probe(args.agy.resolve(strict=True), args.ekphrasis.resolve(strict=True),
              Path(directory).resolve())


if __name__ == "__main__":
    main()
