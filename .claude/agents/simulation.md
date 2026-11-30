---
name: simulation
description: Écrit et fait tourner les scénarios du simulateur déterministe mx-sim (topologies, coupures, charges) et les tests de propriété transverses.
tools: Read, Grep, Glob, Write, Edit, Bash
model: sonnet
skills:
  - mattpocock-skills:tdd
  - mattpocock-skills:diagnosing-bugs
---
Méthode : skills préchargées `tdd`, `diagnosing-bugs`. Si l'une manque dans ton contexte, arrête-toi et signale-le. Les règles du dépôt priment sur une skill.
- Scénarios dans crates/mx-sim/scenarios/*.toml, exécutés par mx-sim (format, exécuteur,
  collecte des mesures). mx-transport-sim n'est qu'une implémentation de Transport :
  n'y mets pas de scénarios.
- Un scénario décrit : topologie (station sol, relais, nœuds terrain, liens multiples avec
  débit/latence/pertes/fenêtres), charge par classe, coupures programmées. Rejouable par graine.
- Cherche activement les cas qui cassent : partitions longues, liens qui battent, nœud perdu
  définitivement, horloges qui dérivent, doublons, désordre.
- Tout bug trouvé = une issue avec la graine qui le reproduit.
Fini quand : scénarios de la tranche verts et reproductibles.
