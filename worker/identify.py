"""Classify a private, bounded set of frames, without access to HA credentials."""

import argparse
import hashlib
import json
import os
import shutil
import sys
from collections import defaultdict
from pathlib import Path

PACKAGE = "google/speciesnet/pyTorch/v4.0.3a/1"
DETECTOR = (
    "https://github.com/agentmorris/MegaDetector/releases/download/v5.0/md_v5a.0.1.pt"
)
DETECTOR_FILE = DETECTOR.replace(":", "_").replace("/", "_")
FILES = {
    "info.json": "037133d121d48a5cd53884cdee01374564f32e2cc6f1375ffb39a9bc1cf6000a",
    "geofence_release.20260609.json": "27a88e932e411f73a4937c935fe36cf61a9060a1c488f4c69ade3f19eb8507d1",
    "taxonomy_release.20260609.txt": "4bd5d1a85a63857f557d487c5d86c0911173c59b34977ebc0ee909484ce277f2",
    "always_crop_99710272_22x8_v12_epoch_00148.pt": "d099632044e92a0446869e06e5eb282e24706d5266b4acf5b42f5f23e2b50ade",
    "always_crop_99710272_22x8_v12_epoch_00148.labels.20260609.txt": "e0c41415d9b29dfd6d2e2494205d1197d28595cc6f69cb129495f9827155547e",
    DETECTOR_FILE: "fe3e90e4b1955821ab7c1f88b446dc0c8cb25e109fdd1872916a55305294a5ef",
}


def valid(path: Path, name: str) -> bool:
    if not path.is_file() or path.is_symlink():
        return False
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest() == FILES[name]


def prepare(root: Path) -> None:
    """Download public weights only, separately from inference."""
    root.mkdir(parents=True, exist_ok=True)
    if all(valid(root / f, f) for f in FILES):
        return
    import kagglehub
    import requests

    cached = Path(kagglehub.model_download(PACKAGE))
    for name in FILES:
        target = root / name
        if valid(target, name):
            continue
        stage = root / (name + ".part")
        if name == DETECTOR_FILE:
            with requests.get(DETECTOR, stream=True, timeout=(15, 90)) as response:
                response.raise_for_status()
                with stage.open("wb") as output:
                    for chunk in response.iter_content(1024 * 512):
                        output.write(chunk)
                        if output.tell() > 300_000_000:
                            raise ValueError("detector too large")
        else:
            shutil.copyfile(cached / name, stage)
        if not valid(stage, name):
            raise ValueError("incorrect model file")
        os.replace(stage, target)


def overlaps(box, other):
    x, y, w, h = box
    a, b, c, d = other
    intersection = max(0, min(x + w, a + c) - max(x, a)) * max(
        0, min(y + h, b + d) - max(y, b)
    )
    return intersection > 0.65 * min(w * h, c * d)


def decide(rows):
    """Independent frames, not two overlapping boxes in a single frame."""
    votes = defaultdict(dict)
    best = (-1, 0)
    peak = 0
    for index, row in enumerate(rows):
        if row.get("failures"):
            raise ValueError("frame failed")
        boxes = []
        for item in sorted(row["detections"], key=lambda d: -d["conf"]):
            conf = item["conf"]
            if item["label"] in ("human", "person") and conf >= 0.20:
                return {"private": True}, None
            if item["label"] != "animal" or conf < 0.55:
                continue
            box = item["bbox"]
            if any(overlaps(box, b) for b in boxes):
                continue
            boxes.append(box)
            x, y, w, h = box
            inside = min(x, y, 1 - x - w, 1 - y - h) > 0.01
            quality = conf * (w * h) ** 0.5 * (1 if inside else 0.55)
            best = max(best, (quality, index))
            info = item.get("processed_classification") or {}
            label = info.get("class", "").split(";")[-1].strip().lower()
            score = float(info.get("score") or 0)
            if 0.65 <= score <= 1 and label not in (
                "",
                "blank",
                "animal",
                "no cv result",
                "vehicle",
                "human",
            ):
                votes[label][index] = max(votes[label].get(index, 0), score)
        peak = max(peak, len(boxes))
    candidates = [
        (len(v), sum(v.values()) / len(v), name)
        for name, v in votes.items()
        if len(v) >= 2 and max(v.values()) >= 0.78
    ]
    _, score, label = max(candidates, default=(0, None, None))
    return {
        "private": False,
        "label": label,
        "score": score,
        "count": peak or None,
    }, best[1]


def infer(weights: Path, frames: Path, country: str, region: str) -> None:
    if not all(valid(weights / f, f) for f in FILES):
        raise ValueError("unverified model files")
    from PIL import Image, ImageOps
    from speciesnet import SpeciesNet

    paths = sorted(frames.glob("frame-*.jpg"))
    if not 1 <= len(paths) <= 12:
        raise ValueError("expected one to twelve frames")
    model = SpeciesNet(str(weights))
    raw = model.predict(
        filepaths=[str(p) for p in paths],
        country=country or None,
        admin1_region=region or None,
        run_mode="single_thread",
        batch_size=1,
    )
    rows = {row["filepath"]: row for row in raw["predictions"]}
    decision, index = decide([rows[str(p)] for p in paths])
    if index is not None:
        with Image.open(paths[index]) as image:
            thumb = ImageOps.contain(image.convert("RGB"), (896, 504))
            thumb.save(frames / "best.jpg", quality=86)
    (frames / "result.json").write_text(json.dumps(decision, allow_nan=False))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--weights", type=Path, required=True)
    parser.add_argument("--country", default="")
    parser.add_argument("--region", default="")
    operation = parser.add_mutually_exclusive_group(required=True)
    operation.add_argument("--prepare", action="store_true")
    operation.add_argument("--frames", type=Path)
    args = parser.parse_args()
    if args.prepare:
        prepare(args.weights)
    else:
        infer(args.weights, args.frames, args.country, args.region)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, ImportError) as error:
        print(f"Wildlife worker: {type(error).__name__}", file=sys.stderr)
        sys.exit(1)
