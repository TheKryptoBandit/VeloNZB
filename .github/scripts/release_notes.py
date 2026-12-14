#!/usr/bin/env python3
"""Extract release notes for a version from CHANGELOG.md for GitHub Releases."""

from __future__ import annotations

import os
import pathlib
import re
import subprocess
import sys
from datetime import datetime, timezone


def extract_changelog_section(changelog_text: str, version: str) -> tuple[str | None, str | None]:
    """Return (date_str, section_body) for `## [<version>]` in CHANGELOG.md."""
    header_re = re.compile(
        rf"^##\s+\[{re.escape(version)}\](?:\s*-\s*([^\r\n]+))?\s*$",
        re.MULTILINE,
    )
    match = header_re.search(changelog_text)
    if not match:
        return None, None

    date_str = match.group(1).strip() if match.group(1) else None
    rest = changelog_text[match.end() :]
    next_header = re.search(r"^##\s+\[", rest, re.MULTILINE)
    body = rest[: next_header.start()] if next_header else rest
    body = body.strip()
    return date_str, (body if body else None)


def find_previous_tag(current_tag: str) -> str | None:
    try:
        out = subprocess.check_output(
            ["git", "tag", "--list", "v*.*.*", "--sort=-v:refname"],
            text=True,
        )
    except Exception:
        return None
    for line in out.splitlines():
        tag = line.strip()
        if tag and tag != current_tag:
            return tag
    return None


def main() -> int:
    if len(sys.argv) < 5:
        print(
            "Usage: release_notes.py <version> <image> <repo_url> <output_path>",
            file=sys.stderr,
        )
        return 2

    version, image, repo_url, output_path = sys.argv[1:5]
    tag = f"v{version}"

    changelog_path = pathlib.Path("CHANGELOG.md")
    changelog_text = (
        changelog_path.read_text(encoding="utf-8") if changelog_path.exists() else ""
    )
    date_str, section_body = extract_changelog_section(changelog_text, version)
    if not date_str:
        date_str = datetime.now(timezone.utc).strftime("%Y-%m-%d")

    prev_tag = find_previous_tag(tag)
    sha = os.environ.get("GITHUB_SHA", "")[:7]

    lines = [
        f"## VeloNZB {tag} ({date_str})",
        "",
        "### Docker Pull (`linux/amd64` & `linux/arm64`)",
        "```bash",
        f"docker pull {image}:{version}",
        f"docker pull {image}:latest",
        "```",
    ]

    if section_body:
        lines.extend(["", "---", "", section_body])
    elif prev_tag:
        try:
            log = subprocess.check_output(
                ["git", "log", f"{prev_tag}..HEAD", "--pretty=format:- %s (%h)"],
                text=True,
            ).strip()
        except Exception:
            log = ""
        if log:
            lines.extend(["", "---", "", "### Changes", log])

    lines.extend(["", "---", ""])
    if prev_tag:
        lines.append(
            f"**Full Changelog:** [`{prev_tag}...{tag}`]({repo_url}/compare/{prev_tag}...{tag})"
        )
    else:
        suffix = f" (`{sha}`)" if sha else ""
        lines.append(f"**Full Commit History:** [`{tag}`{suffix}]({repo_url}/commits/{tag})")

    pathlib.Path(output_path).write_text("\n".join(lines) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
