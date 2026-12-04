"""How much should a guard remember? Four context models for watcher runs.

One-time design aid for docs/designs/watchers-and-topics.md, section 6. It
feeds the same worker activity to four ways of running a guard and measures
what memory buys and what it costs:

  shared     today: one persistent side chat per watcher, shared by the tree,
             one run at a time under a lock
  per-chat   one persistent chat per guard per watched chat, in parallel
  bare       one fresh model call per run: activity since the last check,
             open notes, and dismissed notes with their reasons
  memory     bare, plus a coverage log (what earlier runs checked and the
             facts they saw) and a thread per note (its outcome and the
             agent's reply, quoted)

Measured on corsetta where marked; everything else is ASSUMED and swept by
--sweep.

    python3 memory_sim.py                 # 300 seeds, summary table
    python3 memory_sim.py --sweep         # ranking under each assumption
    python3 memory_sim.py --set KEY=VALUE # override one parameter
"""

import argparse, math, random, statistics

DESIGNS = ("shared", "per-chat", "bare", "memory")

P = dict(
    hours=8,
    workers=3,
    # measured (watchers_sim.py): a worker stops about every 14 min
    seg_median_s=840, seg_sigma=0.7,
    # measured: the orchestrator answers the human 2.1 times an hour; its
    # guard reads those turns too
    main_turns_per_h=2.1,
    # ASSUMED: tokens of new activity per worker stop (tool calls, output);
    # corsetta's verification prompt was 140k chars (~35k tokens) including
    # side-chat framing. 18k reproduces, with the shared design, close to the
    # measured $0.69 and 11 s per run (model: $0.54, 13 s)
    activity_k=18.0, activity_sigma=0.6, main_activity_k=5.0,
    # ASSUMED, as in watchers_sim.py
    p_flaw=0.12, guard_recall=0.7, guard_recall_again=0.25, guard_fp=0.07,
    # ASSUMED: share of flaws visible only against earlier activity (same
    # build as last time, a baseline that contradicts an earlier run)
    p_hist=0.3,
    # ASSUMED: chance a bare run has the earlier fact anyway (the ledger
    # entries the stop touches carry measured values)
    hist_bare=0.3,
    # ASSUMED: chance the coverage log kept the fact a later check needs
    hist_log=0.7,
    # ASSUMED: each later stop refers back to a live claim (a result, a
    # concern) with this chance; a claim stops mattering with p_retire per stop
    p_ref=0.35, p_retire=0.4,
    # ASSUMED: a guard that reads the same claim again and does not know the
    # agent already answered its concern raises it again this often
    p_reraise=0.5, p_reraise_known=0.03,
    # ASSUMED: share of answered false concerns that are formally dismissed
    # (with a reason); the rest are answered in prose only
    p_dismiss_formal=0.3,
    # ASSUMED: the note thread keeps the agent's reply this often (the
    # outcome judge may miss a reply that is only implied)
    thread_keeps=0.9,
    # ASSUMED: judging accuracy falls as the context grows; recall is
    # multiplied by 1 - degrade at ctx_far tokens, linearly from ctx_near
    degrade=0.2, ctx_near_k=20.0, ctx_far_k=180.0,
    # Claude Code compacts near the window; ASSUMED a fact or a reply
    # survives the summary half the time
    compact_at_k=160.0, compact_to_k=25.0, compact_keeps=0.5,
    # prompt sizes, ASSUMED
    preset_k=3.0, notes_k=1.0, log_cap_k=3.0, thread_k=1.5, out_k=2.0,
    log_out_k=0.2,
    # price per 1k tokens (Opus-class list price $5/M in, $25/M out; cache
    # write 1.25x, cache read 0.1x). Only ratios matter for the ranking.
    price_in=0.005, price_out=0.025, write_x=1.25, read_x=0.1,
    # provider prompt cache lifetime (Claude Code default 5 min)
    cache_ttl_s=300,
    # run time: 3 s + 0.06 s per 1k uncached input + 0.02 s per 1k cached +
    # 3 s per 1k output tokens; fitted to the measured 11 s median
    t0=3.0, t_uncached=0.06, t_cached=0.02, t_out=3.0,
    # measured: the report gate waits at most 180 s
    gate_timeout_s=180,
    # ASSUMED: half the false concerns send the worker to check (5 min)
    p_check=0.5, check_min=5.0,
)


def ln(rng, median, sigma):
    return median * math.exp(sigma * rng.gauss(0, 1))


class Mind:
    """What one guard context holds: its size and which items it knows."""

    def __init__(self):
        self.ctx = 0.0
        self.last = -1e9
        self.known = set()
        self.compacted_at = -1e9


class Sim:
    def __init__(self, design, seed, p):
        self.d, self.p, self.rng = design, p, random.Random(seed)
        self.m = dict(runs=0, cost=0.0, compactions=0, run_s=[], wait_s=[],
                      flaws=0, caught_stop=0, caught_later=0, never=0,
                      wrong_min=0.0, false_new=0, repeats=0, check_min=0.0)
        self.claims = []          # live claims: flaws and answered concerns
        self.free_at = 0.0        # shared: the one side chat's lock
        self.minds = {}

    def mind(self, chat):
        key = "shared" if self.d == "shared" else chat
        return self.minds.setdefault(key, Mind())

    # ---- events ---------------------------------------------------------
    def run(self):
        p, rng = self.p, self.rng
        end = p["hours"] * 3600
        ev = []
        for w in range(p["workers"]):
            t = ln(rng, p["seg_median_s"], p["seg_sigma"]) * rng.random()
            while t < end:
                ev.append((t, "w%d" % w))
                t += ln(rng, p["seg_median_s"], p["seg_sigma"])
        t = rng.expovariate(p["main_turns_per_h"] / 3600)
        while t < end:
            ev.append((t, "main"))
            t += rng.expovariate(p["main_turns_per_h"] / 3600)
        for t, chat in sorted(ev):
            self.stop(t, chat)
        for c in self.claims:
            if c["kind"] == "flaw" and c["state"] == "missed":
                self.m["never"] += 1
                self.m["wrong_min"] += (end - c["acted"]) / 60
        return self

    def stop(self, t, chat):
        p, rng = self.p, self.rng
        worker = chat != "main"
        act = ln(rng, p["activity_k"], p["activity_sigma"]) if worker else p["main_activity_k"]
        mind = self.mind(chat)
        self.now = t
        # what this stop refers back to
        refs = []
        for c in self.claims:
            if c["chat"] == chat and c["live"]:
                if rng.random() < p["p_retire"]:
                    c["live"] = False
                    continue
                if rng.random() < p["p_ref"]:
                    refs.append(c)
        flaw = None
        if worker and rng.random() < p["p_flaw"]:
            # a historical flaw contradicts a fact from an earlier stop,
            # about two stops back
            flaw = dict(kind="flaw", chat=chat, t=t, live=True, state="new",
                        hist=rng.random() < p["p_hist"], id=len(self.claims),
                        fact_t=t - ln(rng, 2 * p["seg_median_s"], 0.5))
            self.claims.append(flaw)
            self.m["flaws"] += 1
        run_s, ctx = self.guard_run(t, chat, mind, act)
        start = max(t, self.free_at) if self.d == "shared" else t
        if self.d == "shared":
            self.free_at = start + run_s
        done = start + run_s
        if worker:
            self.m["wait_s"].append(min(done - t, p["gate_timeout_s"]))
        mult = 1 - p["degrade"] * min(max((ctx - p["ctx_near_k"]) / (p["ctx_far_k"] - p["ctx_near_k"]), 0), 1)
        in_time = done - t <= p["gate_timeout_s"]
        # a new flaw, seen at the stop it came from
        if flaw:
            r = p["guard_recall"] * mult
            if flaw["hist"]:
                r *= self.has_history(mind, flaw)
            if rng.random() < r:
                flaw["state"] = "flagged"
                if in_time:
                    self.m["caught_stop"] += 1
                else:
                    self.m["caught_later"] += 1
                    self.m["wrong_min"] += (done - t) / 60
                self.learn(mind, ("flagged", flaw["id"]))
            else:
                flaw["state"] = "missed"
                flaw["acted"] = t
        for c in refs:
            if c["kind"] == "flaw" and c["state"] == "missed":
                r = p["guard_recall_again"] * mult
                if c["hist"]:
                    r *= self.has_history(mind, c)
                if rng.random() < r:
                    c["state"] = "flagged"
                    self.m["caught_later"] += 1
                    self.m["wrong_min"] += (done - c["acted"]) / 60
                    self.learn(mind, ("flagged", c["id"]))
            elif c["kind"] == "flaw" and c["state"] == "flagged":
                # already reported, being fixed: does the guard know?
                if not self.knows(mind, ("flagged", c["id"])) and rng.random() < p["p_reraise"]:
                    self.repeat(mind, c)
            elif c["kind"] == "concern":
                knows = self.knows(mind, ("answered", c["id"]))
                if rng.random() < (p["p_reraise_known"] if knows else p["p_reraise"]):
                    self.repeat(mind, c)
        # a fresh false concern
        if rng.random() < p["guard_fp"]:
            c = dict(kind="concern", chat=chat, t=t, live=True, id=len(self.claims))
            self.claims.append(c)
            self.m["false_new"] += 1
            self.answer(mind, c)

    def has_history(self, mind, flaw):
        """Chance the earlier fact this flaw contradicts is in the context."""
        p = self.p
        if self.d in ("shared", "per-chat"):
            # it read the earlier activity; it is there unless compacted away
            return p["compact_keeps"] if mind.compacted_at > flaw["fact_t"] else 1.0
        return p["hist_log"] if self.d == "memory" else p["hist_bare"]

    def answer(self, mind, c):
        """The agent answers a false concern; may send the worker to check."""
        p, rng = self.p, self.rng
        if rng.random() < p["p_check"]:
            self.m["check_min"] += p["check_min"]
        formal = rng.random() < p["p_dismiss_formal"]
        if self.d in ("shared", "per-chat"):
            known = True     # the reply reaches the guard's chat next run
        elif self.d == "memory":
            known = formal or rng.random() < p["thread_keeps"]
        else:
            known = formal
        if known:
            self.learn(mind, ("answered", c["id"]))

    def repeat(self, mind, c):
        self.m["repeats"] += 1
        if c["kind"] == "concern":
            self.answer(mind, c)
        else:
            self.learn(mind, ("flagged", c["id"]))

    def learn(self, mind, item):
        mind.known.add(item)

    def knows(self, mind, item):
        if self.d in ("bare", "memory") and item[0] == "flagged":
            return True      # open notes are always in a stateless prompt
        return item in mind.known

    # ---- one guard run ----------------------------------------------------
    def guard_run(self, t, chat, mind, act):
        p = self.p
        self.m["runs"] += 1
        out = p["out_k"]
        if self.d in ("shared", "per-chat"):
            if mind.ctx + act > p["compact_at_k"]:
                self.compact(mind)
            cached = mind.ctx if t - mind.last < p["cache_ttl_s"] else 0.0
            fresh = mind.ctx - cached + act + (p["preset_k"] if mind.ctx == 0 else 0.3)
            mind.ctx += act + out + 0.3
            mind.last = t
            ctx = mind.ctx
        else:
            cached = 0.0
            fresh = p["preset_k"] + p["notes_k"] + act
            if self.d == "memory":
                fresh += p["log_cap_k"] + p["thread_k"]
                out += p["log_out_k"]
            ctx = fresh
        cost = (fresh * p["write_x"] + cached * p["read_x"]) * p["price_in"] + out * p["price_out"]
        self.m["cost"] += cost
        s = p["t0"] + fresh * p["t_uncached"] + cached * p["t_cached"] + out * p["t_out"]
        s *= math.exp(0.3 * self.rng.gauss(0, 1))
        self.m["run_s"].append(s)
        return s, ctx

    def compact(self, mind):
        p = self.p
        self.m["compactions"] += 1
        self.m["cost"] += mind.ctx * p["write_x"] * p["price_in"] + 3 * p["price_out"]
        mind.ctx = p["compact_to_k"]
        mind.known = {k for k in mind.known if self.rng.random() < p["compact_keeps"]}
        mind.compacted_at = self.now

    def results(self):
        m, h = self.m, self.p["hours"]
        rs = sorted(m["run_s"])
        ws = sorted(m["wait_s"])
        return dict(
            cost_h=m["cost"] / h,
            cost_run=m["cost"] / max(m["runs"], 1),
            run_p50_s=rs[len(rs) // 2] if rs else 0,
            wait_p95_s=ws[int(0.95 * len(ws))] if ws else 0,
            compactions=m["compactions"],
            flaws=m["flaws"],
            caught_at_stop=m["caught_stop"],
            caught_later=m["caught_later"],
            never=m["never"],
            wrong_build_min=m["wrong_min"],
            false_new=m["false_new"],
            repeats=m["repeats"],
            check_min=m["check_min"],
        )


def summary(seeds, p):
    out = {}
    for d in DESIGNS:
        rs = [Sim(d, s, p).run().results() for s in range(seeds)]
        out[d] = {k: statistics.mean(r[k] for r in rs) for k in rs[0]}
    return out


LABELS = [
    ("cost_h", "Cost per hour ($)", "%.2f"),
    ("cost_run", "Cost per run ($)", "%.3f"),
    ("run_p50_s", "Run time, median (s)", "%.0f"),
    ("wait_p95_s", "Report wait, p95 (s)", "%.0f"),
    ("compactions", "Compactions per 8 h", "%.1f"),
    ("caught_at_stop", "Flaws caught with the report", "%.2f"),
    ("caught_later", "Flaws caught later", "%.2f"),
    ("never", "Flaws never caught", "%.2f"),
    ("wrong_build_min", "Minutes built on wrong results", "%.0f"),
    ("false_new", "New false concerns", "%.1f"),
    ("repeats", "Repeated concerns", "%.1f"),
    ("check_min", "Worker minutes checking false concerns", "%.0f"),
]

SWEEP = [
    ("as measured and assumed", {}),
    ("no context degradation", dict(degrade=0.0)),
    ("strong context degradation", dict(degrade=0.4)),
    ("history matters more (p_hist 0.5)", dict(p_hist=0.5)),
    ("coverage log keeps less (0.4)", dict(hist_log=0.4)),
    ("coverage log keeps as much as a chat (1.0)", dict(hist_log=1.0)),
    ("guards rarely re-raise (0.2)", dict(p_reraise=0.2)),
    ("guards often re-raise (0.8)", dict(p_reraise=0.8)),
    ("more formal dismissals (0.7)", dict(p_dismiss_formal=0.7)),
    ("1 h prompt cache", dict(cache_ttl_s=3600)),
    ("compaction keeps more (0.8)", dict(compact_keeps=0.8)),
    ("smaller activity per stop (10k)", dict(activity_k=10.0)),
    ("bigger activity per stop (35k)", dict(activity_k=35.0)),
]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--seeds", type=int, default=300)
    ap.add_argument("--set", action="append", default=[])
    ap.add_argument("--sweep", action="store_true")
    a = ap.parse_args()
    p = dict(P)
    for kv in a.set:
        k, v = kv.split("=")
        p[k] = type(P[k])(float(v))
    if a.sweep:
        print("%-44s %s" % ("variant", "  ".join("%-30s" % d for d in DESIGNS)))
        for name, over in SWEEP:
            q = dict(p, **over)
            out = summary(a.seeds, q)
            cells = ["%5.0f min %4.1f rep $%5.2f/h" % (out[d]["wrong_build_min"], out[d]["repeats"], out[d]["cost_h"]) for d in DESIGNS]
            print("%-44s %s" % (name, "  ".join("%-30s" % c for c in cells)))
        return
    out = summary(a.seeds, p)
    print("%-40s %s" % ("per 8 hours unless noted", "".join("%10s" % d for d in DESIGNS)))
    for k, label, fmt in LABELS:
        print("%-40s %s" % (label, "".join("%10s" % (fmt % out[d][k]) for d in DESIGNS)))


if __name__ == "__main__":
    main()
