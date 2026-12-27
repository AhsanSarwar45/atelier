#!/usr/bin/env python3
"""Downloads the models of the speech program: speech-models.py FOLDER [--samples]

Each file of server/src/sift/downloads.json that belongs to a model goes to
FOLDER/<id>/<path>, the layout that `atelier-speech --models FOLDER` reads. A
file that is there with the right checksum is kept, and an interrupted download
continues. --samples adds the official recordings that speech/tests uses."""
import hashlib
import http.client
import json
import shutil
import sys
from pathlib import Path
from urllib.request import Request, urlopen

LIST = Path(__file__).resolve().parent.parent / "server/src/sift/downloads.json"
MODELS = ("recognition", "english", "voice", "separation", "tagging")
RECORDINGS = "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07/test_wavs/"
SAMPLES = (
    ("zh.wav", 178988, "b77f1794fe374a0ba1ee1dc458bfaf9349496cbbfc32780c50ba3c5a7ad8e373"),
    ("ja.wav", 230444, "460bd8dccb0d2a5f4e29c628f837be4082d13defc64c3fc21dd1b6bb0e119095"),
    ("ko.wav", 147500, "0dc797a5c81ed30fc339d91f3da718ab02854e17ffa37cb93c4c039ac5c6bb9c"),
)
TRIES = 5


def checksum(path):
    with open(path, "rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def download(url, size, sha256, to):
    if to.exists() and checksum(to) == sha256:
        return
    print(f"{to} ({size / 1e6:.1f} MB)", flush=True)
    to.parent.mkdir(parents=True, exist_ok=True)
    part, problem = to.with_name(to.name + ".part"), None
    for _ in range(TRIES):
        have = part.stat().st_size if part.exists() else 0
        if have >= size:
            break
        try:
            with urlopen(Request(url, headers={"Range": f"bytes={have}-"}), timeout=60) as answer:
                with open(part, "ab" if answer.status == 206 else "wb") as file:
                    shutil.copyfileobj(answer, file, 1 << 20)
        except (OSError, http.client.HTTPException) as error:
            problem = error
    if not part.exists() or part.stat().st_size < size:
        sys.exit(f"{url} could not be downloaded: {problem or 'the connection ended early'}")
    if checksum(part) != sha256:
        part.unlink()
        sys.exit(f"{url} has the wrong checksum")
    part.replace(to)


def main(folder, samples):
    for file in json.loads(LIST.read_text()):
        if file["id"] in MODELS:
            download(file["url"], file["bytes"], file["sha256"], folder / file["id"] / file["path"])
    if samples:
        for name, size, sha256 in SAMPLES:
            download(RECORDINGS + name, size, sha256, folder / "samples" / name)


if __name__ == "__main__":
    folders = [one for one in sys.argv[1:] if one != "--samples"]
    if len(folders) != 1 or folders[0].startswith("-"):
        sys.exit("usage: speech-models.py FOLDER [--samples]")
    main(Path(folders[0]), "--samples" in sys.argv)
