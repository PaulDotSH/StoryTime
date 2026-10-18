"""Fill a dev database with demo stories through the API.

Usage (backend running, from the repo root):
    python scripts/seed_demo.py --admin <admin-username> --admin-password <password>

The admin account confirms the demo users. Rounds are fast-forwarded with psql
(DATABASE_URL from .env) and closed by the backend's worker, so run the backend with
RUN_WORKER=true. Every demo account uses the password "correct horse battery".
"""

import argparse
import http.cookiejar
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request

PASSWORD = "correct horse battery"

USERS = ["marisol", "quill_and_ash", "tomas_v", "bramble", "linnea", "oakmoss", "harrow", "pell"]

# (place, author, title, opening, [rounds of (author, text, is_final)])
STORIES = [
    ("fantasy", "marisol", "The lighthouse keeper who forgot the sea",
     "Every night Oren climbed the hundred and twelve steps, lit the lamp, and waited for ships that never came. The sea had gone out one spring and simply not returned; where the water had been there were now salt flats, white and cracked like an old plate.\n\nOn the fifth night of the drought, the lamp lit itself, and the light pointed inland.",
     [[("quill_and_ash", "He followed it the next morning with a lantern he did not need, because walking toward a light in daylight felt foolish without one. The beam ran over the dunes and across the old coast road, steady as a pointing finger, and stopped at the door of the Merrow sisters' bakery.", False),
       ("harrow", "He did not follow it. He sat on the top step until dawn, watching the beam lie across the fields like a fallen ladder.", False)],
      [("tomas_v", "The younger sister, Pell, opened before he knocked. \"It came here last night as well,\" she said, flour to the elbow. \"Through the window, straight into the oven. The bread came out tasting of brine.\"", False)],
      [("bramble", "Behind her, every loaf on the cooling racks had split along the top in the same shape: a curving line with a hook at the end. Oren knew it at once. It was the outline of the bay, the way it had looked on the charts before the water left.", False)],
      [("linnea", "\"The sea isn't gone,\" Pell said quietly, turning a loaf over in her hands. \"It's hiding. And I think it wants you to find where.\"", False),
       ("oakmoss", "Oren took the nearest loaf without paying and walked back to the lighthouse, where he unrolled the oldest chart he owned and laid the bread across it.", False),
       ("harrow", "That night the lamp did not light at all. In the morning the tide was back, lapping at the foot of the steps as if it had never left, and the bakery was gone.", True)]]),
    ("fantasy", "quill_and_ash", "A dragon applies for a library card",
     "The form asked for a permanent address. Vessendra considered the mountain, the cave, the three hundred years of hoard beneath her belly, and wrote: \"Yes.\"",
     [[("marisol", "The librarian, a small man named Edwin who had survived two floods and a fire, read the form twice and stamped it. \"Late fees are ten pence a day,\" he said. \"We do not accept gold.\"", False)],
      [("pell", "Vessendra borrowed eleven books on the first day and returned them in a wheelbarrow, slightly singed, with a note of apology in elegant claw-script.", False)],
      [("linnea", "By winter she had read the whole history section and filed a formal complaint: every account of dragons was written by people who had never met one.", True)]]),
    ("scifi", "tomas_v", "The signal that answered back",
     "For forty years the array on Kessler Ridge had listened to the sky and heard nothing but the hiss of the early universe. On the night Ada Okafor was supposed to shut it down for good, it heard her name.",
     [[("oakmoss", "Not a voice. A sequence: her employee number, her birth date, and the six-digit code she used for the coffee machine, repeated every eleven seconds from a point just past the orbit of Neptune.", False),
       ("bramble", "She checked the cables, then the logs, then her own sanity. All three were in order.", False)]]),
    ("horror", "harrow", "Salt for the river spirit",
     "Grandmother said never to cross the bridge without salt in your pocket. Ilka had forgotten, and the river had noticed.",
     []),
    ("mystery", "bramble", "The cartographer's last commission",
     "The duke wanted a map of a country that did not exist yet. He paid in advance, in a coin no one in the city could identify.",
     [[("quill_and_ash", "Mara spread the blank vellum across her table and found, to her horror, that it was not blank. Faint lines had already begun to rise through it, like a bruise surfacing.", False)],
      [("tomas_v", "By the third night the map showed a coastline, two rivers, and a city with a name she recognised: her own, misspelled the way her mother used to write it.", False),
       ("linnea", "She burned it. The ash settled on the floor in the shape of a compass rose.", False)]]),
    ("romance", "linnea", "Second chances at the night ferry",
     "They had not spoken in nine years when the last ferry of the season broke down halfway across the strait, leaving forty strangers and exactly two former fiancés adrift until morning.",
     [[("marisol", "Noor saw him first, at the coffee counter, ordering the same terrible thing he always had: black, two sugars, a slice of lemon. Nobody else on earth drank it like that.", False)]]),
    ("scifi", "pell", "Inventory of a generation ship",
     "Item 4,112: one music box, brass, plays eleven notes of a song nobody aboard remembers. Item 4,113: the key to a door that does not exist on any deck plan.",
     []),
]


class Client:
    def __init__(self, base):
        self.base = base
        self.jar = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar))

    def call(self, method, path, body=None, ok=(200, 201, 204)):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self.base + path, data=data, method=method)
        if data is not None:
            req.add_header("content-type", "application/json")
        try:
            with self.opener.open(req) as res:
                raw = res.read()
                return json.loads(raw) if raw else None
        except urllib.error.HTTPError as e:
            if e.code in ok:
                return None
            raise RuntimeError(f"{method} {path} -> {e.code}: {e.read().decode()}") from None


def login_or_register(base, username):
    c = Client(base)
    try:
        c.call("POST", "/auth/login", {"login": username, "password": PASSWORD})
    except RuntimeError:
        c.call("POST", "/auth/register",
               {"username": username, "email": f"{username}@demo.storytime.local", "password": PASSWORD})
    return c


def psql(sql):
    url = None
    for line in open(".env", encoding="utf-8"):
        if line.startswith("DATABASE_URL="):
            url = line.split("=", 1)[1].strip()
    exe = os.environ.get("PSQL", r"C:\Program Files\PostgreSQL\18\bin\psql.exe")
    subprocess.run([exe, url, "-qc", sql], check=True)


def wait_for_rounds(base, story_ids, expected_parts):
    probe = Client(base)
    for _ in range(60):
        done = all(len(probe.call("GET", f"/stories/{sid}")["canon"]) >= n
                   for sid, n in zip(story_ids, expected_parts))
        if done:
            return
        time.sleep(1)
    raise RuntimeError("the worker didn't close the rounds; is RUN_WORKER=true?")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="http://127.0.0.1:5431")
    ap.add_argument("--admin", required=True)
    ap.add_argument("--admin-password", required=True)
    args = ap.parse_args()

    admin = Client(args.base)
    admin.call("POST", "/auth/login", {"login": args.admin, "password": args.admin_password})
    clients = {}
    for u in USERS:
        clients[u] = login_or_register(args.base, u)
        admin.call("PUT", f"/admin/users/{u}/role", {"role": "user"})
    print(f"{len(USERS)} demo users ready")

    stories = []
    for place, author, title, opening, rounds in STORIES:
        sid = clients[author].call("POST", "/stories", {"place": place, "title": title, "body": opening})["id"]
        stories.append((sid, rounds))
    print(f"{len(stories)} stories opened")

    max_rounds = max(len(r) for _, r in stories)
    for i in range(max_rounds):
        active = []
        for sid, rounds in stories:
            if i >= len(rounds):
                continue
            tip = Client(args.base).call("GET", f"/stories/{sid}")["canon"][-1]["id"]
            ids = []
            for author, text, final in rounds[i]:
                posted = clients[author].call("POST", f"/stories/{sid}/continue",
                                              {"body": text, "is_final": final, "expected_tip": tip})
                ids.append((posted["id"], author))
            # Everyone else votes; the first candidate gets the most upvotes.
            for rank, (cid, author) in enumerate(ids):
                for voter in USERS[: max(1, 5 - rank * 2)]:
                    if voter != author:
                        clients[voter].call("PUT", f"/snippets/{cid}/vote", {"value": 1})
            active.append((sid, i + 2))
        last = i == max_rounds - 1
        if not last:
            ids = ",".join(f"'{sid}'" for sid, _ in active)
            psql(f"UPDATE stories SET next_canon_at = now() WHERE id IN ({ids})")
            wait_for_rounds(args.base, [s for s, _ in active], [n for _, n in active])
        print(f"round {i + 1} done ({len(active)} stories)")

    # A few comments for texture.
    first = stories[0][0]
    opening_id = Client(args.base).call("GET", f"/stories/{first}")["canon"][0]["id"]
    c = clients["pell"].call("POST", f"/snippets/{opening_id}/comments",
                             {"body": "The detail about the salt flats cracked like an old plate is perfect."})
    clients["marisol"].call("POST", f"/snippets/{opening_id}/comments",
                            {"body": "Thank you! I almost cut that line.", "parent_id": c["id"]})
    clients["oakmoss"].call("POST", f"/snippets/{opening_id}/comments",
                            {"body": "Calling it now: the sea is inside the lighthouse."})
    print("done")


if __name__ == "__main__":
    sys.exit(main())
