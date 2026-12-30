"""The outside world for the tests of Sift, on one port.

`world.py PORT FOLDER [CACHE]` answers as the download server, yt-dlp, YouTube's,
Bilibili's and RuTube's servers, SponsorBlock, the AI and the speech program. Sift sends
every request to `$ATELIER_SIFT_TEST_SERVER/HOST/PATH`; the programs in `bin/`
forward what they are asked to /yt-dlp, /ai and /speech.

`POST /_state` merges a JSON object into the state below, which decides what is
answered. `POST /_reset` puts it back and empties the log. `GET /_log` returns
every request so far.
"""
import base64
import copy
import fcntl
import hashlib
import itertools
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlsplit

PORT, FOLDER = int(sys.argv[1]), sys.argv[2]
CACHE = sys.argv[3] if len(sys.argv) > 3 else FOLDER
HERE = os.path.dirname(os.path.abspath(__file__))
ME = f"http://127.0.0.1:{PORT}"
LOCK, MEDIA_LOCK, LOG = threading.Lock(), threading.Lock(), []
SPEECH = [[0, 4, "Prices rose in the spring."], [4, 9, "Then they fell again."], [9, 14, "Nobody expected that."]]
CHINESE = [[0, 4, "春天价格上涨了。"], [4, 9, "然后又下降了。"], [9, 14, "没有人预料到。"]]
STATE = {
    "videos": {},          # id: what differs from `video()`
    "search": {},          # phrase, or "*": the ids found
    "uploads": {},         # channel id: the ids found
    "refuse": [],          # yt-dlp identities that YouTube refuses, or "*"
    "refuseLinks": [],     # yt-dlp identities whose links are refused
    "withoutCaptions": ["ios_producer"], # yt-dlp identities that are given no captions
    "slow": {},            # yt-dlp identity: seconds
    "slowLinks": 0,        # seconds before a YouTube link answers
    "ytdlp": "2026.12.20", # the version that the download server offers
    "badYtdlp": [],        # versions whose lookups fail with an error of their own
    "stops": [],           # ids whose first link stops after 1 MB
    "expired": {},         # id: the last lookup whose links have expired
    "cut": {},             # download id: bytes after which the connection ends, once
    "corrupt": [],         # download ids with a wrong content
    "pace": {},            # download id: bytes a second
    "segments": {},        # id: SponsorBlock segments
    "bilibili": {},        # refuse: "412"|"voucher", unreadable: [...], results: [...], deadServers: [...], captions: {...}
    "rutube": {},          # refuse: a status, unreadable: [...], results: [...], uploads: {channel: [...]}, deadServers: [...], captions: {id: {language: lines}},
                           # own: the languages whose captions the uploader wrote, closed: {id: why}
    "ai": {},              # step: values that replace the made-up answer, or a list of them for each next run;
                           # in "check", `pages` are those that the search returns, and it opens those with `opened`
    "aiFails": {},         # step: [what each next run does], "ok" when it answers
    "aiSeconds": {},       # step: seconds before the answer
    "speech": {},          # do: values that replace the made-up answer
    "speechSeconds": 0,
    "speechVersion": "1",  # the speech program that the download server offers
    "weekly": 1.0,         # percent of the account's weekly limit in use
}
FIRST = copy.deepcopy(STATE)


def merge(old, new):
    for key, value in new.items():
        if isinstance(value, dict) and isinstance(old.get(key), dict) and value:
            merge(old[key], value)
        else:
            old[key] = value


def clock(now=None):
    """Sift's own time, now or at another time of the computer's clock. The test writes `OFFSET RATE SINCE`: since then it runs RATE times as fast, OFFSET seconds ahead."""
    try:
        with open(os.path.join(FOLDER, "..", "clock"), encoding="utf-8") as file:
            offset, rate, since = map(float, file.read().split())
        return since + ((now or time.time()) - since) * rate + offset
    except (OSError, ValueError):
        return now or time.time()


def log(kind, started=None, **more):
    """`started` is when a program was started: on a busy computer it reports later."""
    now = clock(started)
    with LOCK:
        LOG.append({"kind": kind, "at": now, **more})
        return sum(one["kind"] == kind for one in LOG)


# ---------------------------------------------------------------- downloads

def sized(name, size):
    return (hashlib.sha256(name.encode()).digest() * (size // 32 + 1))[:size]


def download(name):
    path = os.path.join(HERE, "bin", name)
    if os.path.exists(path):
        with open(path, "rb") as file:
            data = file.read()
        return data.replace(b"@VERSION@", STATE["ytdlp" if name == "yt-dlp" else "speechVersion"].encode())
    return sized(name, 3_000_000 if name == "recognition" else 200_000)


DOWNLOADS = ["yt-dlp", "quickjs", "atelier-speech", "recognition", "english", "voice", "separation", "tagging"]


def downloads():
    files = []
    for name in DOWNLOADS:
        data = download(name)
        files.append({"id": name, "url": f"{ME}/files/{name}", "sha256": hashlib.sha256(data).hexdigest(),
                      "bytes": len(data), "unpacked": len(data),
                      **({"version": STATE["ytdlp"]} if name == "yt-dlp" else {})})
    return files


# -------------------------------------------------------------------- media

SIZES = {"160": (256, 144, 100), "136": (1280, 720, 900), "137": (1920, 1080, 1800)}


def encode(args, suffix=".mp4"):
    """Encode identical inputs once across concurrent instances of the fixture."""
    key = hashlib.sha256(json.dumps(args).encode()).hexdigest()
    path = os.path.join(CACHE, key + suffix)
    if not os.path.exists(path):
        with open(path + ".lock", "a+b") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            if not os.path.exists(path):
                with tempfile.TemporaryDirectory(dir=CACHE) as work:
                    output = os.path.join(work, "output" + suffix)
                    subprocess.run(["ffmpeg", "-v", "error", "-y", *args, output], check=True)
                    os.replace(output, path)
    return Path(path)


def media(seconds, track):
    """Path to a fragmented file with a segment index, as the sites serve it."""
    if track in SIZES:
        width, height, rate = SIZES[track]
        # Hours of video are made in seconds and stay small.
        fps, rate = (10, rate) if seconds <= 600 else (1, max(rate // 10, 10))
        what = ["-f", "lavfi", "-i", f"testsrc2=size={width}x{height}:rate={fps}:duration={seconds}", "-c:v", "libx264", "-preset", "ultrafast",
                "-b:v", f"{rate}k", "-minrate", f"{rate}k", "-maxrate", f"{rate}k", "-bufsize", f"{rate}k", "-x264-params", "nal-hrd=cbr", "-g", str(2 * fps), "-pix_fmt", "yuv420p"]
    else:
        what = ["-f", "lavfi", "-i", f"sine=frequency=220:duration={seconds}", "-af", "volume=0.05", "-c:a", "aac", "-b:a", "96k" if seconds <= 600 else "16k"]
    flags = "+dash+global_sidx+frag_keyframe" if track in SIZES else "+dash+global_sidx"
    return encode([*what, "-movflags", flags, "-frag_duration", "2000000"])


def storyboard():
    """One sheet of twelve previews for sites that supply thumbnails."""
    return encode(["-f", "lavfi", "-i", "testsrc2=size=160x90:rate=1:duration=12",
                   "-vf", "tile=4x3", "-frames:v", "1", "-q:v", "4"], ".jpg")


def boxes(data, at=0):
    """(name, start, end) of each MP4 box in a row."""
    while at + 8 <= len(data):
        size = int.from_bytes(data[at:at + 4], "big")
        yield data[at + 4:at + 8], at, at + size
        at += size


def inside(data, *names):
    """Where the content of an MP4 box is, by the names of the boxes around it and its own."""
    start = 0
    for name in names:
        start = next(first + 8 for one, first, _ in boxes(data, start) if one == name)
    return start


# Key frames of a test video, in seconds: further apart than the pieces, so some numbers have no picture.
KEYS_APART = 5
RUTUBE_SIZES = {"144": (256, 144, 138), "480": (848, 476, 500), "720": (1280, 720, 900), "1080": (1920, 1080, 1800)}
PIECES = {}


def piece_at(time):
    """The number of the piece that a time is in, as nginx's VOD module cuts with the settings of RuTube: 2, 2, 4, 4, … seconds."""
    return int((time + 0.001) // 2) + 1 if time + 0.001 < 4 else int((time + 0.001) // 4) + 2


def pieces(seconds, track):
    """What starts the decoder, and {number: (start, end, file)}, as nginx's VOD module makes them of a test video."""
    with MEDIA_LOCK:
        if (seconds, track) in PIECES:
            return PIECES[seconds, track]
        if track in RUTUBE_SIZES:
            width, height, rate = RUTUBE_SIZES[track]
            fps = 25 if seconds <= 120 else 10
            what = ["-f", "lavfi", "-i", f"testsrc2=size={width}x{height}:rate={fps}:duration={seconds}", "-c:v", "libx264", "-preset", "ultrafast", "-bf", "2", "-b:v", f"{rate}k",
                    "-g", str(KEYS_APART * fps), "-keyint_min", str(KEYS_APART * fps), "-sc_threshold", "0", "-pix_fmt", "yuv420p", "-movflags", "+empty_moov+default_base_moof+frag_keyframe"]
        else:
            what = ["-f", "lavfi", "-i", f"sine=frequency=220:duration={seconds}", "-af", "volume=0.05", "-c:a", "aac", "-b:a", "96k", "-movflags", "+empty_moov+default_base_moof+frag_every_frame"]
        data = encode(what).read_bytes()
    first = data.index(b"moof") - 4
    head = data[:first].replace(b"edts", b"free")
    rate = int.from_bytes(data[(at := inside(head, b"moov", b"trak", b"mdia", b"mdhd") + 12):at + 4], "big")
    # Each fragment: when it is decoded, how late its first picture is shown, and its bytes.
    found, moof = [], None
    for name, start, end in boxes(data, first):
        if name == b"moof":
            moof = start
        elif name == b"mdat":
            found.append(bytearray(data[moof:end]))
    timed = [(int.from_bytes(one[(at := inside(one, b"moof", b"traf", b"tfdt") + 4):at + 8], "big") / rate, one) for one in found]
    made = {}
    for number, group in itertools.groupby(timed, lambda one: piece_at(one[0])):
        own = list(group)
        if own[0][0] >= seconds:
            continue
        late = 0
        if track in RUTUBE_SIZES:
            # nginx counts the delay of the first picture twice.
            samples = inside(own[0][1], b"moof", b"traf", b"trun")
            flags = int.from_bytes(own[0][1][samples + 1:samples + 4], "big")
            late = int.from_bytes(own[0][1][(at := samples + 8 + 4 * sum(bool(flags & bit) for bit in (0x1, 0x4, 0x100, 0x200, 0x400))):at + 4], "big") if flags & 0x800 else 0
            for time, one in own:
                at = inside(one, b"moof", b"traf", b"tfdt") + 4
                one[at:at + 8] = (round(time * rate) + late).to_bytes(8, "big")
        body = b"".join(bytes(one) for _, one in own)
        made[number] = (own[0][0], late / rate, body)
    starts = [start for start, _, _ in made.values()] + [seconds]
    done = {}
    for (number, (start, late, body)), end in zip(made.items(), starts[1:]):
        words = [0, 1, rate, round((start + late) * rate), 0, 1, len(body), round((end - start) * rate), 0x90000000]
        index = b"sidx" + b"".join(word.to_bytes(4, "big") for word in words)
        kind = b"stypiso6\0\0\0\1iso6dash"
        done[number] = (start, end, (len(kind) + 4).to_bytes(4, "big") + kind + (len(index) + 4).to_bytes(4, "big") + index + body)
    with MEDIA_LOCK:
        PIECES[seconds, track] = head, done
    return head, done


def ranges(path):
    """(initialization, index) as `first-last` byte ranges, read from the top-level boxes."""
    with path.open("rb") as file:
        while len(header := file.read(8)) == 8:
            at = file.tell() - 8
            size = int.from_bytes(header[:4], "big")
            if size < 8:
                break
            if header[4:] == b"sidx":
                return f"0-{at - 1}", f"{at}-{at + size - 1}"
            file.seek(at + size)
    return "0-0", "0-0"


# ------------------------------------------------------------------ YouTube

def video(name):
    number = int(hashlib.sha256(name.encode()).hexdigest()[:6], 16)
    made = {
        "title": f"Video {name}", "channel": f"Channel {number % 7}", "channel_id": f"UC{number % 7:022d}", "duration": 30,
        "upload_date": time.strftime("%Y%m%d", time.gmtime(time.time() - 86400 * (number % 20 + 1))), "view_count": number % 90000,
        "description": "A description.", "language": "en", "captions": {"en": SPEECH}, "chapters": None,
    }
    return {**made, **STATE["videos"].get(name, {})}


def links(name):
    """One lookup's links. Each lookup gets links of its own, so a test can expire the earlier ones."""
    with LOCK:
        return sum(one["kind"] == "yt-dlp" and one.get("id") == name for one in LOG)


def details(name, identity):
    one, turn = video(name), links(name)
    formats = []
    previews = STATE.get("storyboards", False)
    for track in [*SIZES, "140"]:
        width, height, rate = SIZES.get(track, (None, None, 96))
        formats.append({
            "format_id": track, "ext": "mp4" if track in SIZES else "m4a", "protocol": "https", "tbr": rate, "width": width, "height": height,
            "url": f"https://rr1.googlevideo.com/videoplayback?id={name}&itag={track}&turn={turn}&as={identity}", "fps": 10 if track in SIZES else None,
            "vcodec": "avc1.64001f" if track in SIZES else "none", "acodec": "none" if track in SIZES else "mp4a.40.2",
            "filesize": media(one["duration"], track).stat().st_size if not previews and one["duration"] <= 120 else None,
            "language": one["language"], "http_headers": {"User-Agent": "stub"},
        })
    if previews:
        formats.append({"format_id": "sb0", "protocol": "mhtml", "columns": 4, "rows": 3, "width": 160, "height": 90,
                        "fragments": [{"url": f"https://i.ytimg.com/sb/{name}/storyboard3_L0/M0.jpg"}]})
    captions = {code: [{"ext": "json3", "url": f"https://www.youtube.com/api/timedtext?v={name}&lang={code}&fmt=json3"}] for code in (one["captions"] or {} if identity not in STATE["withoutCaptions"] else {})}
    return {"id": name, "extractor": "youtube", "extractor_key": "Youtube", "webpage_url": f"https://www.youtube.com/watch?v={name}", **{k: v for k, v in one.items() if k != "captions"},
            "uploader": one["channel"], "thumbnail": f"https://i.ytimg.com/vi/{name}/hqdefault.jpg", "formats": formats, "subtitles": captions, "automatic_captions": {}}


def flat(ids):
    return [{"_type": "url", "ie_key": "Youtube", "id": name, "url": f"https://www.youtube.com/watch?v={name}",
             **{k: v for k, v in video(name).items() if k in ("title", "channel", "channel_id", "duration", "view_count", "upload_date")},
             "timestamp": time.mktime(time.strptime(video(name)["upload_date"], "%Y%m%d"))} for name in ids]


def yt_dlp(args, version, started):
    text = " ".join(args)
    identity = (re.search(r"player_client=([a-z_,]+)", text) or [None, "default"])[1]
    if "--version" in args:
        log("yt-dlp", started, what="version", argv=args)
        return {"out": version + "\n"}
    target = next((arg for arg in reversed(args) if re.search(r"ytsearch|youtube\.com|youtu\.be|bilibili\.com|^BV", arg)), "")
    name = re.search(r"(?:v=|youtu\.be/|/shorts/)([\w-]{4,})", target)
    whose = re.search(r"/channel/([\w-]+)", target)
    bili = re.search(r"BV\w+", target)
    what = "bilibili" if bili else "lookup" if name else "uploads" if whose else "search"
    log("yt-dlp", started, what=what, id=(name or whose or bili or [None, None])[1 if name or whose else 0] if name or whose or bili else None,
        target=unquote(target), identity=identity, argv=args, version=version, cookies="--cookies" in text)
    time.sleep(STATE["slow"].get(identity, 0))
    if version in STATE["badYtdlp"]:
        return {"err": "ERROR: [youtube] Unable to extract player version", "code": 1}
    if not bili and ("*" in STATE["refuse"] or identity in STATE["refuse"]):
        return {"err": "ERROR: [youtube] Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication.", "code": 1}
    if name:
        return {"out": json.dumps(details(name[1], identity)) + "\n"}
    if bili:
        page = STATE["videos"].get(bili[0], {})
        formats = [{"format_id": track, "ext": "mp4", "protocol": "https", "url": f"https://upos-a.bilivideo.com/{bili[0]}/1/{track}.m4s?by=yt-dlp",
                    "vcodec": "avc1" if track != "140" else "none", "acodec": "mp4a.40.2" if track == "140" else "none",
                    "width": SIZES.get(track, (None,))[0], "height": SIZES.get(track, (0, None))[1], "tbr": SIZES.get(track, (0, 0, 96))[2]} for track in [*SIZES, "140"]]
        return {"out": json.dumps({"id": bili[0], "title": page.get("title", f"Video {bili[0]}"), "uploader": page.get("channel", "Maker"), "duration": page.get("duration", 30), "formats": formats}) + "\n"}
    if whose:
        ids = STATE["uploads"].get(whose[1], [])
    else:
        ids = next((ids for phrase, ids in STATE["search"].items() if phrase != "*" and phrase in unquote(target).replace("+", " ")), STATE["search"].get("*", []))
    rows = flat(ids)
    if "-J" in args or "--dump-single-json" in args:
        return {"out": json.dumps({"_type": "playlist", "entries": rows}) + "\n"}
    return {"out": "".join(json.dumps(row) + "\n" for row in rows)}


# ----------------------------------------------------------------- Bilibili

def bilibili_row(one):
    name = one.get("bvid")
    return {"type": "video", "id": 1, "author": one.get("author", "Maker"), "mid": one.get("mid", 77), "aid": 1, **({"bvid": name} if name else {}),
            "title": one.get("title", f"Video {name}"), "description": "-", "pic": f"//i2.hdslb.com/bfs/{name}.jpg", "play": one.get("views", 14140), "tag": "tag",
            "pubdate": one.get("pubdate", int(time.time()) - 86400 * 3), "duration": one.get("length", "0:30"), "like": 5, "is_pay": 0}


def bilibili_page(query):
    """The search page's own form: a function whose arguments hold the repeated values."""
    given = STATE["bilibili"]
    if "search" in given.get("unreadable", []):
        return "<html><script>window.__pinia=somethingNew()</script></html>"
    rows = [bilibili_row(one) for one in given.get("results", [])]
    if "order=pubdate" in query:
        rows.sort(key=lambda row: -row["pubdate"])
    body = json.dumps(rows, ensure_ascii=False).replace('"is_pay": 0', "is_pay:b").replace('"like": 5', "like:c")
    evil = "" if not given.get("evil") else f",evil:fetch('{ME}/_ran')"
    if evil:
        return f"<html><script>window.__pinia=(function(a,b,c){{return {{searchTypeResponse:{{searchTypeResponse:{{result:{body}{evil}}}}}}}}}(null,0,5))</script></html>"
    return f"<html><script>window.__pinia=(function(a,b,c){{return {{searchTypeResponse:{{searchTypeResponse:{{result:{body},next:a,rate:.5,none:void 0}}}}}}}}(null,0,5))</script></html>"


def bilibili_api(path, query, cookie):
    given, name = STATE["bilibili"], (query.get("bvid") or [""])[0]
    one = STATE["videos"].get(name, {})
    if given.get("refuse") == "voucher":
        return {"code": 0, "message": "0", "data": {"v_voucher": "voucher_stub"}}
    if path.endswith("/view"):
        if "details" in given.get("unreadable", []):
            return {"code": 0, "data": {"renamed": True}}
        parts = one.get("parts", [30])
        # Bilibili states lengths in whole seconds, rounded up.
        return {"code": 0, "data": {"bvid": name, "aid": 1, "cid": 1, "title": one.get("title", f"Video {name}"), "desc": "Text", "owner": {"mid": one.get("mid", 77), "name": one.get("channel", "Maker")},
                                    "duration": sum(map(math.ceil, parts)), "pubdate": int(time.time()) - 86400 * 3, "stat": {"view": 14140}, "pic": f"https://i2.hdslb.com/{name}.jpg",
                                    "pages": [{"cid": at + 1, "page": at + 1, "part": f"Part {at + 1}", "duration": math.ceil(length)} for at, length in enumerate(parts)]}}
    if path.endswith("/playurl"):
        if "streams" in given.get("unreadable", []):
            return {"code": 0, "data": {"renamed": True}}
        part = int((query.get("cid") or ["1"])[0])
        length = one.get("parts", [30])[part - 1]

        def stream(track, number, codecs):
            init, index = ranges(media(length, track))
            width, height, rate = SIZES.get(track, (0, 0, 96))
            spare = [f"https://upos-b.bilivideo.com/{name}/{part}/{track}.m4s", f"https://upos-c.bilivideo.com/{name}/{part}/{track}.m4s"]
            return {"id": number, "baseUrl": f"https://upos-a.bilivideo.com/{name}/{part}/{track}.m4s", "base_url": f"https://upos-a.bilivideo.com/{name}/{part}/{track}.m4s", "backupUrl": spare, "backup_url": spare,
                    "bandwidth": rate * 1000, "codecs": codecs, "width": width, "height": height, "SegmentBase": {"Initialization": init, "indexRange": index}}
        return {"code": 0, "data": {"timelength": round(length * 1000), "dash": {"duration": math.ceil(length), "video": [stream("137", 80, "avc1.640028"), stream("136", 64, "avc1.64001f"), stream("160", 16, "avc1.64000c")],
                                                                           "audio": [stream("140", 30280, "mp4a.40.2")]}}}
    if "/player/" in path:
        lists = given.get("captions", {}).get(name) if "SESSDATA" in (cookie or "") else None
        return {"code": 0, "data": {"subtitle": {"subtitles": [{"lan": "ai-zh", "subtitle_url": f"//aisubtitle.hdslb.com/{name}.json"}] if lists else []}}}
    return {"code": -404, "message": "nothing here"}


# ------------------------------------------------------------------- RuTube

def rutube_row(one):
    name = one["id"]
    made = {"title": f"Video {name}", "description": "-", "duration": 30, "hits": 14140, "author": {"id": 77, "name": "Maker"}, "thumbnail_url": f"https://pic.rtbcdn.ru/video/{name}.jpg",
            "publication_ts": time.strftime("%Y-%m-%dT11:00:30", time.gmtime(time.time() - 86400 * 3)), "created_ts": "2020-01-01T00:00:00"}
    return {**made, **{f"is_{flag}": False for flag in ("livestream", "paid", "adult", "locked", "hidden", "deleted", "audio")}, **one}


def rutube(host, path, query):
    """(status, answer) of RuTube's own servers. An answer in bytes is a file."""
    given = STATE["rutube"]
    if given.get("refuse"):
        return given["refuse"], {"detail": "refused"}
    unreadable = given.get("unreadable", [])
    if path.startswith("/api/search/video/"):
        return 200, {"renamed": True} if "search" in unreadable else {"results": [rutube_row(one) for one in given.get("results", [])]}
    if whose := re.fullmatch(r"/api/video/person/(\w+)/", path):
        return 200, {"results": [rutube_row(one) for one in given.get("uploads", {}).get(whose[1], [])]}
    if asked := re.fullmatch(r"/api/play/options/(\w+)/", path):
        name = asked[1]
        one = {**next((rutube_row(row) for row in given.get("results", []) if row["id"] == name), rutube_row({"id": name})), **STATE["videos"].get(name, {})}
        if name in given.get("closed", {}):
            return 200, {"detail": {"id": 11, "languages": [{"lang": "rus", "title": "Нет"}, {"lang": "eng", "title": given["closed"][name]}]}}
        if "details" in unreadable:
            return 200, {"renamed": True}
        captions = [{"format": "srt", "file": f"https://pic.rtbcdn.ru/subtitle/{name}-{code}.srt", "code": code, "is_autogenerated": code not in given.get("own", []), "langTitle": code}
                    for code in given.get("captions", {}).get(name, {})]
        return 200, {**{key: one[key] for key in ("title", "description", "thumbnail_url", "author")}, "duration": round(one["duration"] * 1000), "acl_access": {"allowed": True, "err_code": 0, "err_text": ""},
                     "live_streams": {}, "stream_type": None, "drm_token": None, "captions": captions, "video_balancer": {"default": "", "m3u8": f"https://bl.rutube.ru/route/{name}.m3u8?guids=stub&expire=1"}}
    if route := re.fullmatch(r"/route/(\w+)\.m3u8", path):
        lines = ["#EXTM3U"]
        for track, (width, height, rate) in RUTUBE_SIZES.items():
            for server in ("river-3-301.rtbcdn.ru", "river-1.rutube.ru"):
                lines += [f'#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH={rate * 1000},FRAME-RATE=25,CODECS="avc1.64001f, mp4a.40.2",RESOLUTION={width}x{height}',
                          f"https://{server}/hls-vod/token/1799190801/2624/0x500/{route[1]}-{track}.mp4.m3u8?i={width}x{height}_{rate}"]
        return 200, "\n".join(["#EXTM3U"] if "streams" in unreadable else lines).encode()
    if stream := re.fullmatch(r"/hls-vod/token/1799190801/2624/0x500/(\w+)-(\d+)\.mp4(\.m3u8|/.+)", path):
        name, track, what = stream.groups()
        if host.split(".")[0] in given.get("deadServers", []):
            return 403, b""
        length = STATE["videos"].get(name, {}).get("duration", next((row.get("duration", 30) for row in given.get("results", []) if row["id"] == name), 30))
        if what == ".m3u8":
            lines = [f"#EXTINF:{end - start:.3f},\n{name}-{track}.mp4/segment-{number}-v1-a1.ts" for number, (start, end, _) in pieces(length, track)[1].items()]
            return 200, "\n".join(["#EXTM3U", "#EXT-X-VERSION:3", "#EXT-X-TARGETDURATION:4", "#EXT-X-MEDIA-SEQUENCE:1", "#EXT-X-PLAYLIST-TYPE:VOD", "#EXT-X-INDEPENDENT-SEGMENTS", *lines, "#EXT-X-ENDLIST", ""]).encode()
        if host == "river-1.rutube.ru":
            return 502, b""  # This server has only pieces that hold picture and sound together.
        if what in ("/init-v1.mp4", "/init-a1.mp4"):
            return 200, pieces(length, track if "v1" in what else "sound")[0]
        if piece := re.fullmatch(r"/segment-(\d+)-(v1|a1)\.m4s", what):
            found = pieces(length, track if piece[2] == "v1" else "sound")[1].get(int(piece[1]))
            return (200, found[2]) if found else (404, b"")
    return 404, {"detail": "nothing here"}


# ----------------------------------------------------------- AI and speech

STEPS = [("subjects", "plan"), ("sections", "reading"), ("checks", "check"), ("ai_evidence", "score"), ("lines", "translate"), ("names", "headings")]


def step_of(schema):
    names = schema.get("properties", {})
    if "videos" in names:
        return "criteria" if "criteria" in json.dumps(names["videos"]) else "firstLook"
    return next((step for name, step in STEPS if name in names), "score" if "verdict" in names else "other")


def made_up(schema, name=""):
    kind = schema.get("type")
    if "enum" in schema:
        return schema["enum"][0]
    if kind == "object":
        return {key: made_up(value, key) for key, value in schema.get("properties", {}).items()}
    if kind == "array":
        return [made_up(schema["items"], name) for _ in range(schema.get("minItems", 0))]
    if kind in ("integer", "number"):
        return 60 if schema.get("maximum") == 100 else schema.get("minimum", 0)
    return kind == "boolean" or f"Stub {name}"


def answer(given):
    schema, prompt = given["schema"], given["text"]
    step = step_of(schema)
    # The numbered lines that a translation asks for; the ones before "Context only" are not among them.
    asked = re.findall(r'^\W*(?:"n": ?)?(\d+)\W', prompt.split("Context only")[-1], re.M) if step in ("translate", "headings") else []
    log("ai", step=step, numbers=[int(n) for n in dict.fromkeys(asked)], **given)
    fails = STATE["aiFails"].get(step, [])
    does = fails[min(times_of(step), len(fails)) - 1] if fails else "ok"
    seconds = STATE["aiSeconds"].get(step, 0)
    made = made_up(schema)
    numbered = [json.loads(line) for line in prompt.splitlines() if re.match(r'\{"n": ?\d+', line)]
    if step == "plan":
        # The topic is in every phrase, so each topic can find videos of its own.
        topic = (re.search(r"^Topic: (.*)$", prompt, re.M) or [None, ""])[1]
        for at, one in enumerate(made["subjects"]):
            one.update({key: f"{topic} {key} phrase {at}" for key in one if key != "name"}, name=f"Subject {at}")
    if step == "reading":
        made["sections"] = [{**made_up(schema["properties"]["sections"]["items"]), "at": 0, "name": "All of it"}]
        made["claims"] = [{**made_up(schema["properties"]["claims"]["items"]), "claim": "Prices rose in spring", "at": 1}]
    if step == "check":
        table = {"title": "Price table", "url": "https://example.com/found", "type": "data", "published_by": "maker", "shows": "supports", "basis": "Counted by the statistics office in 2026", "own": False}
        made["checks"] = [{"claim": 0, "finding": "The table shows it", "links": [table]}]
    if step == "firstLook":
        made["videos"] = [{**made_up(schema["properties"]["videos"]["items"]), "n": one["n"], "promise": STATE["videos"].get(id_of(one["title"]), {}).get("promise", 60),
                           "subject": -1, "different": STATE["videos"].get(id_of(one["title"]), {}).get("different", False), "title_en": f"English: {one['title']}" if re.search(r"[^\x00-\x7f]", one["title"]) else one["title"]} for one in numbered]
    if step == "criteria":
        texts = re.findall(r"^(\d+): ", prompt.split("Videos:")[0], re.M)
        made["videos"] = [{"n": one["n"], "criteria": [{"c": int(c), "match": 100, "note": "Shown"} for c in texts]} for one in numbered]
    if step in ("translate", "headings"):
        kind = "lines" if step == "translate" else "names"
        made[kind] = [{"n": int(n), "en": f"English line {n}"} for n in dict.fromkeys(asked)]
        skip = STATE["ai"].get("skipLines", [])
        if skip and times_of(step) == 1:
            made[kind] = [line for line in made[kind] if line["n"] not in skip]
    chosen = STATE["ai"].get(step)
    if isinstance(chosen, list):
        chosen = chosen[min(times_of(step), len(chosen)) - 1]
    if isinstance(chosen, dict):
        made.update(chosen)
    pages = made.pop("pages", [{"title": "Price table", "url": "https://example.com/found", "opened": True}])
    if step == "score":
        made.update({"relevance": 100, "ai_confidence": 0, "ai_use": "none", "firsthand": "studied"})
        name = next((name for name, one in STATE["videos"].items() if one.get("title", f"Video {name}") in prompt), None)
        made.update(STATE["videos"].get(name, {}).get("scores", {}))
    return {"does": does, "seconds": seconds, "answer": made, "sources": pages if given.get("web") else []}


def times_of(step):
    with LOCK:
        return sum(one["kind"] == "ai" and one["step"] == step for one in LOG)


def id_of(title):
    return next((name for name, one in STATE["videos"].items() if one.get("title") == title), title.removeprefix("Video "))


def speech(given):
    log("speech", **{key: value for key, value in given.items() if key != "id"})
    time.sleep(STATE["speechSeconds"])
    do = given.get("do")
    made = {
        "recognise": {"language": "zh", "lines": [{"start": a, "end": b, "text": text} for a, b, text in CHINESE]},
        "detect": {"spans": [[a, b] for a, b, _ in CHINESE]}, "tag": {"added": 0.0}, "speak": {"seconds": 2.0}, "separate": {},
    }.get(do, {"error": f"unknown request {do}"})
    for key in ("out", "voice", "rest"):
        if str(given.get(key, "")).startswith("/"):
            # Each sound has a tone of its own, so a test can tell which were mixed.
            tone = {"voice": 440, "rest": 880, "out": 1320}[key]
            ran = subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"sine=frequency={tone}:duration={30 if key != 'out' else 3}", "-af", "volume=0.5", "-ar", "44100", given[key]])
            if ran.returncode:
                return {"id": given.get("id"), "error": f"{given[key]} could not be written"}
    return {"id": given.get("id"), **made, **STATE["speech"].get(do, {})}


# ------------------------------------------------------------------- server

class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def send(self, body, status=200, kind="application/json", headers=()):
        data = body if isinstance(body, bytes) else body.encode() if isinstance(body, str) else json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        for name, value in headers:
            self.send_header(name, value)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)

    def file(self, data, limit=None, pace=None, kind="video/mp4"):
        """`data`, or the range asked for. `limit`: bytes from the start after which the connection ends."""
        size = data.stat().st_size if isinstance(data, Path) else len(data)
        first, last = 0, size - 1
        asked = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        if asked:
            first, last = int(asked[1]), min(int(asked[2] or last), last)
        self.send_response(206 if asked else 200)
        self.send_header("Content-Type", kind)
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(last - first + 1))
        if asked:
            self.send_header("Content-Range", f"bytes {first}-{last}/{size}")
        self.end_headers()
        if limit is not None:
            self.close_connection = True
            last = min(last, limit - 1)
        with data.open("rb") if isinstance(data, Path) else BytesIO(data) as stream:
            stream.seek(first)
            for at in range(first, last + 1, 65536):
                self.wfile.write(stream.read(min(65536, last + 1 - at)))
                if pace and limit is None:
                    time.sleep(65536 / pace)

    def body(self):
        return self.rfile.read(int(self.headers.get("Content-Length") or 0))

    def do_HEAD(self):
        self.do_GET()

    def do_POST(self):
        path, body = urlsplit(self.path).path, self.body()
        given = json.loads(body or b"{}")
        if path == "/_state":
            with LOCK:
                if list(given.get("search", {})) == ["*"]:
                    STATE["search"] = {}  # From now on every phrase finds the same.
                merge(STATE, given)
            self.send({})
        elif path == "/_reset":
            with LOCK:
                STATE.clear()
                STATE.update(copy.deepcopy(FIRST))
                LOG.clear()
            self.send({})
        elif path == "/yt-dlp":
            self.send(yt_dlp(given["args"], given["version"], given["started"]))
        elif path == "/ai":
            self.send(answer(given))
        elif path == "/speech":
            self.send(speech(given))
        elif path == "/agent":
            log("agent", **given)
            self.send({})
        else:
            log("http", path=self.path, body=body.decode(errors="replace"))
            self.send({"error": "nothing here"}, 404)

    def do_GET(self):
        address = urlsplit(self.path)
        _, host, *rest = address.path.split("/", 2)
        path, query = "/" + (rest[0] if rest else ""), parse_qs(address.query)
        if host == "_log":
            with LOCK:
                return self.send(LOG)
        if host == "api.anthropic.com":
            log("usage")
            week = STATE["weekly"]
            soon = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 86400 * 3))
            return self.send({"five_hour": {"utilization": 1.0, "resets_at": soon}, "seven_day": {"utilization": week, "resets_at": soon}})
        if host == "_ran":
            log("ran")
            return self.send({})
        log("http", host=host, path=unquote(path), query=unquote(address.query), range=self.headers.get("Range"), cookie=self.headers.get("Cookie"))
        try:
            self.world(host, path, address.query, query)
        except (BrokenPipeError, ConnectionResetError):
            log("gone", host=host, path=path)
            self.close_connection = True

    def world(self, host, path, raw, query):
        if host == "i.ytimg.com" and path.startswith("/sb/"):
            return self.file(storyboard(), kind="image/jpeg")
        if host == "downloads.json":
            return self.send(downloads())
        if host == "files":
            name = path[1:]
            data = download(name)
            if name in STATE["corrupt"]:
                data = sized("corrupt", len(data))
            limit = STATE["cut"].pop(name, None)
            return self.file(data, limit, STATE["pace"].get(name), "application/octet-stream")
        if host == "www.youtube.com" and path == "/api/timedtext":
            lines = (video(query["v"][0])["captions"] or {}).get(query["lang"][0], [])
            return self.send({"events": [{"tStartMs": a * 1000, "dDurationMs": (b - a) * 1000, "segs": [{"utf8": text}]} for a, b, text in lines]})
        if host.endswith("googlevideo.com"):
            name, track, turn = query["id"][0], query["itag"][0], int(query["turn"][0])
            if turn <= STATE["expired"].get(name, 0) or query["as"][0] in STATE["refuseLinks"]:
                return self.send(b"", 403)
            time.sleep(STATE["slowLinks"])
            data = media(video(name)["duration"], track)
            if name in STATE["stops"] and turn == 1:
                first = int((re.match(r"bytes=(\d+)", self.headers.get("Range", "")) or [0, 0])[1])
                return self.send(b"", 403) if first >= 1_000_000 else self.file(data, 1_000_000)
            return self.file(data, pace=3_000_000 if video(name)["duration"] > 60 else None)
        if host == "sponsor.ajay.app":
            prefix = path.rsplit("/", 1)[-1]
            found = [{"videoID": name, "segments": [{"category": c, "segment": [a, b], "actionType": "skip", "UUID": "u"} for c, a, b in parts]}
                     for name, parts in STATE["segments"].items() if hashlib.sha256(name.encode()).hexdigest().startswith(prefix)]
            return self.send(found, 200 if found else 404)
        if host.endswith("bilibili.com"):
            if STATE["bilibili"].get("refuse") == "412":
                return self.send({"code": -412, "message": "request was banned"}, 412)
            if host == "www.bilibili.com":
                return self.send("<html></html>", kind="text/html", headers=[("Set-Cookie", "buvid3=stub; path=/")])
            if host == "search.bilibili.com":
                if STATE["bilibili"].get("refuse") == "voucher":
                    return self.send("<html>v_voucher</html>", kind="text/html")
                return self.send(bilibili_page(raw), kind="text/html; charset=utf-8")
            return self.send(bilibili_api(path, query, self.headers.get("Cookie")))
        if host == "aisubtitle.hdslb.com":
            return self.send({"body": [{"from": a, "to": b, "content": text} for a, b, text in STATE["bilibili"]["captions"][path[1:].removesuffix(".json")]]})
        if host.endswith("bilivideo.com"):
            if host.split(".")[0] in STATE["bilibili"].get("deadServers", []):
                return self.send(b"", 403)
            name, part, track = path[1:].split("/")
            return self.file(media(STATE["videos"].get(name, {}).get("parts", [30])[int(part) - 1], track.removesuffix(".m4s")))
        if host == "pic.rtbcdn.ru" and path.startswith("/subtitle/"):
            name, code = path.removeprefix("/subtitle/").removesuffix(".srt").split("-")

            def stamp(at):
                return f"{int(at // 3600):02}:{int(at // 60 % 60):02}:{int(at % 60):02},{round(at % 1 * 1000):03}"
            lines = STATE["rutube"]["captions"][name][code]
            return self.send("".join(f"{at}\n{stamp(a)} --> {stamp(b)}\n{text}\n\n" for at, (a, b, text) in enumerate(lines, 1)), kind="text/plain")
        if host in ("rutube.ru", "bl.rutube.ru") or host.startswith("river-"):
            status, answer = rutube(host, path, query)
            return self.send(answer, status, "application/octet-stream" if isinstance(answer, bytes) else "application/json")
        if host in ("i.ytimg.com", "i2.hdslb.com", "pic.rtbcdn.ru"):
            return self.send(base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="), kind="image/png")
        self.send({"error": "nothing here"}, 404)


class World(ThreadingHTTPServer):
    request_queue_size = 64
    daemon_threads = True


world = World(("127.0.0.1", PORT), Handler)
print("ready", flush=True)
world.serve_forever()
