"""Download the official game the way the launcher does, for the CI: version manifest, client jar and its
libraries for this system, each file checked against the SHA-1 Mojang publishes. Nothing is stored in
the repository; the tests then find the game through `RUSTCRAFT_MC_DIR`.

    python tools/ci/fetch_game.py <game dir> [version]
"""
import hashlib, http.client, json, os, platform, sys, time, urllib.request
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import game_version  # noqa: E402

MANIFEST = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
OS = {"Windows": "windows", "Linux": "linux", "Darwin": "osx"}[platform.system()]


TRIES = 4


def get(url):
    """Body of `url`. A timeout, a dropped connection, a 429 or a 5xx answer is retried (1 s, 2 s, 4 s
    apart); any other HTTP error (404...) is final. The SHA-1 check is the caller's: never retried."""
    for attempt in range(TRIES):
        try:
            with urllib.request.urlopen(url, timeout=120) as r:
                return r.read()
        except (OSError, http.client.HTTPException) as e:
            code = getattr(e, "code", None)
            if attempt == TRIES - 1 or (code is not None and code < 500 and code != 429):
                raise
            time.sleep(2 ** attempt)


def save(url, sha1, path):
    if os.path.exists(path) and hashlib.sha1(open(path, "rb").read()).hexdigest() == sha1:
        return
    data = get(url)
    if hashlib.sha1(data).hexdigest() != sha1:
        raise SystemExit(f"bad SHA-1 for {url}")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)


def allowed(rules):
    ok = not rules
    for r in rules or []:
        if r.get("os", {}).get("name") in (None, OS):
            ok = r["action"] == "allow"
    return ok


def library_jobs(meta, root):
    """(url, sha1, path) of each library file for this system. Old manifests (1.12.x) keep the native
    jars under `natives` + `downloads.classifiers`, which this script does not fetch: refuse them
    rather than report a success without those jars."""
    jobs = []
    for lib in meta["libraries"]:
        if not allowed(lib.get("rules")):
            continue
        if OS in lib.get("natives", {}):
            raise SystemExit(f"{lib['name']}: native jars declared as classifiers are not supported")
        art = lib.get("downloads", {}).get("artifact")
        if art:
            jobs.append((art["url"], art["sha1"], os.path.join(root, "libraries", art["path"])))
    return jobs


def main():
    root, version = sys.argv[1], (sys.argv[2] if len(sys.argv) > 2 else game_version.VERSION)
    entry = next(v for v in json.loads(get(MANIFEST))["versions"] if v["id"] == version)
    meta_bytes = get(entry["url"])
    if hashlib.sha1(meta_bytes).hexdigest() != entry["sha1"]:
        raise SystemExit("bad SHA-1 for the version file")
    vdir = os.path.join(root, "versions", version)
    os.makedirs(vdir, exist_ok=True)
    with open(os.path.join(vdir, f"{version}.json"), "wb") as f:
        f.write(meta_bytes)
    meta = json.loads(meta_bytes)
    client = meta["downloads"]["client"]
    jobs = [(client["url"], client["sha1"], os.path.join(vdir, f"{version}.jar"))]
    jobs += library_jobs(meta, root)
    with ThreadPoolExecutor(8) as pool:
        list(pool.map(lambda j: save(*j), jobs))
    print(f"{version}: client jar and {len(jobs) - 1} libraries in {root}; Java {meta['javaVersion']['majorVersion']}")


if __name__ == "__main__":
    main()
