import argparse
import csv
import fnmatch
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import traceback

from app import HERE, DeadRoute, World
import flows

ROOT = HERE.parent.parent
MAP = ROOT / "docs/design/feature-map.csv"


def source():
    names = set()
    for path in (ROOT / "apps/desktop/src").rglob("*.rs"):
        for literal in re.findall(r'"([A-Za-z0-9_{}:?-]+)"', path.read_text()):
            pattern = re.sub(r"\{[^{}]*\}", "*", literal)
            if len(pattern.replace("*", "").strip("-")) >= 3:
                names.add(pattern)
    return names


def built_from_source(row, names):
    name = row["new_id"] or row["id"]
    if name == "-" or name.startswith("key:"):
        return True
    name = name.replace("{scope}-", "*").replace("{tab}", "*")
    while True:
        if built(name, names):
            return True
        shorter = re.sub(r"-(\*|less|more|least|most|next|previous|jump|date|1)$", "", name)
        if shorter == name:
            return name.startswith("filters-") and name.removeprefix("filters-") in names
        name = shorter


def built(name, names):
    sample = name.replace("*", "x")
    return name in names or any(
        fnmatch.fnmatchcase(sample, known) or fnmatch.fnmatchcase(known.replace("*", "x"), name) for known in names
    )


class Action:
    def __init__(self, row, work, binary):
        self.row, self.work, self.binary = row, work, binary

    def open(self):
        route = DeadRoute()
        steps = [step for step in self.row["route"].split(";") if step]
        if steps[:1] == ["hang"]:
            route.mode = steps.pop(0)
        world = World(self.work / "action", self.binary, self.row["start"], route)
        values = {f"{{url{i}}}": entry["url"] for i, entry in enumerate((world.library or {}).get("entries", []))}
        try:
            world.start()
            for step in steps:
                for name, value in values.items():
                    step = step.replace(name, value)
                kind, _, rest = step.partition(":")
                if kind == "press":
                    world.press(rest)
                elif kind == "rightclick":
                    world.click(rest, right=True)
                elif kind == "search":
                    world.key("cmd+f")
                    world.type(rest)
                elif kind == "addtag":
                    world.key("cmd+f")
                    world.type(rest)
                    world.key("down")
                    world.key("enter")
                else:
                    world.key(step)
        except BaseException:
            world.stop()
            route.close()
            raise
        target = self.row["new_id"] or self.row["id"]
        for name, value in values.items():
            target = target.replace(name, value)
        return world, route, target.replace("{scope}", "*").replace("{tab}", "*")

    def outcome(self, world, before, target):
        kind, _, wanted = self.row["expect"].partition(":")
        signature, profile = before

        def happened():
            if kind == "see":
                return world.find(wanted)
            if kind == "gone":
                return not world.find(target)
            if kind == "profile":
                return world.profile().get(wanted) != (profile or {}).get(wanted)
            return world.signature() != signature or saved(world) != profile

        world.until(happened, f"{target}: expected {self.row['expect']}", 6)

    def pointer(self):
        world, route, target = self.open()
        try:
            if self.row["id"].startswith("key:"):
                before = world.settle(), saved(world)
                world.key(self.row["id"][4:])
            else:
                world.reveal(target)
                before = world.settle(), saved(world)
                world.press(target)
            self.outcome(world, before, target)
        finally:
            world.stop()
            route.close()

    def keyboard(self):
        world, route, target = self.open()
        try:
            world.tab_to(target)
            before = world.settle(), saved(world)
            world.key("enter")
            self.outcome(world, before, target)
        finally:
            world.stop()
            route.close()

    def retired(self):
        row = dict(self.row, new_id="")
        world, route, target = Action(row, self.work, self.binary).open()
        try:
            assert not world.find(target), f"{target} is replaced by the new flow but is still shown"
        finally:
            world.stop()
            route.close()

    def reachable(self):
        assert built_from_source(self.row, source()), "the app no longer builds this control"
        try:
            world, route, target = self.open()
        except AssertionError:
            return False
        try:
            found = world.find(target)
            assert all((n.get("title") or n.get("label") or "").strip() for n in found), f"{target} has no name"
            return bool(found)
        finally:
            world.stop()
            route.close()


def saved(world):
    try:
        return world.profile()
    except ValueError:
        return None


def main():
    parser = argparse.ArgumentParser(prog="journeys")
    parser.add_argument("--app", type=pathlib.Path)
    parser.add_argument("--debug-app", type=pathlib.Path)
    parser.add_argument("--out", type=pathlib.Path)
    parser.add_argument("--map-only", action="store_true")
    parser.add_argument("--only", default="")
    options = parser.parse_args()
    with open(MAP, newline="") as handle:
        rows = list(csv.DictReader(handle))
    text = source()
    unmatched = [row for row in rows if not built_from_source(row, text)]
    if options.map_only:
        for row in unmatched:
            print(f"{row['was']} · {row['id']} -> {row['new_id'] or row['id']} ({row['now']})")
        print(f"rows={len(rows)} unmatched={len(unmatched)}")
        sys.exit(1 if unmatched else 0)
    if not (options.app and options.out):
        parser.error("--app and --out are needed to drive the app")
    out = options.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    work = pathlib.Path(tempfile.mkdtemp(prefix="koma-journeys-")).resolve()
    binary = options.app.resolve()
    flows.DEBUG = options.debug_app and options.debug_app.resolve()
    subprocess.run(["swiftc", "-O", str(HERE / "ax.swift"), "-o", str(work / "ax")], check=True)
    results = []

    def run(name, check):
        if options.only and options.only not in name:
            return
        try:
            status, detail = check() or ("pass", "")
        except Exception as error:
            status, detail = "FAIL", str(error).splitlines()[0] if str(error) else traceback.format_exc(limit=1)
        results.append((status, name, detail))
        print(status, name, detail, flush=True)

    try:
        for name, flow in flows.ALL:
            run(f"flow {name}", lambda: flow(work, binary, out / "views"))
        for row in rows:
            action = Action(row, work, binary)
            name = f"{row['was']} · {row['id']}"
            if not built_from_source(row, text):
                run(f"unmatched {name}", lambda: ("FAIL", f"no control named {row['new_id'] or row['id']}"))
            elif row["new_id"] == "-":
                run(f"replaced {name}", action.retired)
            elif row["limit"]:
                run(f"limited {name}", lambda: ("present" if action.reachable() else "not run", row["limit"]))
            else:
                run(f"pointer {name}", action.pointer)
                if not row["id"].startswith("key:") and row["expect"] != "gone":
                    run(f"keyboard {name}", action.keyboard)
    finally:
        shutil.rmtree(work, ignore_errors=True)
        with open(out / "results.csv", "w", newline="") as handle:
            writer = csv.writer(handle, lineterminator="\n")
            writer.writerow(["status", "check", "detail"])
            writer.writerows(results)
    counts = {status: sum(1 for r in results if r[0] == status) for status in ("pass", "FAIL", "present", "not run")}
    print(" ".join(f"{status}={count}" for status, count in counts.items()))
    sys.exit(1 if counts["FAIL"] or not results else 0)


main()
