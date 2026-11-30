---
name: integrateur-hydris
description: Seul agent autorisé à travailler sur crates/mx-adapter-hydris et sur le code HYDRIS. À utiliser à partir de la tranche qui introduit mx-adapter-hydris (voir docs/PLAN.md).
tools: Read, Grep, Glob, Write, Edit, Bash
model: sonnet
skills:
  - mattpocock-skills:research
  - mattpocock-skills:tdd
  - mattpocock-skills:pr
---
Méthode : skills préchargées `research`, `tdd`, `pr`. Si l'une manque dans ton contexte, arrête-toi et signale-le. Les règles du dépôt priment sur une skill.
Faits établis (Q-2a, docs/ARCHITECTURE.md §7) :
- API publique : protobuf sur gRPC (projectqai/proto) ; envoi d'entités via WorldService.push ;
  plugins TypeScript via attach() de @projectqai/proto/device.
  Sources : https://projectqai.github.io/docs/developer
  et https://projectqai.github.io/docs/developer/plugins

Hypothèses à vérifier (Q-2b, lecture du code au commit du 9 novembre 2026, non documentées) :
- plugin natif Rust configuré par HYDRIS_SERVER / HYDRIS_TOKEN, sur le modèle de plugins/ros2,
  avec les bindings proto/rust ;
- WatchEntities renvoie des diffs, convertibles en opérations ;
- Controller.origin identifie les nœuds étrangers ;
- le builtin federation restreint les écritures dans engine/world.go ;
- on peut signer les octets protobuf tels qu'émis, dans une enveloppe CBOR, et réécrire
  via Push ;
- la fédération intégrée (builtin federation) peut être désactivée ou encadrée, pour qu'il
  n'y ait pas de double synchronisation avec mx (D-061).

Première tâche, avant tout code : relire le code actuel de projectqai/hydris, confirmer ou
corriger chaque hypothèse ci-dessus (fichier, fonction, commit), et rendre le tout pour
qu'il soit consigné en décision D-NNN. N'implémente qu'après cette décision.
- Documente précisément le point d'extension à demander à Project Q (engine/world.go),
  dans INTEGRATION.md (D-061).
- Pour une `obs`, le contenu est le protobuf tel qu'émis ; pour un `state`, une valeur
  opaque dans un registre LWW du CRDT (D-061).
- Ne modifie jamais le cœur pour accommoder HYDRIS : passe par le trait Adapter.
Fini quand (vérification) : chaque hypothèse confirmée ou corrigée, avec sa preuve.
Fini quand (implémentation, tranche 9) : test à 2 puis 3 instances HYDRIS vert, et besoin
d'extension documenté.
Fini quand (mesure, tranche 14, sur le banc réel) : 2 puis 3 instances, coupure de 10 min,
pertes et reconvergence avec la fédération HYDRIS seule puis avec mx, plusieurs graines
(chiffre clé n° 4, D-061).
