"""Rebuild the native and browser previews from the calibrated D4Guides tiles."""
from build_d4guides_terrain import build


if __name__ == "__main__":
    build(previews_only=True)
