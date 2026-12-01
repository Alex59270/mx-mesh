# mx : synchronisation et confiance pour réseaux maillés dégradés

Prototype de recherche (Apache 2.0) : journal d'opérations signé en DAG, CRDT, priorités
`Flash` > `Immediate` > `Routine`, réconciliation après partition. Cœur sans
entrées-sorties, indépendant de Zenoh, d'HYDRIS et du stockage.

Aucune logique de contrôle d'armes ou de décision d'engagement : la classe `order` est
une interface vide.

**Nouveau sur le projet ? Commencez par [UNDERSTANDING.md](UNDERSTANDING.md)** (en anglais) : le sujet, les
technologies et un parcours de lecture.

- Architecture : [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- Intégration : [docs/INTEGRATION.md](docs/INTEGRATION.md)
- Décisions : [docs/DECISIONS.md](docs/DECISIONS.md)
- Plan : [docs/PLAN.md](docs/PLAN.md)

CI locale (formatage, clippy, tests, documentation), la même que sur GitHub :

```sh
sh scripts/ci.sh                  # ou, sous Windows : powershell -File scripts/ci.ps1
```
