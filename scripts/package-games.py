#!/usr/bin/env python3
"""Package every SnowFish title into one self-contained ZIP per game.

A title that ships companion resource containers keeps them beside its
`.app` package, for example:

    tmp/snowfish_game/超级女生梦工场/cjns_QVGA_SNOWFISHV2.app
    tmp/snowfish_game/超级女生梦工场/cjnsRes_QVGA_SNOWFISH.app

The browser player only accepts self-contained ZIP packages, so this script
writes one archive per title directory. Entries sit at the archive root —
the application, its resource containers and the companion preview/notes
files stay siblings, without the outer title-directory prefix:

    dist/超级女生梦工场.zip
      cjns_QVGA_SNOWFISHV2.app
      cjnsRes_QVGA_SNOWFISH.app
      cjns.gif
      游戏简介.txt

The application is written first so EmulatorJS's first-matching-extension
entry pick boots the game; the core's entry-point resolution also
re-derives the application on its own, so hand-made archives stay safe.
The extra files never trip the companion-container rule unless their name
mentions `res`/`.pak`, which no corpus preview or note does.
"""

from __future__ import annotations

import argparse
import sys
import zipfile
from pathlib import Path

# Save files and shell metadata are not part of a package.
EXCLUDED_NAMES = {"thumbs.db"}
EXCLUDED_SUFFIXES = {".ssl_sav"}


def is_resource_name(name: str) -> bool:
    """The companion-container rule the core applies to sibling files."""
    lower = name.lower()
    return ".pak" in lower or "res" in lower


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def default_game_root() -> Path:
    return repo_root() / "tmp" / "snowfish_game"


def is_packable(path: Path) -> bool:
    if path.name.casefold() in EXCLUDED_NAMES:
        return False
    return path.suffix.casefold() not in EXCLUDED_SUFFIXES


def discover_titles(root: Path, output: Path, patterns: list[str]) -> list[Path]:
    """Every subdirectory that ships at least one .app package."""
    titles: list[Path] = []
    for path in sorted(root.iterdir()):
        if not path.is_dir():
            continue
        try:
            path.relative_to(output)
            continue  # never package our own output
        except ValueError:
            pass
        if not any(path.glob("*.app")):
            continue
        if patterns and not any(path.match(pattern) for pattern in patterns):
            continue
        titles.append(path)
    return titles


def package_entries(title: Path, root: Path) -> tuple[Path, list[Path]] | None:
    """Returns the application to boot and the files to pack, or None.

    The application is the only non-resource .app in the directory; a title
    whose shape is ambiguous is refused rather than guessed. Every other
    packable file in the directory (companion containers, preview images,
    notes) is packed after the applications.
    """
    files = sorted(
        path
        for path in title.iterdir()
        if path.is_file() and is_packable(path)
    )
    applications = [path for path in files if path.suffix.casefold() == ".app"]
    mains = [path for path in applications if not is_resource_name(path.name)]
    if len(mains) != 1:
        print(
            f"  skipped {title.relative_to(root).as_posix()}: "
            f"expected one non-resource .app, found {len(mains)}",
            file=sys.stderr,
        )
        return None
    main = mains[0]
    others = [path for path in applications if path != main]
    # The application boots first; containers follow, then the remaining
    # companion files.
    ordered = [main, *others, *(path for path in files if path.suffix.casefold() != ".app")]
    return main, ordered


def write_package(
    title: Path, entries: list[Path], output: Path, root: Path, dry_run: bool
) -> tuple[int, int]:
    archive = output / f"{title.name}.zip"
    total_bytes = sum(path.stat().st_size for path in entries)
    if dry_run:
        print(
            f"{archive.relative_to(output.parent).as_posix()}  "
            f"({len(entries)} files, {total_bytes / 1e6:.1f} MB)"
        )
        for path in entries:
            print(f"    {path.relative_to(title).as_posix()}")
        return 0, total_bytes

    archive.parent.mkdir(parents=True, exist_ok=True)
    # Entries sit at the archive root: the application and its companions
    # stay siblings, without the outer title-directory prefix.
    with zipfile.ZipFile(
        archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9
    ) as zf:
        for path in entries:
            zf.write(path, path.relative_to(title).as_posix())

    print(
        f"{archive.relative_to(output.parent).as_posix()}  "
        f"({len(entries)} files, {total_bytes / 1e6:.1f} MB -> "
        f"{archive.stat().st_size / 1e6:.1f} MB)"
    )
    return archive.stat().st_size, total_bytes


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Package each SnowFish title directory into a self-contained ZIP."
    )
    parser.add_argument(
        "root",
        nargs="?",
        type=Path,
        default=None,
        help="game tree root (default: tmp/snowfish_game in this repository)",
    )
    parser.add_argument(
        "-o",
        "--output",
        type=Path,
        default=None,
        help="output folder (default: <root>/dist)",
    )
    parser.add_argument(
        "--only",
        action="append",
        default=[],
        metavar="GLOB",
        help="only package titles whose directory name matches GLOB (repeatable)",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="list the package contents without writing archives",
    )
    parser.add_argument(
        "-v",
        "--verbose",
        action="store_true",
        help="show skipped titles and package contents",
    )
    args = parser.parse_args()

    root = (args.root or default_game_root()).resolve()
    if not root.is_dir():
        parser.error(f"game root does not exist: {root}")

    output = (args.output or (root / "dist")).resolve()
    titles = discover_titles(root, output, args.only)
    if not titles:
        parser.error(f"no title directories found under {root}")

    print(f"Packaging {len(titles)} title(s) from {root} -> {output}")
    total_zip = 0
    total_input = 0
    packaged = 0
    for title in titles:
        package = package_entries(title, root)
        if package is None:
            continue
        _, entries = package
        zip_bytes, input_bytes = write_package(title, entries, output, root, args.dry_run)
        total_zip += zip_bytes
        total_input += input_bytes
        packaged += 1

    if not args.dry_run:
        print(
            f"Done: {packaged} package(s), "
            f"{total_input / 1e6:.1f} MB input -> {total_zip / 1e6:.1f} MB zipped"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
