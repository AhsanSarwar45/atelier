"""Discrete-event simulation of an orchestrator, its workers, a direct chat and
their watchers, under the current watcher rules and under the proposed ones.

One-time design aid for docs/designs/watchers-and-topics.md. Calibrated on the
corsetta project's live data (2026-12-02/03); every assumption that is not a
measurement is marked ASSUMED.

    python3 watchers_sim.py              # 300 seeds, both designs, summary
    python3 watchers_sim.py --json       # same, as JSON
    python3 watchers_sim.py --series 7   # messages into the main chat per 10 min
    python3 watchers_sim.py --trace 7 --from 60 --to 110
    python3 watchers_sim.py --scenario NAME   (slow-guard, pileup, urgent, direct)
"""

import argparse, heapq, json, math, random, statistics

P = dict(
    hours=8,
    workers=3,
    # measured: corsetta main chat, 25.8 h: 2.1 human messages per hour
    human_main_per_h=2.1,
    # ASSUMED: a human working in one plain chat that has its own guard
    human_direct_per_h=1.5,
    # measured: 6.1 worker reports/h from 2 live workers -> ~3 reports/h each.
    # Segment (work until the worker stops) median 14 min reproduces that
    # rate per worker (8.5/h for 3 workers); the spread is ASSUMED.
    seg_median_s=840, seg_sigma=0.7,
    # ASSUMED: a run the worker waits on (benchmark, GPU lock)
    run_median_s=420, run_sigma=0.6,
    # measured: 22% of reports got a "nothing new / still waiting" reply.
    p_wait=0.24,
    p_question=0.14,
    # measured: 211 entries in 46 h across the tree; ~0.6 per substantive stop
    p_attempt=0.6,
    # measured: 16 of 65 kept and 1 of 34 discarded lack an explanation
    p_missing_reason=0.15,
    # ASSUMED: a substantive result that is wrong (patch not applied, same
    # build compared, wrong baseline). corsetta had 2 real of 4 concerns in
    # ~7 verification runs.
    p_flaw=0.12,
    # ASSUMED recall of a guard on a flaw it can see; false-positive rate per
    # run chosen so precision is ~50%, as measured (2 real of 4).
    guard_recall=0.7, guard_fp=0.07,
    # ASSUMED: a guard that already missed a flaw, reading the same evidence
    # again, mostly misses it again. 0.7 here would make every look
    # independent, which rewards a design that simply looks more often.
    guard_recall_again=0.25,
    # measured verification runs: median 11 s, max 39 s (persistent side
    # chat). ASSUMED stateless runs read more cold context: median 20 s.
    guard_dur_cur_s=11, guard_dur_new_s=20, guard_dur_sigma=0.7,
    # measured: verification $0.69/run (140k-char prompt), scribe $0.21/run.
    # ASSUMED: stateless runs with a focused excerpt (~50k chars) cost ~45%.
    cost_guard_cur=0.69, cost_guard_new=0.31,
    cost_scribe_cur=0.21, cost_scribe_new=0.12,
    # measured main reply latency: median 5 s, p90 44 s overall
    main_nonews_s=4, main_news_s=25, main_human_s=70, main_note_s=30,
    main_sigma=0.8,
    # proposed report gate
    gate_timeout_s=180,
    # current triggers as deployed in corsetta (old defaults kept by the
    # migration): verification turn-end + worker-report, cooldown 120;
    # scribe turn-end + worker-report + toolCalls 30, interval 600, cd 300.
    cooldown_guard=120, cooldown_scribe=300, scribe_interval=600,
    # ~1 tool call per 20 s while working -> toolCalls 30 every ~10 min
    tool_call_every_s=20,
    p_urgent=0.004,
    # ASSUMED: the orchestrator sees through half the false concerns itself
    p_main_dismiss=0.5,
    # proposed: guards also read quiet stops (no report is sent for them)
    quiet_guard=1,
)


def ln(rng, median, sigma):
    return median * math.exp(sigma * rng.gauss(0, 1))


class Sim:
    def __init__(self, design, seed, p=P, trace=False, scenario=None):
        self.d, self.p, self.rng = design, dict(p), random.Random(seed)
        self.t, self.q, self.n = 0.0, [], 0
        self.trace_on, self.log = trace, []
        self.scenario = scenario
        self.main = dict(busy=False, queue=[], tray=[])
        self.direct = dict(busy=False, tray=[], last_guard=-1e9)
        self.ws = [dict(id=i, name="W%d" % (i + 1), state="idle", flaw=None,
                        last_guard=-1e9, last_scribe=-1e9, calls=0,
                        pending=None, entry=None) for i in range(p["workers"])]
        self.guard_free_at = 0.0       # current design: one side chat, a lock
        self.flaws = []
        self.m = dict(main_msgs=0, main_turns=0, main_msgs_watcher=0,
                      main_turns_watcher=0, main_nonews=0, worker_wakes=0,
                      direct_unasked=0, guard_runs=0, scribe_runs=0, cost=0.0,
                      gate_delay=[], fp_handled=0, dup_handling=0,
                      urgent=0, asks=0, asks_answered=0, wake_reports=0,
                      check_min=0.0)
        self.main_watcher_times = []
        self.main_arrivals = []

    # ---- plumbing -------------------------------------------------------
    def at(self, dt, ev, **kw):
        self.n += 1
        heapq.heappush(self.q, (self.t + dt, self.n, ev, kw))

    def say(self, who, text):
        if self.trace_on:
            self.log.append("%7.1f min  %-10s %s" % (self.t / 60, who, text))

    def run(self):
        p = self.p
        end = p["hours"] * 3600
        for w in self.ws:
            self.start_segment(w, "work", first=True)
        self.at(self.rng.expovariate(p["human_main_per_h"] / 3600), "human_main")
        self.at(self.rng.expovariate(p["human_direct_per_h"] / 3600), "human_direct")
        if self.d == "current":
            self.at(p["scribe_interval"], "scribe_tick")
        else:
            self.at(p["scribe_interval"], "scribe_batch")
        if self.scenario:
            self.scenario.setup(self)
        while self.q:
            t, _, kind, kw = heapq.heappop(self.q)
            if t > end:
                break
            self.t = t
            getattr(self, "on_" + kind)(**kw)
        return self

    # ---- workers --------------------------------------------------------
    def start_segment(self, w, kind, first=False, dur=None):
        w["state"] = "working"
        if dur is None:
            dur = ln(self.rng, self.p["seg_median_s"] * (0.35 if kind in ("fix", "answer", "check") else 1), self.p["seg_sigma"])
            if first:
                dur *= self.rng.random()
        w["seg"] = kind
        if kind == "check":
            self.m["check_min"] += dur / 60
        self.at(dur, "seg_end", w=w["id"], kind=kind)
        if self.d == "current" and kind == "work":
            # toolCalls 30 trigger for the scribe while it works
            self.at(self.p["tool_call_every_s"] * 30, "scribe_calls", w=w["id"])

    def on_seg_end(self, w, kind):
        w = self.ws[w]
        if w["state"] != "working" or w["seg"] != kind:
            return
        rng, p = self.rng, self.p
        if kind == "answer":           # answered the scribe's question
            w["state"] = "idle_main" if w.get("was") == "idle_main" else w.get("was", "idle_main")
            self.say(w["name"], "answers the Scribe; ledger entry gets its explanation")
            self.m["asks_answered"] += 1
            if self.d == "current":
                self.report(w, news=False, why="answered the Scribe")
                self.m["wake_reports"] += 1
            return
        if kind == "work" and rng.random() < p["p_wait"]:
            w["state"] = "waiting_run"
            self.say(w["name"], "stops to wait on a run")
            self.at(ln(rng, p["run_median_s"], p["run_sigma"]), "run_done", w=w["id"])
            if self.d == "current":
                self.report(w, news=False, why="waiting on a run")
            elif p["quiet_guard"]:
                # the guard still looks; only what it may send is limited
                self.m["guard_runs"] += 1
                self.m["cost"] += p["cost_guard_new"]
                self.at(self.guard_duration(), "quiet_guard_done", w=w["id"])
            return
        w["state"] = "idle_main"
        question = kind == "work" and rng.random() < p["p_question"]
        flaw = None
        if kind in ("work", "fix") and not question and rng.random() < p["p_flaw"]:
            flaw = dict(id=len(self.flaws), w=w["id"], t=self.t, status="open",
                        acted=None, caught=None, how=None)
            self.flaws.append(flaw)
            if self.scenario and hasattr(self.scenario, "flaw"):
                self.scenario.flaw(self, flaw)
        if kind in ("fix", "check") and w["flaw"] is not None:
            f = self.flaws[w["flaw"]]
            if kind == "fix" and f["status"] in ("open", "flagged"):
                f["status"] = "fixed"
            w["flaw"] = None
        if flaw:
            w["flaw"] = flaw["id"]
        if kind == "work" and not question and rng.random() < p["p_attempt"]:
            w["entry"] = dict(missing=rng.random() < p["p_missing_reason"], asked=False)
        what = "question" if question else ("result (FLAWED)" if flaw else "result")
        self.say(w["name"], "stops with a %s" % what)
        self.report(w, news=True, why=what)

    def on_run_done(self, w):
        w = self.ws[w]
        if w["state"] == "waiting_run":
            self.say(w["name"], "run finished; resumes")
            self.start_segment(w, "work")

    # ---- reports --------------------------------------------------------
    def report(self, w, news, why):
        if self.d == "current":
            # report goes at once; the stop also fires turn-end and
            # worker-report for verification (one run, cooldown) and scribe
            self.to_main(dict(kind="report", w=w["id"], news=news, flaw=w["flaw"],
                              notes=[], why=why))
            self.guard_trigger_current(("w", w["id"]))
            self.scribe_trigger_current(w)
        else:
            if not news:
                return
            # report gate: guards covering the worker run now, in parallel
            rid = self.n
            w["pending"] = dict(rid=rid, start=self.t, notes=[], left=1, sent=False,
                                flaw=w["flaw"], why=why)
            self.m["guard_runs"] += 1
            self.m["cost"] += self.p["cost_guard_new"]
            dur = self.guard_duration()
            self.at(dur, "gate_guard_done", w=w["id"], rid=rid)
            self.at(self.p["gate_timeout_s"], "gate_timeout", w=w["id"], rid=rid)
            self.say("gate", "holds %s's report; guard checks it" % w["name"])

    def guard_duration(self):
        if self.scenario and hasattr(self.scenario, "guard_duration"):
            return self.scenario.guard_duration(self)
        key = "guard_dur_cur_s" if self.d == "current" else "guard_dur_new_s"
        return ln(self.rng, self.p[key], self.p["guard_dur_sigma"])

    def judge(self, flaw_id):
        """A guard's verdict on what it reads: a real concern, a false one, or nothing."""
        rng = self.rng
        if flaw_id is not None:
            f = self.flaws[flaw_id]
            if f["status"] == "open":
                looks = f.setdefault("looks", 0)
                f["looks"] = looks + 1
                r = self.p["guard_recall"] if looks == 0 else self.p["guard_recall_again"]
                if rng.random() < r:
                    return ("real", flaw_id)
        if rng.random() < self.p["guard_fp"]:
            return ("false", None)
        return None

    def on_gate_guard_done(self, w, rid):
        w = self.ws[w]
        g = w["pending"]
        if not g or g["rid"] != rid:
            return
        v = self.judge(g["flaw"])
        if v and self.rng.random() < self.p["p_urgent"]:
            self.m["urgent"] += 1
        if v:
            if v[0] == "real":
                self.flaws[v[1]]["status"] = "flagged"
            g["notes"].append(v)
        if g["sent"]:
            if v:   # late concern: follows the report as its own message
                self.say("guard", "late concern on %s's report -> main" % w["name"])
                self.to_main(dict(kind="late_concern", w=w["id"], notes=[v], flaw=v[1]), watcher=True)
            w["pending"] = None
            return
        self.release(w)

    def on_quiet_guard_done(self, w):
        w = self.ws[w]
        v = self.judge(w["flaw"])
        if not v:
            return
        if v[0] == "real":
            f = self.flaws[v[1]]
            f["status"] = "flagged"
            if f["acted"] is not None:
                # a result the orchestrator already built on is wrong: this
                # cannot wait for the next report
                self.say("guard", "%s: an acted-on result is wrong -> main now" % w["name"])
                self.to_main(dict(kind="late_concern", w=w["id"], notes=[v], flaw=v[1]), watcher=True)
                return
        self.main["tray"].append(v)
        self.say("guard", "%s: note -> main's tray" % w["name"])

    def on_gate_timeout(self, w, rid):
        w = self.ws[w]
        g = w["pending"]
        if g and g["rid"] == rid and not g["sent"]:
            self.say("gate", "timeout: %s's report goes, check still running" % w["name"])
            self.release(w, keep=True)

    def release(self, w, keep=False):
        g = w["pending"]
        g["sent"] = True
        self.m["gate_delay"].append(self.t - g["start"])
        notes = g["notes"]
        self.say("gate", "%s's report -> main%s" % (w["name"], " with %d concern(s)" % len(notes) if notes else ""))
        self.to_main(dict(kind="report", w=w["id"], news=True, flaw=g["flaw"], notes=notes, why=g["why"]))
        if not keep:
            w["pending"] = None

    # ---- current design watchers ---------------------------------------
    def guard_trigger_current(self, who):
        if who == "main":
            last = self.main.get("last_guard", -1e9)
        elif who == "direct":
            last = self.direct["last_guard"]
        else:
            last = self.ws[who[1]]["last_guard"]
        start = max(self.t, last + self.p["cooldown_guard"], self.guard_free_at)
        if who == "main":
            if self.main.get("guard_pending"):
                return
            self.main["guard_pending"] = True
            self.main["last_guard"] = start
        elif who == "direct":
            if self.direct.get("guard_pending"):
                return
            self.direct["guard_pending"] = True
            self.direct["last_guard"] = start
        else:
            w = self.ws[who[1]]
            if w.get("guard_pending"):
                return
            w["guard_pending"] = True
            w["last_guard"] = start
        dur = self.guard_duration()
        self.guard_free_at = start + dur       # one side chat: runs queue
        self.at(start - self.t + dur, "cur_guard_done", who=who)

    def on_cur_guard_done(self, who):
        self.m["guard_runs"] += 1
        self.m["cost"] += self.p["cost_guard_cur"]
        if who == "main":
            self.main["guard_pending"] = False
            v = self.judge(None)
            if v:
                self.say("guard", "concern about the main chat -> main")
                self.to_main(dict(kind="note_self", notes=[v], flaw=None), watcher=True)
            return
        if who == "direct":
            self.direct["guard_pending"] = False
            v = self.judge(None)
            if v:
                self.say("guard", "concern -> direct chat (starts a turn if idle)")
                self.direct_note(v)
            return
        w = self.ws[who[1]]
        w["guard_pending"] = False
        v = self.judge(w["flaw"])
        if not v:
            return
        if v[0] == "real":
            self.flaws[v[1]]["status"] = "flagged"
        self.say("guard", "concern on %s -> %s and a copy -> main" % (w["name"], w["name"]))
        # the note goes to the worker (TurnEnd: starts a turn if idle) ...
        if w["state"] in ("idle_main",):
            self.m["worker_wakes"] += 1
            w["flaw_note"] = v
            self.start_segment(w, "fix" if v[0] == "real" else "check")
        # ... and a copy goes to the orchestrator
        self.to_main(dict(kind="copy", w=w["id"], notes=[v], flaw=v[1]), watcher=True)

    def scribe_trigger_current(self, w):
        last = w["last_scribe"]
        if w.get("scribe_pending"):
            return
        start = max(self.t, last + self.p["cooldown_scribe"])
        w["scribe_pending"] = True
        w["last_scribe"] = start
        self.at(start - self.t + ln(self.rng, 6, 0.8), "cur_scribe_done", w=w["id"])

    def on_scribe_calls(self, w):
        w = self.ws[w]
        if w["state"] == "working":
            self.scribe_trigger_current(w)

    def on_scribe_tick(self):
        for w in self.ws:
            if w["state"] == "working":
                self.scribe_trigger_current(w)
        self.at(self.p["scribe_interval"], "scribe_tick")

    def on_cur_scribe_done(self, w):
        w = self.ws[w]
        w["scribe_pending"] = False
        self.m["scribe_runs"] += 1
        self.m["cost"] += self.p["cost_scribe_cur"]
        e = w["entry"]
        if e and e["missing"] and not e["asked"]:
            e["asked"] = True
            self.m["asks"] += 1
            self.say("scribe", "asks %s why; copy -> main" % w["name"])
            if w["state"] == "idle_main":
                self.m["worker_wakes"] += 1
                w["was"] = "idle_main"
                self.start_segment(w, "answer")
            else:
                self.ask_later(w)
            self.to_main(dict(kind="ask_copy", w=w["id"], notes=[], flaw=None), watcher=True)

    def ask_later(self, w):
        w["owe_answer"] = True

    # ---- new design scribe ---------------------------------------------
    def on_scribe_batch(self):
        # one stateless run over every chat that did something new
        active = [w for w in self.ws if w["state"] != "idle_main" or w["entry"]]
        if active:
            self.m["scribe_runs"] += 1
            self.m["cost"] += self.p["cost_scribe_new"]
        for w in self.ws:
            e = w["entry"]
            if e and e["missing"] and not e["asked"]:
                e["asked"] = True
                self.m["asks"] += 1
                # to the chat that ran the attempt only; the one allowed wake
                self.say("scribe", "asks %s why (no copy to main)" % w["name"])
                if w["state"] == "idle_main":
                    self.m["worker_wakes"] += 1
                    w["was"] = "idle_main"
                    self.start_segment(w, "answer")
                else:
                    w["owe_answer"] = True   # rides its next message
                    self.m["asks_answered"] += 1
        self.at(self.p["scribe_interval"], "scribe_batch")

    # ---- the main chat --------------------------------------------------
    def to_main(self, msg, watcher=False):
        msg["t"] = self.t
        msg["watcher"] = watcher
        self.m["main_msgs"] += 1
        self.main_arrivals.append((self.t, watcher))
        if watcher:
            self.m["main_msgs_watcher"] += 1
            self.main_watcher_times.append(self.t)
        if self.d == "new" and msg["kind"] == "report" and self.main["tray"]:
            msg["notes"] = msg["notes"] + self.main["tray"]
            self.main["tray"] = []
        self.main["queue"].append(msg)
        if not self.main["busy"]:
            self.start_main_turn()

    def start_main_turn(self):
        batch, self.main["queue"] = self.main["queue"], []
        self.main["busy"] = True
        self.m["main_turns"] += 1
        if all(m["watcher"] for m in batch):
            self.m["main_turns_watcher"] += 1
        p, rng = self.p, self.rng
        durs = []
        for m in batch:
            if m["kind"] == "human":
                durs.append(ln(rng, p["main_human_s"], p["main_sigma"]))
            elif m["kind"] == "report" and not m["news"] and not m["notes"]:
                durs.append(ln(rng, p["main_nonews_s"], p["main_sigma"]))
            elif m["kind"] == "report":
                durs.append(ln(rng, p["main_news_s"], p["main_sigma"]) + (p["main_note_s"] if m["notes"] else 0))
            else:
                durs.append(ln(rng, p["main_note_s"], p["main_sigma"]))
        durs.sort(reverse=True)
        dur = durs[0] + 0.4 * sum(durs[1:])
        self.say("main", "turn on %s" % ", ".join(self.describe(m) for m in batch))
        self.at(dur, "main_turn_end", batch=batch)

    def describe(self, m):
        k = m["kind"]
        if k == "report":
            return "%s report%s%s" % (self.ws[m["w"]]["name"], "" if m["news"] else " (no news)",
                                       " + concern" if m["notes"] else "")
        return k + ("(%s)" % self.ws[m["w"]]["name"] if "w" in m and m.get("w") is not None else "")

    def on_main_turn_end(self, batch):
        self.main["busy"] = False
        # the chat reads the whole batch at once: a concern that arrived
        # with the report it is about counts before the report is acted on
        for m in sorted(batch, key=lambda m: m["kind"] == "report"):
            self.handle(m)
        if self.d == "current":
            self.guard_trigger_current("main")
        elif any(m["kind"] == "human" for m in batch) and \
                self.t - self.main.get("last_guard", -1e9) >= self.p["cooldown_guard"]:
            # the main chat's own guard: runs on turns that answered the
            # human; its note waits in the tray for the next message in
            self.main["last_guard"] = self.t
            self.m["guard_runs"] += 1
            self.m["cost"] += self.p["cost_guard_new"]
            v = self.judge(None)
            if v:
                self.main["tray"].append(v)
                self.say("guard", "note on the main chat -> its tray (no turn)")
        if self.main["queue"]:
            self.start_main_turn()

    def handle(self, m):
        k = m["kind"]
        if k in ("human", "ask_copy", "note_self"):
            if k == "note_self":
                self.m["fp_handled"] += 1
            return
        w = self.ws[m["w"]]
        if k == "report" and not m["news"]:
            self.m["main_nonews"] += 1
            return
        notes = m.get("notes", [])
        real = [n for n in notes if n[0] == "real"]
        if k == "report":
            if real:
                f = self.flaws[real[0][1]]
                if f["caught"] is None:
                    f["caught"] = self.t
                    f["how"] = "after acting" if f["acted"] is not None else "before acting"
                self.direct_worker(w, "fix", f["id"])
                return
            if notes:
                self.m["fp_handled"] += 1
                if self.rng.random() < self.p["p_main_dismiss"]:
                    self.direct_worker(w, "work", None)
                else:
                    self.direct_worker(w, "check", None)
                return
            if m["flaw"] is not None:
                f = self.flaws[m["flaw"]]
                if f["status"] in ("open", "flagged") and f["acted"] is None and f["caught"] is None:
                    f["acted"] = self.t
            self.direct_worker(w, "work", None)
            return
        # copies and late concerns
        if not real:
            self.m["fp_handled"] += 1
            if w["state"] == "working" and w.get("seg") == "check":
                self.m["dup_handling"] += 1
            elif self.rng.random() >= self.p["p_main_dismiss"]:
                self.direct_worker(w, "check", None, interrupt=True)
            return
        f = self.flaws[real[0][1]]
        if f["caught"] is None:
            if f["acted"] is None:
                f["caught"], f["how"] = self.t, "before acting"
            else:
                f["caught"], f["how"] = self.t, "after acting"
        if w["state"] == "working" and w.get("seg") == "fix":
            self.m["dup_handling"] += 1   # worker already fixing it after its own note
            return
        self.direct_worker(w, "fix", f["id"], interrupt=True)

    def direct_worker(self, w, kind, flaw_id, interrupt=False):
        if w["state"] == "working" and not interrupt:
            return
        if w["state"] == "waiting_run" and not interrupt:
            return
        if flaw_id is not None:
            w["flaw"] = flaw_id
        if w.get("owe_answer"):
            w["owe_answer"] = False
            if self.d == "current":
                self.m["asks_answered"] += 1
        self.start_segment(w, kind)

    # ---- humans ---------------------------------------------------------
    def on_human_main(self):
        self.to_main(dict(kind="human", notes=[], flaw=None))
        self.at(self.rng.expovariate(self.p["human_main_per_h"] / 3600), "human_main")

    def on_human_direct(self):
        d = self.direct
        if not d["busy"]:
            if self.d == "new" and d["tray"]:
                self.say("direct", "human message; %d tray note(s) ride along" % len(d["tray"]))
                d["tray"] = []
            self.start_direct(asked=True)
        self.at(self.rng.expovariate(self.p["human_direct_per_h"] / 3600), "human_direct")

    def start_direct(self, asked):
        self.direct["busy"] = True
        if not asked:
            self.m["direct_unasked"] += 1
        self.at(ln(self.rng, 150 if asked else 60, 0.7), "direct_end")

    def on_direct_end(self):
        self.direct["busy"] = False
        if self.d == "current":
            self.guard_trigger_current("direct")
        else:
            d = self.direct
            if self.t - d["last_guard"] >= self.p["cooldown_guard"]:
                d["last_guard"] = self.t
                self.m["guard_runs"] += 1
                self.m["cost"] += self.p["cost_guard_new"]
                v = self.judge(None)
                if v:
                    d["tray"].append(v)
                    self.say("guard", "note shown in the direct chat's tray (no turn)")

    def direct_note(self, v):
        if not self.direct["busy"]:
            self.start_direct(asked=False)

    # ---- results --------------------------------------------------------
    def results(self):
        h = self.p["hours"]
        m = self.m
        fl = self.flaws
        caught_before = sum(1 for f in fl if f["how"] == "before acting")
        caught_after = sum(1 for f in fl if f["how"] == "after acting")
        missed_acted = sum(1 for f in fl if f["caught"] is None and f["acted"] is not None)
        fixed_quietly = sum(1 for f in fl if f["caught"] is None and f["status"] == "fixed")
        lag = [f["caught"] - f["t"] for f in fl if f["caught"] is not None]
        acted_lag = [f["caught"] - f["acted"] for f in fl if f["how"] == "after acting"]
        ts = sorted(self.main_watcher_times)
        burst = 0
        j = 0
        for i, t in enumerate(ts):
            while ts[j] < t - 600:
                j += 1
            burst = max(burst, i - j + 1)
        return dict(
            main_msgs_h=m["main_msgs"] / h,
            main_turns_h=m["main_turns"] / h,
            watcher_msgs_main_h=m["main_msgs_watcher"] / h,
            watcher_only_turns_h=m["main_turns_watcher"] / h,
            nonews_h=m["main_nonews"] / h,
            worker_wakes_h=m["worker_wakes"] / h,
            direct_unasked_h=m["direct_unasked"] / h,
            watcher_runs_h=(m["guard_runs"] + m["scribe_runs"]) / h,
            cost_h=m["cost"] / h,
            flaws=len(fl), caught_before=caught_before, caught_after=caught_after,
            missed_acted=missed_acted,
            acted_lag_s=statistics.mean(acted_lag) if acted_lag else 0.0,
            wasted_min_8h=sum(acted_lag) / 60 * 8 / h,
            false_check_min_8h=m["check_min"] * 8 / h,
            # minutes of work built on a wrong result: until it was caught,
            # or until the end of the run when it never was
            wrong_build_min_8h=sum((f["caught"] if f["caught"] is not None else h * 3600) - f["acted"]
                                   for f in fl if f["acted"] is not None) / 60 * 8 / h,
            catch_lag_s=statistics.median(lag) if lag else 0.0,
            false_handled_h=m["fp_handled"] / h,
            dup_h=m["dup_handling"] / h,
            gate_median_s=statistics.median(m["gate_delay"]) if m["gate_delay"] else 0.0,
            gate_p95_s=(sorted(m["gate_delay"])[int(0.95 * len(m["gate_delay"]))] if m["gate_delay"] else 0.0),
            burst10=burst,
            asks=m["asks"], wake_reports=m["wake_reports"],
        )


# ---- scenarios -------------------------------------------------------------
class SlowGuard:
    """Every guard run takes 4-6 minutes (a model outage, a huge diff)."""
    name = "slow-guard"
    def setup(self, s): pass
    def guard_duration(self, s): return s.rng.uniform(240, 360)

class Pileup:
    """All three workers stop within 20 s at minute 30; W2's result is flawed."""
    name = "pileup"
    def setup(self, s):
        s.q = [e for e in s.q if e[2] != "seg_end"]
        heapq.heapify(s.q)
        for w, dt in zip(s.ws, (1800, 1808, 1815)):
            w["seg"] = "work"
            s.n += 1
            heapq.heappush(s.q, (dt, s.n, "seg_end", dict(w=w["id"], kind="work")))
        s.p["p_wait"] = 0.0
        s.p["p_question"] = 0.0
    def flaw(self, s, f):
        pass

class Direct:
    """A human works in one plain chat with a guard; no workers matter."""
    name = "direct"
    def setup(self, s):
        s.p["human_direct_per_h"] = 4
        s.p["guard_fp"] = 0.15


SCENARIOS = {c.name: c for c in (SlowGuard, Pileup, Direct)}


def summary(seeds):
    keys = None
    out = {}
    for design in ("current", "new"):
        rs = [Sim(design, s).run().results() for s in range(seeds)]
        keys = list(rs[0].keys())
        out[design] = {k: statistics.mean(r[k] for r in rs) for k in keys}
        out[design]["burst10_max"] = max(r["burst10"] for r in rs)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--seeds", type=int, default=300)
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--set", action="append", default=[], help="KEY=VALUE override")
    ap.add_argument("--series", type=int)
    ap.add_argument("--trace", type=int)
    ap.add_argument("--scenario")
    ap.add_argument("--from", dest="frm", type=float, default=0)
    ap.add_argument("--to", type=float, default=1e9)
    a = ap.parse_args()
    for kv in a.set:
        k, v = kv.split("=")
        P[k] = type(P[k])(float(v)) if isinstance(P[k], float) else int(v)
    if a.trace is not None or a.scenario:
        for design in ("current", "new"):
            sc = SCENARIOS[a.scenario]() if a.scenario else None
            s = Sim(design, a.trace or 1, trace=True, scenario=sc).run()
            print("=== %s ===" % design)
            for line in s.log:
                t = float(line.split()[0])
                if a.frm <= t <= a.to:
                    print(line)
            r = s.results()
            print("  -> main turns/h %.1f, watcher msgs to main/h %.1f, flaws %d: before %d after %d missed %d, gate median %.0fs"
                  % (r["main_turns_h"], r["watcher_msgs_main_h"], r["flaws"], r["caught_before"],
                     r["caught_after"], r["missed_acted"], r["gate_median_s"]))
        return
    if a.series is not None:
        res = {}
        for design in ("current", "new"):
            s = Sim(design, a.series).run()
            b = [0] * (P["hours"] * 6)
            for t, _ in s.main_arrivals:
                b[min(int(t // 600), len(b) - 1)] += 1
            res[design] = b
        print(json.dumps(res))
        return
    out = summary(a.seeds)
    if a.json:
        print(json.dumps(out, indent=1))
        return
    print("%-24s %10s %10s" % ("metric (per hour unless noted)", "current", "new"))
    for k in out["current"]:
        print("%-24s %10.2f %10.2f" % (k, out["current"][k], out["new"][k]))


if __name__ == "__main__":
    main()
