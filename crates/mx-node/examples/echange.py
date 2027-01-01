"""Le même programme sur chaque nœud. Usage : python3 echange.py <mx-node> <node.toml>"""
import json, secrets, signal, subprocess, sys, threading

node = subprocess.Popen([sys.argv[1], "run", sys.argv[2], "--json"],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8")
signal.signal(signal.SIGINT, signal.SIG_IGN)  # Ctrl+C arrête le nœud, la boucle finit avec lui
ready = json.loads(node.stdout.readline() or "null") or sys.exit("mx-node n'a pas démarré : voir son message ci-dessus")
root, me = f"/{ready['theatre']}/{ready['cell']}", ready["node"][:8]

def write(name, priority, text):
    request = {"v": 1, "op": "write", "id": secrets.token_hex(4), "entity": f"{root}/{name}",
               "priority": priority, "text": text}
    print(json.dumps(request), file=node.stdin, flush=True)  # l'entrée reste ouverte

def listen():
    for line in node.stdout:
        m = json.loads(line)
        if m["type"] == "data": print(m["entity"], m.get("text", m.get("hex")), m.get("priority", ""), flush=True)
        elif m["type"] in ("refused", "error", "lost"): print("ATTENTION", m, file=sys.stderr)

reader = threading.Thread(target=listen)  # à part : la sortie est lue pendant qu'on écrit
reader.start()
write(f"state/mode/{me}", "routine", "patrouille")
write(f"obs/alert/{me}-{secrets.token_hex(4)}", "flash", "batterie faible")  # un nom par alerte
while reader.is_alive():  # tant que le nœud tourne, l'entrée reste ouverte
    write(f"obs/pos/{me}", "routine", "48.85,2.35")
    reader.join(2)
sys.exit(node.wait())  # le nœud s'est arrêté : son code
