#!/usr/bin/env sh
# Délai entre deux programmes par deux `mx-node run --json` (#714) : de l'écriture sur l'entrée de
# l'un à la ligne `data` sur la sortie de l'autre. Une seule machine, boucle locale UDP, à lancer au
# repos : MX_PRIORITE=0 ~/direction/lourd.sh sh scripts/mesures-714.sh, ou seul sur la machine.
# La sortie est le tableau de docs/RESULTATS.md. Linux seulement, environ une minute après la
# compilation. Réglages : MX_PASSAGES (200 par priorité).
set -eu
cd "$(dirname "$0")/.."
cargo build -q --release -p mx-node
target="${CARGO_TARGET_DIR:-target}"
work="$(mktemp -d "$target/mesures-714.XXXXXX")"
trap 'rm -rf "$work"' EXIT
python3 -I - "$target/release/mx-node" "$work/essai" <<'PY'
import json, math, os, random, socket, statistics, subprocess, sys, threading, time

program, trial = sys.argv[1], sys.argv[2]
passes = int(os.environ.get("MX_PASSAGES", "200"))
subprocess.run([program, "create", trial, "t1", "c1"], check=True, capture_output=True)


def free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


ports = {"7400": str(free_port()), "7401": str(free_port())}
for name in "ab":
    path = f"{trial}/{name}/node.toml"
    with open(path, encoding="utf-8") as file:
        text = file.read()
    for default, port in ports.items():
        text = text.replace(f'"127.0.0.1:{default}"', f'"127.0.0.1:{port}"')
    with open(path, "w", encoding="utf-8") as file:
        file.write(text)

nodes = {
    name: subprocess.Popen(
        [program, "run", f"{trial}/{name}/node.toml", "--json"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        text=True, encoding="utf-8",
    )
    for name in "ab"
}
arrived = {}


def listen(node, keep):
    for line in node.stdout:
        now = time.monotonic()
        message = json.loads(line)
        if keep and message["type"] == "data":
            arrived.setdefault(message["entity"], now)


for name, node in nodes.items():
    threading.Thread(target=listen, args=(node, name == "b"), daemon=True).start()


def write(entity, priority):
    request = {"v": 1, "op": "write", "id": entity[-64:], "entity": f"/t1/c1/{entity}",
               "priority": priority, "text": "48.85,2.35"}
    nodes["a"].stdin.write(json.dumps(request) + "\n")
    nodes["a"].stdin.flush()
    return f"/t1/c1/{entity}"


try:
    for probe in range(60):
        entity = write(f"obs/probe/{probe}", "flash")
        time.sleep(0.5)
        if entity in arrived:
            break
    else:
        sys.exit("les deux nœuds ne se parlent pas")
    time.sleep(2)
    print(f"{os.cpu_count()} cœurs, charge sur 1 min avant la mesure : {os.getloadavg()[0]:.1f}\n")
    print("| priorité | passages | arrivés | médiane (ms) | p99 (ms) | maximum (ms) |")
    print("|---|---:|---:|---:|---:|---:|")
    for priority in ("flash", "routine"):
        sent = {}
        for number in range(passes):
            start = time.monotonic()
            sent[write(f"obs/{priority}/{number}", priority)] = start
            time.sleep(random.uniform(0.1, 0.2))
        time.sleep(5)
        delays = sorted((arrived[name] - start) * 1000 for name, start in sent.items() if name in arrived)
        if not delays:
            sys.exit(f"aucune écriture `{priority}` n'est arrivée")
        p99 = delays[math.ceil(0.99 * len(delays)) - 1]
        print(f"| `{priority}` | {passes} | {len(delays)} | {statistics.median(delays):.1f} "
              f"| {p99:.1f} | {delays[-1]:.1f} |")
    print(f"\ncharge sur 1 min après la mesure : {os.getloadavg()[0]:.1f}")
finally:
    for node in nodes.values():
        node.stdin.close()
    for node in nodes.values():
        node.wait(timeout=20)
PY
