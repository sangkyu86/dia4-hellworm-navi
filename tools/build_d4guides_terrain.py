"""Build the offline map assets from D4Guides tiles. Requires Pillow and NumPy."""
import argparse
import filecmp
import io
import json
import math
import struct
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.error import URLError
from urllib.request import Request, urlopen

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parents[1]
MAP_URL = "https://d4guides.gg/assets"
WORLD = "69068-ko.json"
MARGIN = 40


def download(url):
    for attempt in range(3):
        try:
            with urlopen(Request(url, headers={"User-Agent": "dia4-tools map builder"}), timeout=30) as response:
                return response.read()
        except (URLError, TimeoutError):
            if attempt == 2:
                raise
            time.sleep(attempt + 1)


def region_box(view, bounds):
    left = view["x"] + bounds["x"] * view["width"]
    top = view["y"] + bounds["y"] * view["height"]
    return (left, top, left + bounds["width"] * view["width"], top + bounds["height"] * view["height"])


class MapTiles:
    def __init__(self, metadata, cache):
        self.info = metadata
        self.cache = cache / metadata["dir"] / metadata["version"]

    def tile(self, job):
        z, x, y = job
        name = f"{z}/{x}_{y}.webp"
        path = self.cache / name
        if not path.exists():
            data = download(f"{MAP_URL}/map/{self.info['dir']}/{self.info['version']}/{name}")
            # Fully decode before caching so an interrupted fetch cannot poison a rebuild.
            with Image.open(io.BytesIO(data)) as image:
                image.load()
                if image.size != (self.info["size"],) * 2:
                    raise ValueError(f"Unexpected tile size for {name}")
            path.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
                tmp.write(data)
            Path(tmp.name).replace(path)
        with Image.open(path) as image:
            return (x, y), image.convert("RGB")

    def crop(self, box, size, zoom):
        side = self.info["size"]
        count = 2 ** zoom
        left, top, right, bottom = (v * count for v in box)
        x0, y0 = max(0, math.floor(left)), max(0, math.floor(top))
        x1, y1 = min(count, math.ceil(right)), min(count, math.ceil(bottom))
        mosaic = Image.new("RGB", ((x1 - x0) * side, (y1 - y0) * side))
        with ThreadPoolExecutor(max_workers=4) as pool:
            jobs = [(zoom, x, y) for y in range(y0, y1) for x in range(x0, x1)]
            for (x, y), im in pool.map(self.tile, jobs):
                mosaic.paste(im, ((x - x0) * side, (y - y0) * side))
        pixels = ((left-x0)*side, (top-y0)*side, (right-x0)*side, (bottom-y0)*side)
        pad = tuple(max(0, math.ceil(v)) for v in
                    (-pixels[0], -pixels[1], pixels[2]-mosaic.width, pixels[3]-mosaic.height))
        if any(pad):
            l, t, r, b = pad
            mosaic = Image.fromarray(np.pad(np.asarray(mosaic), ((t, b), (l, r), (0, 0)), mode="edge"))
            pixels = tuple(v + offset for v, offset in zip(pixels, (l, t, l, t)))
        return mosaic.resize(size, Image.Resampling.LANCZOS, box=pixels)


def trail_colors(image, vertices):
    # Estimate which D4Guides colors occur more often along the known loop
    # than elsewhere on this map. Only the palette, not the line, is returned.
    rgb = np.asarray(image, dtype=np.int32) // 6
    bins = 256 // 6 + 1
    index = (rgb[:, :, 0] * bins + rgb[:, :, 1]) * bins + rgb[:, :, 2]
    path = Image.new("L", image.size)
    points = [(p["x"] * image.width, p["y"] * image.height) for p in vertices]
    ImageDraw.Draw(path).line(points + points[:1], width=8, fill=255)
    on_path = np.asarray(path) != 0

    def histogram(values):
        counts = np.bincount(values.ravel(), minlength=bins**3).reshape((bins,) * 3).astype(float)
        for axis in range(3):
            padded = np.pad(counts.swapaxes(0, axis), ((1, 1), (0, 0), (0, 0)))
            counts = ((padded[:-2] + 2 * padded[1:-1] + padded[2:]) / 4).swapaxes(0, axis)
        return counts

    ratio = histogram(index[on_path]) / (histogram(index) + 5) * on_path.size / on_path.sum()
    return np.clip((ratio.ravel()[index] - 0.35) / 1.3, 0, 1)


def walkable_plane(image, size, vertices):
    gray = image.convert("L")
    radius = gray.width / size[0] * 6.0
    detail = np.asarray(gray, dtype=np.int16) - np.asarray(gray.filter(ImageFilter.GaussianBlur(radius)))
    if vertices:
        local = np.clip((detail + 6) / 20, 0, 1)
        probability = 0.55 * local + 0.45 * trail_colors(image, vertices)
        coverage = np.clip((probability - 0.33) * 2.7, 0, 1)
    else:
        coverage = np.clip((detail + 3) / 18, 0, 1)
    mask = Image.fromarray((coverage * 255).astype("uint8"))
    return mask.resize(size, Image.Resampling.BOX)


def build(previews_only=False):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, default=Path(tempfile.gettempdir()) / "dia4-map-tiles")
    args = parser.parse_args()
    data = json.loads((ROOT / "src/data/sanctuaryHellworms.json").read_text("utf-8"))
    world = json.loads(download(f"{MAP_URL}/data/worldmap/{WORLD}"))
    if world["tiles"]["version"] != data["tileVersion"]:
        raise ValueError("Calibrate route bounds for the new D4Guides tile revision first")
    tiles = MapTiles(world["tiles"], args.cache)
    view = data["boundsInD4Guides"]
    waypoints = {m["name"]: m for m in world["markers"] if m["k"] == "waypoint"}
    rows = [("sanctuary-overview", region_box(view, dict(x=0, y=0, width=1, height=1)), data["sanctuaryAspectRatio"], [])]
    for route in data["routes"]:
        box = region_box(view, route["boundsInSanctuary"])
        waypoint = waypoints[route["waypointName"].removesuffix(" 순간이동진")]
        expected = ((waypoint["u"] - box[0]) / (box[2] - box[0]), (waypoint["v"] - box[1]) / (box[3] - box[1]))
        if all(0 <= v <= 1 for v in expected):
            p = route["waypointPos"]
            if max(abs(p["x"] - expected[0]), abs(p["y"] - expected[1])) > 0.00001:
                raise ValueError(f"{route['id']}: waypoint does not match D4Guides")
        elif "waypointPos" in route:
            raise ValueError(f"{route['id']}: waypoint lies outside map")
        rows.append((route["id"], box, route["aspectRatio"], route["pathVertices"]))

    # Finish downloading and encoding every region before replacing any of
    # the maps used by Cargo or Vite. Stage on the same volume for replace().
    with tempfile.TemporaryDirectory(prefix=".d4guides-", dir=ROOT) as temp:
        stage = Path(temp)
        render_assets(tiles, rows, stage, previews_only)
        for file in stage.rglob("*"):
            if file.is_file():
                dest = ROOT / file.relative_to(stage)
                if not dest.exists() or not filecmp.cmp(file, dest, shallow=False):
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    file.replace(dest)


def render_assets(tiles, rows, stage, previews_only):
    resources = stage / "src-tauri/resources"
    previews = resources / "previews"
    web = stage / "public/maps"
    previews.mkdir(parents=True)
    web.mkdir(parents=True)
    masks = bytearray(struct.pack("<II", 0x4434544D, len(rows)))
    luminance = bytearray()
    contexts = []
    for name, box, aspect, vertices in rows:
        overview = name == "sanctuary-overview"
        stem = "sanctuary" if overview else name
        width = 1150 if overview else 1170
        display_size = (width, round(width / aspect))
        span_x, span_y = box[2] - box[0], box[3] - box[1]
        zoom = math.ceil(math.log2(max(width / span_x, display_size[1] / span_y) / tiles.info["size"]))
        zoom = min(tiles.info["zmax"], max(0, zoom))
        display = tiles.crop(box, display_size, zoom)
        display.save(previews / f"{stem}.webp", quality=72, method=6)
        display.save(web / f"{stem}.avif", quality=69, speed=4)
        if not previews_only:
            w = 320 if overview else 240
            h = round(w / aspect)
            dx, dy = MARGIN * span_x / w, MARGIN * span_y / h
            extended = (box[0]-dx, box[1]-dy, box[2]+dx, box[3]+dy)
            if overview:
                plane = tiles.crop(box, (w, h), 3).convert("L")
            else:
                context = tiles.crop(extended, (w+2*MARGIN, h+2*MARGIN), 3).convert("L")
                contexts.append(np.asarray(context))
                plane = context.crop((MARGIN, MARGIN, MARGIN+w, MARGIN+h))
            luminance.extend(plane.tobytes())
            key = name.encode()
            masks.extend(struct.pack("<H", len(key)) + key + struct.pack("<HHf", w, h, aspect))
            masks.extend(walkable_plane(display, (w, h), vertices).tobytes())
        print(stem, display_size, f"zoom {zoom}", flush=True)

    if not previews_only:
        (resources / "terrain_masks.bin").write_bytes(masks)
        (resources / "d4guides_luma.bin").write_bytes(luminance)
        Image.fromarray(np.vstack(contexts)).save(resources / "d4guides_minimap_context.png")


if __name__ == "__main__":
    build()
