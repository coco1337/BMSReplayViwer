"""Deterministic synthetic chart and replay. No real player or chart data."""
from pathlib import Path
import base64, gzip, hashlib, json, struct, random
root = Path(__file__).resolve().parents[1]
fixtures = root / "fixtures"
fixtures.mkdir(exist_ok=True)
rng = random.Random(314159)
bpm = 160
channels = ["11","12","13","14","15","18","19","16"]
pattern = [2,0,6,5,1,3,4,7] # destination lane -> original lane
records = []
notes = []
# measure 0 is deliberately empty; synthetic 1-12 use chords, stairs and trills.
for bar in range(1, 13):
    grids = [["00"] * 16 for _ in channels]
    for step in range(16):
        a = (bar + step) % 7
        active = [a]
        if bar % 3 == 0 and step % 4 == 0:
            active += [(a+3)%7]
        if bar % 4 == 0 and step % 4 == 0:
            active += [7]
        for lane in active:
            grids[lane][step] = "01"
            notes.append([round((bar+step/16)*240000/bpm,3),pattern.index(lane)])
    for lane,grid in enumerate(grids):
        if any(v!="00" for v in grid):
            records.append(f"#{bar:03}{channels[lane]}:{''.join(grid)}")
chart = ("#PLAYER 1\n#TITLE Synthetic Timing Demo\n#ARTIST Original test fixture\n#BPM 160\n#PLAYLEVEL 8\n#RANK 3\n#TOTAL 300\n"
         + "\n".join(records) + "\n").encode()
notes.sort()
events=[]
for i,(t,lane) in enumerate(notes):
    if i % 41 == 20: # a few deliberately missed notes
        continue
    delta=rng.randint(-24,28) + (lane-3)*2
    down=round(t+delta,3)
    key=lane+1
    events.extend([[down,key],[down+42,-key]])
# two intentionally extraneous inputs in the empty measure
events += [[420,2],[464,-2],[820,4],[860,-4]]
events.sort(key=lambda e:e[0])
raw = b"".join(struct.pack("<bq", k, round(t*1000)) for t,k in events)
meta = {"player":"synthetic-demo","sha256":hashlib.sha256(chart).hexdigest(),"gauge":4,
        "laneShufflePattern":[pattern],"randomoption":2,"randomoptionseed":0,
        "config":{"hispeed":3.0,"duration":300}}
replay = dict(meta, keyinput=base64.urlsafe_b64encode(gzip.compress(raw,mtime=0)).decode().rstrip("="))
(fixtures/"synthetic.bms").write_bytes(chart)
(fixtures/"synthetic.brd").write_bytes(gzip.compress(json.dumps(replay,separators=(",",":")).encode(),mtime=0))
sample = {"title":"Synthetic Timing Demo","artist":"Original test fixture","bpm":bpm,"notes":notes,"events":events,
          "measures":[i*240000/bpm for i in range(14)],"meta":meta,
          "chartName":"synthetic.bms","replayName":"synthetic.brd"}
(fixtures/"synthetic.json").write_text(json.dumps(sample,separators=(",",":"))+"\n",encoding="utf-8")
print(f"Fixture: {len(notes)} notes, {sum(k>0 for _,k in events)} down events, SHA-256 {meta['sha256']}")
